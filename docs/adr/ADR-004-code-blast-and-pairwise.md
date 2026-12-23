# ADR-004 — Code-BLAST et modèle pairwise

## Statut

Proposé.

## Contexte

Des fragments dupliqués peuvent commencer et finir au milieu d’une même fonction, et les entrées de `compare_chunks` peuvent être de tailles différentes et choisies indépendamment de l’index. Un service CPU doit limiter le nombre de comparaisons complètes, conserver les bornes du diagnostic et qualifier les signaux probabilistes.

## Décision

Indexer un flux d’opcodes IR avec profondeur et frontières de blocs, ainsi que des motifs PDG Weisfeiler–Lehman à 1–2 hops. Chercher par *spaced k-mers* et minimizers, filtrer les graines par DUST/IDF et étendre avec X-drop et Smith–Waterman local borné à gaps affines. Utiliser une matrice Code-BLOSUM de log-odds apprise sur clones OSS et refactorisations vérifiées. Publier les bornes exactes de l’alignement reconstruit, ses gaps, sa couverture, une E-value calibrée et les contraintes de factorisation (`live_in`, `live_out`, effets, alias et sorties de contrôle). Voir [pipeline d’alignement](../02-architecture-and-ir.md#4-code-blast-et-modèle-pairwise). [Statistiques d’alignement local, NCBI](https://www.ncbi.nlm.nih.gov/BLAST/tutorial/Altschul-1.html).

Combiner embeddings multi-échelles (`CodeRankEmbed`, évalué en ONNX CPU), index HNSW et candidats structurels pour le rappel Type-4. Le comparateur arbitraire utilise un cross-encoder léger sur les paires courtes ou une late interaction par fenêtres sur les longues, alimenté par tokens, différences IR et masques de disponibilité et d’inconnues. Le calibrer sur des dépôts et familles exclus de l’entraînement. Le résultat publie `similarity_pct`, `is_duplicate` et l’un des cinq statuts `PROVEN_EQUIVALENT`, `PROVEN_CONDITIONAL`, `PROBABLE`, `PROVEN_DIFFERENT`, `INSUFFICIENT_INFO`. Le modèle peut fournir le signal `PROBABLE`. Les trois statuts prouvés nécessitent une preuve ou un témoin validés. [CodeRankEmbed](https://huggingface.co/nomic-ai/CodeRankEmbed), [HNSW](https://arxiv.org/abs/1603.09320).

Appliquer la cascade G1 exact/normalisé → G2 structurel/Code-BLAST → G3 pairwise/vecteur → G4 preuve. Les signaux probabilistes produisent `WARN` par défaut. `FAIL` relève d’une preuve applicable ou d’un seuil configuré explicitement, avec exemptions versionnées et justification conservée.

## Compromis

| Dimension | Compromis |
| --- | --- |
| Couverture | Double indexation et fenêtres multi-échelles améliorent le rappel intra-fonction et Type-4. La recherche par graines et le top-k restent soumis aux budgets. |
| Précision | Filtrage, calibration par longueur et contraintes de frontière réduisent l’impact du boilerplate et des alignements partiels. |
| Rigueur formelle | Les preuves de normalisation et G4 établissent les statuts formels. Les E-values et les scores pairwise servent à la recherche et aux décisions probabilistes configurées. |
| Latence | Étendre seulement les candidats retenus et limiter la dépense de cellules, de fenêtres et de solveur. Les grands fragments peuvent demander une recherche paginée. |
| Complexité | Maintenir matrice, index, différents modèles et calibrations épinglés avec une chaîne reproductible de correspondance vers le code source. |

## Alternatives rejetées

- Comparer uniquement des fonctions complètes, ce qui manque les sous-régions dupliquées et leurs frontières.
- Utiliser une similarité vectorielle seule, ce qui laisse les limites source et les divergences d’effets insuffisamment caractérisées.
- Exécuter un solveur ou l’alignement quadratique exhaustif pour chaque paire, ce qui dépasse le budget de latence et de calcul.

## Risques & mitigations

- **Perte de rappel en basse complexité ou sur des clones courts.** Mesurer rappel par strate, conserver la branche structurelle et permettre la comparaison directe. Exposer la couverture, les extensions tronquées et les E-values non calibrées.
- **Fuite entre corpus d’entraînement et de validation.** Séparer lignées de clones et dépôts, dédupliquer les variantes, et valider sur paires difficiles avec différences d’effets et d’exceptions.
- **Refactoring proposé sur frontières incompatibles.** Rendre le diagnostic de factorisabilité traçable et vérifier l’équivalence d’une extraction sur la nouvelle interface avant automatisation.
