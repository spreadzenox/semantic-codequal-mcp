# ADR-005 — Noyau de coût imbriqué et distillation

## Statut

Proposé.

## Contexte

Le coût d’un site dépend des boucles dominantes, des appels et de la durée de vie des allocations. Une opération intrinsèquement lourde, comme une multiplication matricielle, peut déjà être raisonnablement optimisée. Inversement, des concaténations ou matérialisations réglables par une transformation équivalente peuvent coûter davantage que l’algorithme ne l’exige.

## Décision

Construire dans `sci-cost` un noyau déterministe qui sépare coût intrinsèque, amplification par nesting et écart d’optimalité. Propager des résumés paramétriques sur le graphe d’appels. Suivre séparément calcul CPU, pic de mémoire vivante et volume alloué, avec contrats versionnés pour stdlib, `NumPy`, `Polars`, `Pandas`, ORM et JSON. Mesurer l’`optimality_gap` par rapport à une transformation candidate équivalente pour un domaine explicite, en publiant les métriques et les hypothèses du gain. Voir [protocole de coût et de distillation](../02-architecture-and-ir.md#5-noyau-de-coût-déterministe-imbriqué-et-distillation).

Le teacher associe les analyses sur IR, la calibration isolée avec scaling multi-`N` (dont `memray` pour les allocations), et des paires OSS/LLM validées par équivalence et speedup mesuré. Les labels de charge et d’écart suivent des masques distincts. Le student ONNX reçoit le chunk, le contexte de nesting, les masques de disponibilité et d’inconnues. Il prédit classes de temps et mémoire, coûts amplifiés, écart d’optimalité, famille d’anti-pattern et incertitude calibrée. La sortie d’une dimension passe à `UNKNOWN` si un appel opaque peut dominer, si la couverture est insuffisante ou si le cas sort du domaine calibré. L’inférence est CPU sur le VPS et les expériences de distillation sont hors ligne. [Memray](https://github.com/bloomberg/memray).

## Compromis

| Dimension | Compromis |
| --- | --- |
| Couverture | Les résumés apportent une couverture croissante des bibliothèques. Les appels dynamiques sans contrat et les récursions mal bornées peuvent provoquer une abstention. |
| Précision | Les expressions imbriquées captent l’amplification. Les prédictions de constantes et d’optimalité dépendent du profil matériel, des formes et de la représentativité des mesures. |
| Rigueur formelle | La preuve d’équivalence qualifie une transformation et son domaine. Les estimations de gain restent des mesures ou des prédictions avec incertitude. |
| Latence | Cacher les résumés déterministes et utiliser un modèle CPU léger. Mesures et entraînement restent hors du chemin de service. |
| Complexité | Maintenir catalogue de contrats, bancs de mesure isolés, jeux appariés et suivi de la calibration du student. |

## Alternatives rejetées

- Attribuer une classe par opération isolée, ce qui masque les appels et allocations amplifiés par les boucles.
- Prendre un profilage à une seule taille comme référence, ce qui confond les constantes, les régimes et la croissance des coûts.
- Assimiler un gros coût à un anti-pattern ou entraîner un modèle direct sans teacher, ce qui dégrade la provenance du diagnostic et sa fiabilité hors distribution.

## Risques & mitigations

- **Labels faux ou bruyants.** Exiger équivalence et mesure reproductible pour les paires positives, contrôler la variabilité inter-taille et les régressions mémoire, et conserver les cas censurés comme tels.
- **Amplification mémoire erronée.** Tester allocation éphémère, accumulation, échappement, alias et rétention par cache. Consigner simultanément volume alloué et pic réel.
- **Student surconfiant.** Valider sur dépôts et familles de refactorisation tenus à part, calibrer par régime et appliquer les règles d’abstention pour les appels opaques. Utiliser le noyau comme source des bornes établies.
