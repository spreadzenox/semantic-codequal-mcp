# ADR-002 — Licence permissive et composition des artefacts

## Statut

Proposé.

## Contexte

Le cœur Rust et le serveur MCP en ligne doivent pouvoir être intégrés, hébergés et redistribués sous licence permissive. Les binaires natifs, modèles, tokenizers, tables de substitution et corpus ont chacun leur provenance et leurs conditions applicables. Le graphe Cargo ne suffit pas pour inventorier un artefact déployé.

## Décision

Distribuer le code du cœur, du CLI, de l’API et du serveur MCP sous `MIT OR Apache-2.0`. Déclarer cette expression SPDX dans les métadonnées des crates et inclure les textes et notices requis dans les futures distributions. Le runtime applicatif, avec ses dépendances directes, transitives, natives, chargées à l’exécution et ses composants embarqués, exclut GPL et AGPL. L’allowlist initiale couvre MIT, Apache-2.0, les licences permissives reconnues après examen (`BSD-2-Clause`, `BSD-3-Clause`, `ISC` par exemple) et les cas explicitement vérifiés comme la distribution SQLite dédiée au domaine public ou `Apache-2.0 WITH LLVM-exception`. Chaque option de compilation livrée passe le même contrôle. [SQLite — copyright](https://sqlite.org/copyright.html), [exception LLVM, SPDX](https://spdx.org/licenses/LLVM-exception.html).

En CI, vérifier les expressions SPDX avec `cargo deny check licenses` sur les cibles et jeux de features livrés. Inventorier séparément dans une nomenclature (SBOM) les binaires natifs, les fournisseurs ONNX activés et les fichiers effectivement embarqués ou téléchargés au déploiement. Valider leurs notices et leur licence pour la version et le digest retenus. Les licences amont d’ONNX Runtime, de Z3 et d’Alive2 sont des points de départ pour ce contrôle, qui inclut leurs dépendances effectives. [cargo-deny](https://embarkstudios.github.io/cargo-deny/checks/licenses/cfg.html), [ONNX Runtime](https://github.com/microsoft/onnxruntime/blob/main/LICENSE), [Z3](https://github.com/Z3Prover/z3/blob/master/LICENSE.txt), [Alive2](https://github.com/AliveToolkit/alive2/blob/master/LICENSE).

Suivre pour chaque corpus, poids, tokenizer, sortie de distillation et matrice diffusée la source, la révision, le digest, la licence, les obligations et les droits établis pour l’entraînement, l’usage en service et la redistribution. Conserver la traçabilité par exemple d’entraînement. Publier uniquement les artefacts dont les droits couvrent le mode de livraison. Les dépendances et corpus hors ligne sont inventoriés dans leur chaîne propre. Leur présence dans `ml/` ne leur confère aucun droit d’intégration au runtime.

## Compromis

| Dimension | Compromis |
| --- | --- |
| Couverture | Certains modèles, corpus ou bibliothèques deviennent inéligibles, et les fonctions associées peuvent être différées. |
| Précision | La sélection des corpus peut réduire la diversité des clones et optimisations. Mesurer la couverture par famille avant promotion. |
| Rigueur formelle | Un solveur ou adaptateur dont la composition de livraison est opaque reste indisponible au déploiement. La preuve reste limitée aux capacités effectivement livrées. |
| Latence | Contrôles effectués à la construction et à la publication. Le choix de fournisseurs natifs peut modifier la performance CPU. |
| Complexité | Maintenir deux inventaires (Cargo et artefacts réels) et documenter la provenance des données et modèles. |

## Alternatives rejetées

- Distribuer le cœur ou le serveur sous GPL/AGPL, ce qui contredirait la décision d’un cœur permissif.
- Introduire une dépendance GPL/AGPL derrière une feature ou un service annexe requis en production, ce qui la ferait entrer dans le périmètre du runtime.
- Accepter des poids ou du code parce que leur dépôt est public, ce qui laisse les droits d’usage et de distribution indéterminés.

## Risques & mitigations

- **Licence transitive ou modifiée.** Bloquer la promotion en cas d’expression inconnue ou d’inventaire incomplet, et réévaluer les changements de version, de features ou d’image. Vérifier les bibliothèques chargées lors d’un test de démarrage et d’inférence représentatif.
- **Confusion entre licence du modèle et du corpus.** Vérifier les droits pour les deux et consigner les décisions de redistribution des dérivés. Maintenir les refus au niveau des artefacts et choisir un substitut à provenance vérifiable.
- **Omission de notices.** Construire les notices à partir de la nomenclature et vérifier leur inclusion avant diffusion.
