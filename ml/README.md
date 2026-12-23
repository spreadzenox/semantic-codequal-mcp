# ML Harness — Jobs GPU Modal sécurisés (0 $ par défaut)

Harnais local pour préparer des jobs GPU Modal **sans jamais lancer de GPU sans
validation explicite**. Toutes les vérifications et tests s'exécutent hors ligne.

## Installation locale (VPS)

```sh
uv sync --project ml --group dev
```

L'environnement local ne contient que le SDK léger `modal` (pas de `torch` ni
`transformers`). Les paquets GPU lourds sont déclarés uniquement dans l'image
distante `sci_ml_jobs.modal_app.REMOTE_IMAGE_SPEC`.

## Commandes

```sh
# Tests et lint
uv run --project ml pytest -v
uv run --project ml ruff check .

# Planification hors ligne (aucun appel réseau, 0 $ dépensé)
uv run --project ml python -m sci_ml_jobs.modal_app --dry-run \
  --gpu L4 --timeout-s 600 --budget-cap 10.0 --db /tmp/sci-ml-budget.sqlite3
```

La CLI `--dry-run` valide la réservation budgetaire, résout les paramètres,
affiche un plan JSON (GPU, timeout serveur, coût réservé max, volume temporaire
et commande de suppression `modal volume rm ... --yes`) puis libère la
réservation avec un coût réel nul.

Sans `--dry-run`, la CLI refuse toute exécution GPU réelle. Aucun appel
`modal run`, `modal deploy` ou réseau GPU n'est effectué par ce harnais tant
qu'une exécution réelle n'a pas été explicitement validée.

## Registre budget (`sci_ml_jobs.budget`)

- SQLite local configurable (`SCI_ML_BUDGET_DB` ou `--db`), hors dépôt Git.
- Profils allowlistés uniquement : `L4`, `L40S`, `A100-80GB`, avec tarifs
  horaires Modal de référence (CPU/RAM inclus) documentés dans
  `docs/research/gpu-providers-comparison.md` § 4 :
  - L4 ≈ 0,899856 $/h, L40S ≈ 2,149056 $/h, A100-80GB ≈ 2,847456 $/h.
- Marge configurable (15 % par défaut) ajoutée pour stockage/startup.
- Refus fail-closed si profil inconnu, timeout `<= 0` ou `> max_timeout_s`
  (3600 s par défaut), ou si
  `coût réservé + réservations actives + déjà dépensé > budget_cap_usd`
  (10,0 $ par défaut).
- Cycle de vie : `reserve() -> job_id`, `mark_running()`,
  `settle(job_id, actual_cost_usd, status)`, `expire_stale()` (libère les baux
  expirés) et `summary()`.

## Manifestes d'artefacts (`sci_ml_jobs.manifest`)

`build_manifest(...)` produit un JSON déterministe avec `model_name`,
`artifact_type` (`onnx`, `tokenizer`, `calibration`, `code_blosum`),
`ir_version`, `git_commit`, `created_at_utc`, `files` (`path`, `sha256`,
`size_bytes`) et `metrics`.

`verify_manifest(manifest_path, root_dir)` échoue explicitement si un fichier
manque, si sa taille diverge, si son digest SHA-256 diverge ou si un chemin
sort du répertoire racine.

## Sécurité et règles financières

- **0,00 $ dépensé** : ne jamais lancer `modal run` / `modal deploy` ni d'appel
  réseau GPU sans autorisation explicite.
- Ne jamais lire, afficher ni journaliser `~/.modal.toml` ni aucune variable
  d'environnement sensible.
- Vérifier le manifeste SHA-256 après rapatriement, puis seulement supprimer le
  volume temporaire (`cleanup_temporary_volume` / `modal volume rm`).
