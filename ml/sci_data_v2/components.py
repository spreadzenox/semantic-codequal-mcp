"""Registre partage de composantes et partitionnement 6-voies SOTA v2.

Un seul registre SQLite (table ``components`` + ``component_tokens``) est
partage entre ``dup_v2`` et ``perf_v2``. Deux exemples qui appartiennent au
meme depot/revision/famille/transformation/paire positive sont unis dans la
meme composante connexe, y compris a travers les deux datasets, puis la
composante complete recoit une unique partition parmi ``train``, ``tune``,
``calib_temp``, ``calib_conformal``, ``audit``, ``test``.

Pour reserver le support d'audit d'optimalite, les composantes portant un
exemple ``perf_v2`` deja optimal sont orientees en priorite vers ``audit`` et
``test`` (jusqu'a ``reserve_target`` composantes distinctes par partition),
puis les autres composantes sont reparties deterministement selon
``SPLIT_RATIOS``.
"""

from __future__ import annotations

import hashlib
import sqlite3
from collections import defaultdict
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from .schema import (
    DATASET_DUP,
    DATASET_PERF,
    OPTIMAL_CANDIDATE_REPOS_TARGET,
    SPLIT_RATIOS,
    SPLITS,
    canonical_json,
    sha256_text,
)

IDENTITY_KEYS = (
    "canonical_repo",
    "problem_family",
    "transform_origin",
    "code_hash",
    "ir_hash",
    "near_dup_group",
    "left_function_id",
    "right_function_id",
    "function_a_id",
    "function_b_id",
    "function_id",
    "source_id",
    "template",
)
FUNCTION_ID_KEYS = ("function_id", "left_function_id", "right_function_id")


class ComponentRegistryError(Exception):
    """Erreur de registre de composantes ou de collision inter-partitions."""


def _union_find(items: Iterable[str]) -> tuple[dict[str, str], Any]:
    parent = {item: item for item in items}

    def find(item: str) -> str:
        root = item
        while parent.setdefault(root, root) != root:
            root = parent[root]
        while parent[item] != root:
            nxt = parent[item]
            parent[item] = root
            item = nxt
        return root

    def union(left: str, right: str) -> None:
        root_left, root_right = find(left), find(right)
        if root_left == root_right:
            return
        if root_left < root_right:
            parent[root_right] = root_left
        else:
            parent[root_left] = root_right

    return parent, (find, union)


def _repo_token(repo: str) -> str:
    normalized = repo.strip().lower()
    if normalized.endswith(".git"):
        normalized = normalized[:-4]
    if normalized.startswith("https://github.com/"):
        normalized = normalized[len("https://github.com/") :]
    if normalized.startswith("github.com/"):
        normalized = normalized[len("github.com/") :]
    # Les forks explicites partagent la famille canonique du depot amont.
    if "/" in normalized:
        owner, name = normalized.split("/", 1)
        name = name.split("@", 1)[0]
        if name.startswith(owner + "-"):
            name = name[len(owner) + 1 :]
        normalized = f"{owner}/{name}"
    return normalized


def row_identity_tokens(example: Mapping[str, Any], dataset: str) -> list[str]:
    """Jetons d'identite d'une ligne SOTA ou d'un exemple historique."""
    tokens: list[str] = []
    schema = str(example.get("schema") or "")
    if schema.startswith("dup_v2/"):
        for key in ("component", "family", "chain"):
            value = example.get(key)
            if isinstance(value, str) and value:
                tokens.append(f"{key}:{value}")
        for side_key in ("left", "right"):
            side = example.get(side_key)
            if isinstance(side, Mapping):
                repo = str(side.get("repo") or "")
                if repo:
                    tokens.append(f"repo:{_repo_token(repo)}")
                revision = str(side.get("revision") or "")
                if repo and revision:
                    tokens.append(f"revision:{_repo_token(repo)}@{revision}")
                fn_id = str(side.get("fn_id") or "")
                if fn_id:
                    tokens.append(f"fn:{fn_id}")
                blob = str(side.get("blob") or "")
                if blob:
                    tokens.append(f"blob:{blob}")
                ir = str(side.get("ir") or "")
                if ir:
                    tokens.append(f"ir:{ir}")
        if str(example.get("label")) in {"A", "B", "C"}:
            # Les offsets seuls ne sont pas une identite (deux paires sans
            # rapport ont souvent les memes spans) : qualifies par les blobs.
            left = example.get("left") if isinstance(example.get("left"), Mapping) else {}
            right = example.get("right") if isinstance(example.get("right"), Mapping) else {}
            owner = f"{left.get('blob') or ''}:{right.get('blob') or ''}"
            for pair in example.get("gold_pairs") or []:
                if isinstance(pair, Sequence) and len(pair) == 2:
                    tokens.append(f"gold:{owner}:{canonical_json(pair)}")
    elif schema.startswith("perf_v2/"):
        for key in ("component", "scenario"):
            value = example.get(key)
            if isinstance(value, str) and value:
                tokens.append(f"{key}:{value}")
        repo = str(example.get("repo") or "")
        if repo:
            tokens.append(f"repo:{_repo_token(repo)}")
            revision = str(example.get("revision") or "")
            if revision:
                tokens.append(f"revision:{_repo_token(repo)}@{revision}")
        fn_id = str(example.get("fn_id") or "")
        if fn_id:
            tokens.append(f"fn:{fn_id}")
        blob = str(example.get("blob") or "")
        if blob:
            tokens.append(f"blob:{blob}")
        ir = str(example.get("ir") or "")
        if ir:
            tokens.append(f"ir:{ir}")
        reference = example.get("reference")
        if isinstance(reference, str) and reference:
            tokens.append(f"ref:{reference}")
        for alt in example.get("alternatives") or []:
            if isinstance(alt, Mapping):
                source = alt.get("source")
                if isinstance(source, str) and source:
                    tokens.append(f"alt:{source}")
    else:
        repo = str(example.get("canonical_repo") or "")
        if repo:
            tokens.append(f"repo:{_repo_token(repo)}")
        for key in IDENTITY_KEYS:
            value = example.get(key)
            if isinstance(value, str) and value:
                tokens.append(f"{key}:{value}")
    # Les identifiants d'exemples/chaines ne doivent pas fusionner des cas
    # distincts ; seuls les identifiants de composante/famille/depot le font.
    return sorted(dict.fromkeys(tokens))


def _is_optimal_perf(example: Mapping[str, Any], dataset: str) -> bool:
    if dataset != DATASET_PERF:
        return False
    if example.get("schema") == "perf_v2/1":
        return example.get("optimal") is True
    return bool(example.get("already_optimal", False))


def _bucket_for_component(component: str, seed: int) -> str:
    digest = hashlib.sha256(f"{seed}:{component}".encode()).digest()
    score = int.from_bytes(digest[:8], "big") % 10_000
    cumulative = 0
    for split in SPLITS:
        cumulative += int(round(SPLIT_RATIOS[split] * 10_000))
        if score < cumulative:
            return split
    return SPLITS[0]


@dataclass
class SplitAssignment:
    assignments: dict[str, str]
    components: dict[str, str]
    quarantined: list[dict[str, Any]] = field(default_factory=list)
    component_tokens: dict[str, list[str]] = field(default_factory=dict)
    optimal_components: dict[str, list[str]] = field(default_factory=dict)

    @property
    def ok(self) -> bool:
        return not self.quarantined


class SharedComponentRegistry:
    """Registre SQLite persistant partage dup_v2/perf_v2."""

    def __init__(self, path: str | Path | None = None) -> None:
        self.path = None if path is None else Path(path)
        if self.path is not None:
            self.path.parent.mkdir(parents=True, exist_ok=True)
        self._conn = sqlite3.connect(
            ":memory:" if self.path is None else str(self.path),
            check_same_thread=False,
        )
        self._conn.row_factory = sqlite3.Row
        self._conn.execute("PRAGMA journal_mode=WAL")
        self._conn.execute("PRAGMA synchronous=NORMAL")
        self._init_schema()

    def _init_schema(self) -> None:
        self._conn.executescript(
            """
            CREATE TABLE IF NOT EXISTS components (
                component TEXT PRIMARY KEY,
                split TEXT NOT NULL,
                has_optimal INTEGER NOT NULL DEFAULT 0,
                first_dataset TEXT NOT NULL,
                updated_at REAL NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS component_tokens (
                token TEXT PRIMARY KEY,
                component TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_component_tokens_component
                ON component_tokens(component);
            CREATE TABLE IF NOT EXISTS split_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            """
        )
        self._conn.commit()

    def close(self) -> None:
        self._conn.close()

    def __enter__(self) -> SharedComponentRegistry:
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()

    def snapshot(self) -> tuple[dict[str, str], dict[str, str]]:
        components = {
            str(row["component"]): str(row["split"])
            for row in self._conn.execute("SELECT component, split FROM components")
        }
        tokens = {
            str(row["token"]): str(row["component"])
            for row in self._conn.execute("SELECT token, component FROM component_tokens")
        }
        return components, tokens

    def records(self) -> list[dict[str, Any]]:
        return [
            dict(row)
            for row in self._conn.execute(
                "SELECT component, split, has_optimal, first_dataset FROM components "
                "ORDER BY component"
            )
        ]

    def assign(
        self,
        datasets: Mapping[str, Sequence[Mapping[str, Any]]],
        *,
        seed: int = 42,
        reserve_target: int = OPTIMAL_CANDIDATE_REPOS_TARGET,
        persist: bool = True,
    ) -> SplitAssignment:
        """Assigne chaque exemple/component a une unique partition 6-voies.

        ``datasets`` associe ``dup_v2``/``perf_v2`` a la sequence de lignes
        (SOTA ou historiques). La fonction est deterministe et idempotente :
        re-appeler avec les memes entrees retourne les memes partitions.
        """
        existing_components, existing_tokens = self.snapshot()
        rows: list[tuple[str, str, Mapping[str, Any], str]] = []
        tokens_by_row: dict[str, list[str]] = {}
        for dataset, examples in datasets.items():
            for index, example in enumerate(examples):
                example_id = str(
                    example.get("id") or example.get("example_id") or f"{dataset}:{index}"
                )
                tokens = row_identity_tokens(example, dataset)
                # Cle de registre stable separee de l'id de sortie.
                row_key = f"{dataset}\x00{example_id}\x00{index}"
                tokens_by_row[row_key] = tokens
                rows.append((dataset, row_key, example, example_id))
        # Union-find sur les jetons nouveaux + jetons existants references.
        parent, (find, union) = _union_find(
            [token for tokens in tokens_by_row.values() for token in tokens]
        )
        for _dataset, _row_key, _example, _example_id in rows:
            pass
        for row_key, tokens in tokens_by_row.items():
            if not tokens:
                parent.setdefault(f"row:{row_key}", f"row:{row_key}")
                continue
            first = tokens[0]
            for token in tokens[1:]:
                union(first, token)
        # Un composant deja enregistre peut avoir plusieurs jetons existants.
        existing_token_splits: dict[str, str] = {}
        for token, component in existing_tokens.items():
            split = existing_components.get(component)
            if split:
                existing_token_splits[token] = split
        # Detecte les collisions de jetons avec des splits existants differents.
        root_splits: dict[str, str] = {}
        quarantined: list[dict[str, Any]] = []
        token_split_conflicts: set[str] = set()
        for token, split in existing_token_splits.items():
            if token not in parent:
                continue
            root = find(token)
            previous = root_splits.get(root)
            if previous is not None and previous != split:
                token_split_conflicts.add(root)
            else:
                root_splits[root] = split
        # Determine les composantes (racines UF) et leur split.
        root_has_optimal: dict[str, bool] = {}
        root_rows: dict[str, list[str]] = defaultdict(list)
        root_tokens: dict[str, list[str]] = defaultdict(list)
        for row_key, tokens in tokens_by_row.items():
            roots = [find(token) for token in tokens] or [f"row:{row_key}"]
            root = roots[0]
            root_rows[root].append(row_key)
            for token in tokens:
                root_tokens[root].append(token)
        for dataset, row_key, example, _example_id in rows:
            tokens = tokens_by_row[row_key]
            root = find(tokens[0]) if tokens else f"row:{row_key}"
            del dataset, example
        # Calcule has_optimal par racine.
        for dataset, row_key, example, _example_id in rows:
            tokens = tokens_by_row[row_key]
            root = find(tokens[0]) if tokens else f"row:{row_key}"
            if _is_optimal_perf(example, dataset):
                root_has_optimal[root] = True
        # Nom canonique de composante deterministe a partir des jetons tries.
        root_component: dict[str, str] = {}
        component_roots: dict[str, str] = {}
        for root in sorted(root_rows, key=lambda r: min(root_tokens.get(r) or [r])):
            tokens = sorted(set(root_tokens.get(root) or []))
            component = sha256_text("\n".join(tokens)) if tokens else sha256_text(root)
            root_component[root] = component
            component_roots[component] = root
        # Confirmation des splits existants via le nom de composante.
        assigned: dict[str, str] = {}
        for root, component in root_component.items():
            existing_split = existing_components.get(component)
            if existing_split in SPLITS:
                if root in token_split_conflicts:
                    continue
                assigned[component] = existing_split
            elif root in root_splits:
                # Jeton existant mappe sur une autre composante : collision si
                # le split differe apres union.
                assigned[component] = root_splits[root]
        # Repartition des composantes optimales en priorite audit/test.
        # Les depots OSS reels (non synthetiques) passent avant les seeds
        # synthetiques afin de garantir un support independant suffisant.
        synthetic_roots = {
            root
            for root in root_component
            if any(
                token.startswith("repo:synthetic/")
                for token in root_tokens.get(root, ())
            )
        }
        optimal_components = sorted(
            (component for root, component in root_component.items() if root_has_optimal.get(root)),
            key=lambda c: (
                1 if component_roots.get(c) in synthetic_roots else 0,
                hashlib.sha256(f"{seed}:{c}".encode()).hexdigest(),
            ),
        )
        unassigned_optimal = [c for c in optimal_components if c not in assigned]
        if unassigned_optimal:
            audit_count = sum(1 for split in assigned.values() if split == "audit")
            test_count = sum(1 for split in assigned.values() if split == "test")
            remaining_audit = max(0, reserve_target - audit_count)
            remaining_test = max(0, reserve_target - test_count)
            if len(unassigned_optimal) >= 2 * reserve_target and remaining_audit == reserve_target:
                # Grande campagne : premiers 300 en audit, suivants 300 en test.
                for index, component in enumerate(unassigned_optimal):
                    if index < remaining_audit:
                        assigned[component] = "audit"
                    elif index < remaining_audit + remaining_test:
                        assigned[component] = "test"
            else:
                # Petits lots/partiels : alterne equitablement sans vider les
                # autres partitions pour les cas non optimaux.
                for index, component in enumerate(unassigned_optimal):
                    if index % 2 == 0 and remaining_audit > 0:
                        assigned[component] = "audit"
                        remaining_audit -= 1
                    elif remaining_test > 0:
                        assigned[component] = "test"
                        remaining_test -= 1
                    else:
                        assigned[component] = _bucket_for_component(component, seed)
                    if index < 2 * reserve_target:
                        pass
        for component in sorted(root_component.values()):
            if component in assigned:
                continue
            assigned[component] = _bucket_for_component(component, seed)
        # Verifie l'unicite des splits par jeton existant (collision => quarantaine).
        token_final_component: dict[str, str] = {}
        token_final_split: dict[str, str] = {}
        for root, component in root_component.items():
            split = assigned[component]
            for token in root_tokens.get(root, []):
                token_final_component[token] = component
                token_final_split[token] = split
        for token, existing_component in existing_tokens.items():
            if token not in token_final_component:
                continue
            existing_split = existing_components.get(existing_component)
            if existing_split and existing_split != token_final_split[token]:
                quarantined.append(
                    {
                        "token": token,
                        "existing_component": existing_component,
                        "existing_split": existing_split,
                        "new_component": token_final_component[token],
                        "new_split": token_final_split[token],
                        "reason": "token_split_collision",
                    }
                )
        # Persistance atomique.
        if persist:
            with self._conn:
                for root, component in root_component.items():
                    has_opt = 1 if root_has_optimal.get(root) else 0
                    dataset_first = "dup_v2"
                    for dataset, row_key, _example, _id in rows:
                        tokens = tokens_by_row[row_key]
                        root_of_row = find(tokens[0]) if tokens else f"row:{row_key}"
                        if root_of_row == root:
                            dataset_first = dataset
                            break
                    self._conn.execute(
                        """
                        INSERT INTO components(component, split, has_optimal, first_dataset)
                        VALUES (?, ?, ?, ?)
                        ON CONFLICT(component) DO UPDATE SET
                            has_optimal = MAX(components.has_optimal, excluded.has_optimal),
                            first_dataset = CASE
                                WHEN components.first_dataset=''
                                THEN excluded.first_dataset
                                ELSE components.first_dataset
                            END
                        """,
                        (component, assigned[component], has_opt, dataset_first),
                    )
                for token, component in token_final_component.items():
                    self._conn.execute(
                        "INSERT OR IGNORE INTO component_tokens(token, component) VALUES (?, ?)",
                        (token, component),
                    )
        assignments: dict[str, str] = {}
        components_by_row: dict[str, str] = {}
        for _dataset, row_key, _example, _example_id in rows:
            tokens = tokens_by_row[row_key]
            root = find(tokens[0]) if tokens else f"row:{row_key}"
            component = root_component[root]
            components_by_row[row_key] = component
            assignments[row_key] = assigned[component]
        result = SplitAssignment(
            assignments=assignments,
            components=components_by_row,
            quarantined=quarantined,
            component_tokens={
                component: sorted(set(root_tokens.get(root, [])))
                for root, component in root_component.items()
            },
            optimal_components={component: [component] for component in optimal_components},
        )
        # Alias par (dataset, id) pour eviter toute ambiguite.
        object.__setattr__(
            result,
            "by_dataset_id",
            {
                (dataset, example_id): assignments[row_key]
                for dataset, row_key, _example, example_id in rows
            },
        )
        object.__setattr__(
            result,
            "component_by_dataset_id",
            {
                (dataset, example_id): components_by_row[row_key]
                for dataset, row_key, _example, example_id in rows
            },
        )
        return result

    def register_pinned(
        self,
        datasets: Mapping[str, Sequence[Mapping[str, Any]]],
        pinned_splits: Mapping[str, Sequence[str]],
        *,
        persist: bool = True,
    ) -> SplitAssignment:
        """Enregistre de nouvelles lignes dont la partition est imposee.

        Utilise pour les enrichissements v2.1 a quotas par partition : les
        jetons d'identite sont unis en composantes connexes exactement comme
        dans :meth:`assign`, mais chaque composante doit recevoir **une seule**
        partition imposee, et aucun jeton deja enregistre ne peut appartenir a
        une autre partition (sinon quarantaine, rien n'est persiste).
        """
        existing_components, existing_tokens = self.snapshot()
        rows: list[tuple[str, str, Mapping[str, Any], str, str]] = []
        tokens_by_row: dict[str, list[str]] = {}
        for dataset, examples in datasets.items():
            wanted = list(pinned_splits.get(dataset) or [])
            if len(wanted) != len(examples):
                raise ComponentRegistryError(f"partitions imposees manquantes pour {dataset}")
            for index, example in enumerate(examples):
                split = str(wanted[index])
                if split not in SPLITS:
                    raise ComponentRegistryError(f"partition imposee invalide {split!r}")
                example_id = str(example.get("id") or example.get("example_id") or index)
                row_key = row_key_for(dataset, index, example)
                tokens_by_row[row_key] = row_identity_tokens(example, dataset)
                rows.append((dataset, row_key, example, example_id, split))
        parent, (find, union) = _union_find(
            [token for tokens in tokens_by_row.values() for token in tokens]
        )
        for row_key, tokens in tokens_by_row.items():
            if not tokens:
                parent.setdefault(f"row:{row_key}", f"row:{row_key}")
            for token in tokens[1:]:
                union(tokens[0], token)
        root_tokens: dict[str, set[str]] = defaultdict(set)
        root_splits: dict[str, set[str]] = defaultdict(set)
        root_optimal: dict[str, bool] = {}
        root_first: dict[str, str] = {}
        row_root: dict[str, str] = {}
        for dataset, row_key, example, _example_id, split in rows:
            tokens = tokens_by_row[row_key]
            root = find(tokens[0]) if tokens else f"row:{row_key}"
            row_root[row_key] = root
            root_tokens[root].update(tokens)
            root_splits[root].add(split)
            root_first.setdefault(root, dataset)
            if _is_optimal_perf(example, dataset):
                root_optimal[root] = True
        quarantined: list[dict[str, Any]] = []
        root_component: dict[str, str] = {}
        for root, tokens in root_tokens.items():
            component = sha256_text("\n".join(sorted(tokens))) if tokens else sha256_text(root)
            root_component[root] = component
            splits = root_splits[root]
            if len(splits) != 1:
                quarantined.append(
                    {
                        "component": component,
                        "splits": sorted(splits),
                        "reason": "pinned_split_conflict",
                    }
                )
                continue
            (split,) = tuple(splits)
            known = existing_components.get(component)
            if known is not None and known != split:
                quarantined.append(
                    {"component": component, "existing_split": known, "new_split": split,
                     "reason": "component_split_collision"}
                )
            for token in tokens:
                owner = existing_tokens.get(token)
                if owner is None:
                    continue
                owner_split = existing_components.get(owner)
                if owner_split is not None and owner_split != split:
                    quarantined.append(
                        {"token": token, "existing_component": owner,
                         "existing_split": owner_split, "new_split": split,
                         "reason": "token_split_collision"}
                    )
        assignments: dict[str, str] = {}
        components_by_row: dict[str, str] = {}
        for _dataset, row_key, _example, _example_id, split in rows:
            components_by_row[row_key] = root_component[row_root[row_key]]
            assignments[row_key] = split
        if persist and not quarantined:
            with self._conn:
                for root, component in root_component.items():
                    (split,) = tuple(root_splits[root])
                    self._conn.execute(
                        """
                        INSERT INTO components(component, split, has_optimal, first_dataset)
                        VALUES (?, ?, ?, ?)
                        ON CONFLICT(component) DO UPDATE SET
                            has_optimal = MAX(components.has_optimal, excluded.has_optimal)
                        """,
                        (component, split, 1 if root_optimal.get(root) else 0, root_first[root]),
                    )
                    for token in sorted(root_tokens[root]):
                        self._conn.execute(
                            "INSERT OR IGNORE INTO component_tokens(token, component) "
                            "VALUES (?, ?)",
                            (token, component),
                        )
        return SplitAssignment(
            assignments=assignments,
            components=components_by_row,
            quarantined=quarantined,
            component_tokens={
                component: sorted(root_tokens[root]) for root, component in root_component.items()
            },
            optimal_components={
                component: [component]
                for root, component in root_component.items()
                if root_optimal.get(root)
            },
        )

    def register_component_tokens(self, component: str, tokens: Iterable[str]) -> int:
        """Attribue de nouveaux jetons d'identite a une composante deja enregistree.

        Utilise par l'enrichissement v2.2 des pools ``retrieval`` : les
        distracteurs ajoutes restent dans la composante de leur requete (meme
        partition) et leurs nouveaux jetons (document, IR, oracle) sont
        rattaches a cette composante sans creer de nouvelle cle ni modifier les
        partitions existantes. Tout jeton deja possede par une autre composante
        est refuse (aucune fusion implicite de composantes).
        """
        component = str(component)
        existing_components, existing_tokens = self.snapshot()
        if component not in existing_components:
            raise ComponentRegistryError(f"composante inconnue: {component[:12]}")
        unique = sorted({str(token) for token in tokens if str(token)})
        conflicts = [
            token
            for token in unique
            if token in existing_tokens and existing_tokens[token] != component
        ]
        if conflicts:
            raise ComponentRegistryError(
                f"jeton deja rattache a une autre composante: {conflicts[:3]}"
            )
        fresh = [token for token in unique if token not in existing_tokens]
        if fresh:
            with self._conn:
                self._conn.executemany(
                    "INSERT OR IGNORE INTO component_tokens(token, component) VALUES (?, ?)",
                    [(token, component) for token in fresh],
                )
        return len(fresh)

    def split_for_component(self, component: str) -> str | None:
        row = self._conn.execute(
            "SELECT split FROM components WHERE component=?", (component,)
        ).fetchone()
        return None if row is None else str(row["split"])

    def stats(self) -> dict[str, Any]:
        rows = self.records()
        by_split: dict[str, int] = {split: 0 for split in SPLITS}
        optimal_by_split: dict[str, int] = {split: 0 for split in SPLITS}
        for row in rows:
            split = str(row["split"])
            by_split[split] = by_split.get(split, 0) + 1
            if int(row["has_optimal"]):
                optimal_by_split[split] = optimal_by_split.get(split, 0) + 1
        return {
            "components": len(rows),
            "by_split": by_split,
            "optimal_by_split": optimal_by_split,
            "shared_registry": True,
        }


def assign_six_way_splits(
    dup_rows: Sequence[Mapping[str, Any]],
    perf_rows: Sequence[Mapping[str, Any]],
    *,
    seed: int = 42,
    registry: SharedComponentRegistry | None = None,
    registry_path: str | Path | None = None,
    reserve_target: int = OPTIMAL_CANDIDATE_REPOS_TARGET,
) -> SplitAssignment:
    """Affecte dup_v2 + perf_v2 ensemble via le registre partage."""
    own_registry = registry is None
    active = registry or SharedComponentRegistry(registry_path)
    try:
        return active.assign(
            {DATASET_DUP: dup_rows, DATASET_PERF: perf_rows},
            seed=seed,
            reserve_target=reserve_target,
        )
    finally:
        if own_registry:
            active.close()


def row_key_for(dataset: str, index: int, example: Mapping[str, Any]) -> str:
    example_id = str(example.get("id") or example.get("example_id") or f"{dataset}:{index}")
    return f"{dataset}\x00{example_id}\x00{index}"


__all__ = [
    "ComponentRegistryError",
    "IDENTITY_KEYS",
    "SharedComponentRegistry",
    "SplitAssignment",
    "assign_six_way_splits",
    "row_identity_tokens",
    "row_key_for",
]
