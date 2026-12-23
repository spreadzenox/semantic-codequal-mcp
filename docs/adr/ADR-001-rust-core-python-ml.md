# ADR-001 — Cœur Rust et chaîne ML hors ligne

## Statut

Proposé.

## Contexte

Le CLI, l’API de bibliothèque et le serveur MCP doivent partager le même moteur et des résultats reproductibles. L’exécution (analyse, cache, index et inférence) vise un VPS de 4 vCPU avec environ 5,6 Go de RAM libres. Le GPU ponctuel via API (RTX 3090/4090, budget de 10–30 € par campagne) sert à l’entraînement et à la distillation.

## Décision

Construire le cœur et les trois interfaces en Rust dès le premier MVP. `sci-core` orchestre les crates métier et fournit les types de réponse. `sci-cli` et `sci-mcp` adaptent cette API à leur transport. Le frontend cible Python, puis TypeScript, puis C/C++/Rust. Après le MVP commun, Code-BLAST/pairwise et le noyau de coût/distillation progressent en parallèle. Voir [architecture et IR](../02-architecture-and-ir.md).

Confiner les dépendances Python de préparation, calibration, entraînement, distillation et export à `ml/`. Le contrat avec `sci-ml` comprend le graphe ONNX, le tokenizer et un manifeste des signatures de tenseurs, des features ordonnées, de la calibration, des versions et des digests. Charger ces artefacts localement dans `ort` avec le fournisseur CPU. Les contrats d’inférence incluent les masques de modalités et d’inconnues. Ajouter des adaptateurs Rust pour les bibliothèques et outils natifs de vérification. Vérifier la parité des tokens, du prétraitement et des résultats entre la chaîne d’export et l’inférence de production sur un jeu de référence. [Interface Rust `ort`](https://github.com/pykeio/ort), [ONNX Runtime](https://github.com/microsoft/onnxruntime).

## Compromis

| Dimension | Compromis |
| --- | --- |
| Couverture | Le backend CPU et l’export ONNX limitent le choix initial des architectures de modèle. Les capacités purement statiques restent disponibles en mode dégradé. |
| Précision | Une quantification peut réduire la qualité. Mesurer la dérive des scores et recalibrer l’artefact exact avant promotion. |
| Rigueur formelle | Une API commune réduit les divergences CLI/MCP. La qualité des certificats dépend des profils sémantiques et du sous-ensemble des vérificateurs. |
| Latence | Rust et les budgets de concurrence permettent un seul service à dimensionner. Charger les sessions ONNX à la demande introduit un coût à froid mesurable. |
| Complexité | Deux chaînes de développement et une frontière FFI imposent des contrats et des tests de parité explicites. |

## Alternatives rejetées

- Un cœur Python puis une réécriture Rust, qui imposerait deux implémentations de la sémantique métier et une migration du cache.
- Un service Python d’inférence ou un sidecar, qui introduirait un second runtime et de la sérialisation en production.
- De l’inférence GPU continue, qui dépasserait le profil du VPS et l’enveloppe prévue.

## Risques & mitigations

- **Incompatibilité ONNX ou CPU.** Épingler l’opset, le tokenizer et la paire `ort`/ONNX Runtime. Faire un test de chargement et un benchmark RSS/p95 sur le VPS cible pour chaque artefact. Exposer l’indisponibilité des modèles qui échouent aux contrôles et préserver les résultats statiques.
- **Concurrence native excessive.** Régler les pools du moteur, d’ONNX Runtime et de la vérification à partir d’un budget partagé. Mesurer la mémoire crête lors de l’indexation et de l’inférence simultanées.
- **Dérive entre axes.** Versionner et tester le schéma commun sur les mêmes fixtures, avec activation indépendante des artefacts par capacité.
