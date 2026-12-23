# Guide de démarrage rapide — `sci` CLI & Serveur MCP

Ce guide fournit les commandes et payloads JSON exacts validés contre `crates/sci-core/src/contract.rs` et `crates/sci-core/src/policy.rs`.

Dans tous les exemples CLI :
- `--repo-root <chemin>` (ou `SCI_REPO_ROOT`) fixe **le seul** dépôt Git que le processus `sci` (CLI ou serveur MCP) a le droit d'analyser. Tous les chemins (`scope.paths`, `path` des cibles) sont relatifs à cette racine.
- `"repo"` dans le JSON désigne ce dépôt : utiliser `"."` (la racine donnée par `--repo-root`). Un chemin absolu qui se résout vers la même racine est aussi accepté ; toute autre valeur est refusée (`repository is outside the authorized root`, code de sortie `2`). L'ancien alias `"app"` reste accepté pour compatibilité.
- Les plages `start_byte` / `end_byte` sont des offsets d'octets UTF-8 (`end_byte` exclusif).

## 1. Indexation initiale & mise à jour incrémentale

Indexation du commit courant (`HEAD`) :

```sh
printf '%s\n' '{"repo":".","head":"HEAD"}' |
  ./target/release/sci --repo-root /chemin/depot index-repository --input - --json
```

La réponse retourne `snapshot_id`, `indexed_functions`, `skipped_files` et `complete`.  
Lorsqu'un agent modifie le dépôt, mettre à jour l'index entre `HEAD` et le répertoire de travail courant (`WORKTREE`) :

```sh
printf '%s\n' '{"repo":".","base":"HEAD","head":"WORKTREE"}' |
  ./target/release/sci --repo-root /chemin/depot update-index --input - --json
```

`update_index` utilise `git diff` et le graphe de dépendances persisté dans SQLite WAL pour n'invalider que les modules affectés et leurs dépendants transitifs.

## 2. Rechercher une implémentation existante avant d'écrire

Avant d'écrire une nouvelle fonction utilitaire Python, l'agent peut envoyer un brouillon en mémoire sans créer ni modifier de fichier sur disque :

```sh
printf '%s\n' '{
  "repo": ".",
  "limit": 5,
  "query": {
    "language": "python",
    "source": "def compute_total(items):\n    total = 0\n    for x in items:\n        total += x\n    return total\n"
  }
}' | ./target/release/sci --repo-root /chemin/depot find-existing-implementation --input - --json
```

La réponse liste `similar_candidates` (`id`, `location`, `score`, `name`) et `data.g3` (état de la recherche vectorielle optionnelle G3, voir §6). Un candidat issu uniquement de G3 porte `"evidence": "G3_VECTOR"` : c'est une proximité, jamais une preuve.

### Restreindre l'analyse : `scope.paths`

`"scope": {"paths": [...]}` est accepté par `scan_repo`, `find_duplicates`, `find_existing_implementation`, `get_duplication_metrics` et `get_analysis_coverage`. Chaque entrée est soit :

- un **chemin exact** de fichier ou de répertoire relatif à `--repo-root` (`"src/pkg/core.py"`, `"src/pkg"` sélectionne tout le sous-arbre) ;
- un **glob** (dès qu'il contient `*`, `?`, `[`, `]`, `{` ou `}`) : `*` et `?` ne traversent pas `/`, `**` traverse les répertoires, `{a,b}` est une alternative. Ex. `["src/**/*.py"]`, `["src/pkg/core.py", "tests/test_*.py"]`.

Les chemins absolus, les segments `..` (y compris dans un glob, ex. `"../**/*.py"`) et les globs mal formés (`"src/[.py"`) sont refusés avec le code de sortie `2`. Le filtre s'applique après la sélection `include` / `exclude` de `.sci-gate.toml`.

```sh
printf '%s\n' '{"repo":".","limit":20,"scope":{"paths":["src/**/*.py"]}}' |
  ./target/release/sci --repo-root /chemin/depot find-duplicates --input - --json
```

`find_duplicates` et `scan_repo` ne signalent pas les micro-fragments (< 8 opérations exécutables) sauf copie quasi intégrale d'une fonction (vocabulaire externe identique à ≥ 90 %), ni les paires appelant des symboles externes ou constantes différents (`base64.urlsafe_b64encode(...).rstrip(b"=")` vs `pack(n).lstrip(b"\x00")`), ni le boilerplate `super().__init__(...)` + `self.x = x`. `compare_chunks` n'applique jamais ce seuil et renvoie toujours la preuve d'alignement.

## 3. Comparer deux fragments et demander une preuve formelle

Comparer deux fragments intra- ou inter-fichiers (Code-BLAST G2 + normalisation) :

```sh
printf '%s\n' '{
  "repo": ".",
  "left":  {"path": "src/a.py", "start_byte": 0,   "end_byte": 120},
  "right": {"path": "src/b.py", "start_byte": 240, "end_byte": 360}
}' | ./target/release/sci --repo-root /chemin/depot compare-chunks --input - --json
```

Les champs clés retournés incluent `clone_kind`, `aligned_locations`, `semantic_status` (et l'enrichissement `ml` si activé, sinon `ml_available: false` avec la raison exacte).

Demander une preuve formelle bornée (N1–N3, e-graph N3/N4, puis Z3 borné) sous hypothèses explicites :

```sh
printf '%s\n' '{
  "repo": ".",
  "timeout_ms": 5000,
  "domain": ["int(x)", "int(y)"],
  "left":  {"path": "src/a.py", "start_byte": 0,   "end_byte": 120},
  "right": {"path": "src/b.py", "start_byte": 240, "end_byte": 360}
}' | ./target/release/sci --repo-root /chemin/depot prove-equivalence --input - --json
```

> [!NOTE]
> Un timeout (`timeout_ms`, plafonné à `10000 ms` pour les outils interactifs), une opération dynamique opaque ou une absence de modèle Z3 retournent systématiquement un verdict `UNKNOWN` / indéterminé — jamais un faux verdict d'équivalence.

## 4. Estimation de coût CPU / pic RAM & balayage des points chauds

Estimer le coût symbolique d'une fonction ou d'une plage avec bornes explicites `size_bounds` :

```sh
printf '%s\n' '{
  "repo": ".",
  "target": {"path": "src/pipeline.py", "start_byte": 0, "end_byte": 420},
  "size_bounds": {
    "items": {"min": 100, "max": 100000}
  }
}' | ./target/release/sci --repo-root /chemin/depot estimate-resource-cost --input - --json
```

Balayer tout le dépôt pour repérer les duplications factorisables et régressions/points chauds de coût (`historical_debt`, `diff_regressions`) :

```sh
printf '%s\n' '{"repo":".","base":"HEAD","head":"WORKTREE"}' |
  ./target/release/sci --repo-root /chemin/depot scan-repo --input - --json
```

## 5. Gate de diff `check_diff` & politique `.sci-gate.toml`

Exécuter la gate sur les modifications courantes (`WORKTREE`) par rapport à `HEAD` :

```sh
printf '%s\n' '{"repo":".","base":"HEAD","head":"WORKTREE"}' |
  ./target/release/sci --repo-root /chemin/depot check-diff --input - --json
```

Exemple complet de `.sci-gate.toml` à la racine du dépôt cible avec mode `enforce` et exemption versionnée (valide contre `crates/sci-core/src/policy.rs`) :

```toml
version = 1
mode = "enforce"
unknown = "block"
include = ["**/*.py"]
exclude = ["vendor/**", "**/.venv/**"]
fast_timeout_ms = 3000
formal_timeout_ms = 10000
index_timeout_ms = 60000

[rules.duplicate_regression]
enabled = true
min_proof_level = "P4_DEMONSTRATED"
min_factorizability = 0.85
changed_only = true

[rules.resource_regression]
enabled = true
min_proof_level = "P4_DEMONSTRATED"
changed_only = true

[[exemptions]]
id = "EX-2026-01"
rule = "duplicate_regression"
fingerprint = "blake3:0123456789abcdef"
path = "src/legacy_fastpath.py"
owner = "platform-team"
reason = "Duplication intentionnelle pour spécialisation hot-path"
expires = 2027-06-01
```

Budgets de temps (dépassement → `UNKNOWN` / `TIMEOUT`, `data.complete: false`) :

| Clé | Défaut | Plafond | Outils |
|---|---|---|---|
| `fast_timeout_ms` | `3000` | `10000` | outils interactifs, dont `check_diff` et `update_index` |
| `formal_timeout_ms` | `10000` | `10000` | `prove_equivalence` |
| `index_timeout_ms` | `60000` | `600000` | travail à l'échelle du dépôt : `index_repository`, `find_duplicates`, `scan_repo` |

Un `timeout_ms` explicite dans la requête ne fait que réduire ce budget (plafond `10000 ms`, ou `600000 ms` pour les trois outils à l'échelle du dépôt). L'analyse des fichiers est parallélisée sur au plus 3 workers.

La réponse de `check_diff` inclut un `report_id` consultable ultérieurement via :

```sh
printf '%s\n' '{"repo":".","report_id":"<id>"}' |
  ./target/release/sci --repo-root /chemin/depot get-gate-report --input - --json
```

## 6. Environnement : MCP HTTP, Z3 (MIT) et bundle ML fail-closed

### Serveur MCP Streamable HTTP authentifié

```sh
export SCI_MCP_TOKEN="remplacer-par-un-jeton-d-au-moins-24-caracteres"
./target/release/sci --repo-root /chemin/depot mcp serve --http 127.0.0.1:8765
```

Envoyer les requêtes JSON-RPC MCP vers `http://127.0.0.1:8765/mcp` avec `Authorization: Bearer $SCI_MCP_TOKEN` et `Host: 127.0.0.1:8765`.

### Configuration explicite de Z3 (`SCI_Z3_BIN`)

- Définir `SCI_Z3_BIN=/chemin/vers/z3` (recommandé : binaire officiel Z3 **MIT** >= 4.13 / 5.5).
- Sans `SCI_Z3_BIN`, le moteur cherche `z3` dans `PATH`, puis `$HOME/.local/bin/z3`.
- Pour forcer le solveur borné pur Rust uniquement : `SCI_Z3_BIN=off`.

### Modèles appris : `sci models` et le paramètre `depth`

Les modèles sont optionnels. Sans eux, ou avec un binaire compilé sans `--features ml`, tout fonctionne au niveau 0 (déterministe).

```sh
sci models install              # niveau 1 : 3 Mo
sci models install --depth 2    # niveau 2 : ajoute l'encodeur de code, 509 Mo
sci models status               # ce qui est installé, et ce que chaque niveau peut servir
sci models path                 # répertoire lu (SCI_MODEL_DIR, sinon ~/.local/share/sci/models)
```

`install` télécharge les archives de la version du binaire et refuse toute archive dont l'empreinte SHA-256 ne correspond pas à celle inscrite dans le binaire. Il accepte aussi un répertoire ou une archive locale (`sci models install ./sci-models-depth1.tar.gz`).

Huit outils acceptent `"depth"` : `index_repository`, `update_index`, `find_existing_implementation`, `check_diff`, `compare_chunks`, `find_duplicates`, `scan_repo`, `estimate_resource_cost`.

| `depth` | Ce qui tourne | Ce qu'il faut |
|---|---|---|
| `0` | moteur déterministe seul | rien |
| `1` | + petits modèles sur les mesures du moteur : probabilité de doublon, classes de coût, ligne chaude d'une fonction | `structural/` |
| `2` | + encodeur de code exécuté sur le CPU : recherche par le sens, fonctions existantes les plus proches, verdicts de doublon plus sûrs | `full/` et `encoder/` |

Ordre de priorité : l'argument `depth` de la requête, puis la variable `SCI_DEPTH` du serveur (`sci init --client … --depth 2` l'écrit dans la configuration du client), puis le défaut : 1 si les modèles sont installés, 0 sinon. `max_depth` dans `.sci-gate.toml` plafonne les deux. Un niveau demandé qui n'est pas installé retombe sur le niveau inférieur disponible et le dit dans `data.ml.depth` (`requested`, `effective`, `note`) : une réponse déterministe n'est jamais retenue.

```sh
printf '%s\n' '{"repo":".","base":"HEAD","head":"WORKTREE","depth":2}' |
  sci --repo-root /chemin/depot check-diff --input - --json
```

Ce que l'agent lit en plus :

| Outil | Niveau 1 | Niveau 2 |
|---|---|---|
| `compare_chunks` | `data.ml.p_duplicate`, `is_duplicate`, ou `abstained` avec `reason` ; la phrase `reason.message` le résume | idem, décidé avec les vecteurs de code ; si ce modèle s'abstient, `data.ml.depth1` donne à côté la réponse du modèle du niveau 1, sans fusion |
| `check_diff` | `data.ml.probable_duplicates` pour les fonctions modifiées, résumé dans `recommendation` | + `data.ml.nearest_existing` : les fonctions existantes les plus proches de chaque fonction modifiée |
| `find_duplicates`, `scan_repo` | `data.ml.probable_duplicates` (code de production d'abord, tests comptés à part) et son résumé | idem, pistes trouvées aussi par proximité de sens |
| `find_existing_implementation` | inchangé | candidats `"evidence": "G3_VECTOR"` : proximité de sens, jamais une preuve |
| `estimate_resource_cost` | `data.ml.cost` : classes de coût, alerte éventuelle, ligne la plus coûteuse | idem |
| `index_repository`, `update_index` | inchangé | `data.ml.vectors` : fonctions encodées, `complete` |

Règles qui ne dépendent pas du niveau :

- aucun score appris ne change un verdict : `FAIL` ne vient que du moteur déterministe et de la politique du dépôt ;
- un modèle qui n'est pas sûr s'abstient et donne sa raison ;
- au chargement, `sci` vérifie les empreintes du bundle, les opérateurs des graphes ONNX et le drapeau d'audit : un bundle non audité est refusé (`data.ml.available: false` avec la raison) et la réponse déterministe est rendue telle quelle.

Temps : au niveau 2, une demande explicite élargit les budgets (10 s pour les outils interactifs, 600 s pour les outils à l'échelle du dépôt). Le premier `index_repository` de niveau 2 encode toutes les fonctions ; les suivants ne réencodent que ce qui a changé (cache `vectors-*.bin` dans le répertoire `sci-v1` du dépôt Git). Mémoire : `SCI_MODULE_CACHE_MB` (8 par défaut) borne le cache des modules analysés ; une valeur plus petite échange du temps contre de la mémoire sur les grands dépôts. `SCI_ENCODER_THREADS` fixe le nombre de fils de l'encodeur.

Le détail des trois niveaux, avec les mesures : [DEPTH.md](DEPTH.md).

### Outils qui lisent le répertoire de travail

Un outil appelé sans `head` lit le répertoire de travail. Si `HEAD` est indexé, il reprend l'index de `HEAD` pour les fichiers inchangés et n'analyse que les fichiers modifiés : `index_repository` une fois suffit. `update_index` (`"base":"HEAD","head":"WORKTREE"`) reste utile après une série de modifications : il publie l'index du répertoire de travail, que les appels suivants relisent sans rien recalculer.
