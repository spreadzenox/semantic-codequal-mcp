# V3-2 — Preuve de séquences Python

**Seuil atteint.** Le scoreur officiel termine avec le code 0. La couverture combinée atteint 8 996 fonctions sur 10 000 (89,96 %), au-dessus du seuil de 65 % et de la cible de 75 %. Aucune fausse preuve sur 100 000 négatifs, et le rappel positif reste de 70 %.

| Mode | Fonctions | Taux | IC à 95 % | Régions locales | Cible 75 % |
|---|---:|---:|---:|---:|:---:|
| v2 | 108 | 1,08 % | 0,727–1,485 % | 0 | non |
| +lift | 809 | 8,09 % | 5,939–10,376 % | 866 | non |
| +world | 6 042 | 60,42 % | 57,577–63,220 % | 16 203 | non |
| combined | 8 996 | 89,96 % | 88,222–91,543 % | 16 674 | oui |

Les intervalles proviennent de 2 000 rééchantillonnages appariés des 455 composants (graine 138). Le [résultat brut](v3-2-proof-report.json) conserve la précision du scoreur. Les modes v2 et +lift sont inchangés par rapport au point de contrôle V2p.

**Dépendance aux résumés de boucle.** Parmi les 8 996 fonctions certifiées en mode combiné, 2 954 contiennent au moins une boucle repliée en résumé opaque. Sans ces résumés, l’union de v2, +lift et +world couvre 6 743 fonctions (67,43 %). Le seuil de 65 % tient donc sans eux, de peu. La cible de 75 % exige les résumés. Un résumé modélise la boucle comme un événement opaque. Il ne dit rien de sa sémantique (voir plus bas).

## Évaluateur `OPAQUE + VER`

Le module `crates/sci-verify/src/sequence/outcome.rs` évalue toute la fonction en un arbre de résultats (`OutcomeTree`). Une instruction inconnue ne rend plus la fonction inanalysable. Elle devient un événement explicite, ordonné et jamais supposé pur.

* **Valeurs.** Elles forment un SSA gardé de termes `SymExpr` partagés par hachage (hash-consing). Les littéraux, liaisons locales et opérateurs scalaires dont l’analyse de monde prouve qu’ils ne peuvent pas déclencher de code utilisateur (dispatch) deviennent des expressions typées. Les lectures mémoire deviennent des lectures à version explicite. Une jonction devient un `Phi` dont chaque bras porte la condition de chemin entrante.
* **Événements opaques.** Chaque `Memory::Opaque` de `analyze_world` donne exactement un `OpaqueStep`, dans l’ordre du programme. Un step porte un site, un nonce, une garde de chemin, ses arguments, les versions lues et une nouvelle version `VER` par racine écrite. Il enregistre aussi les effets, la trace d’événements et son arête exceptionnelle (propagée, traitée ou absente). Ses résultats sont des sorties fraîches `StepOut`. Ce traitement couvre les appels, attributs, mutations, `import` et définitions de classe. Il couvre aussi les opérateurs, indexations et décompositions sur valeurs non scalaires, qui peuvent déclencher du code utilisateur.
* **Versions.** Les versions avant et après une mutation diffèrent toujours. À une jonction divergente, chaque racine et la trace reçoivent un `VerPhi` ou `TracePhi` frais, propre au bloc. Le plus grand compteur n’est jamais repris.
* **Sorties.** Chaque sortie explicite (`return`, `raise`) donne une feuille `Ret` ou `Raise`, avec la valeur, la trace des effets et les versions des racines échappées. Les feuilles forment une liste de décision `Ite`, gardée par des conditions de chemin mutuellement exclusives. Un gestionnaire `except` est atteint sous la condition `Raised(site)`. La propagation implicite d’une exception reste attachée au step, ou à la lecture listée, qui peut lever.
* **Boucles.** Le mode +world s’abstient sur tout cycle. Le mode combined replie chaque boucle naturelle extérieure en un step résumé, qui lit les entrées vivantes et élargit (widening) toute racine écrite ou allouée dans la boucle vers une version fraîche. Les valeurs de la boucle deviennent des termes `LoopOut`, indexés par l’état d’entrée. Chaque arête de sortie est gardée par une condition opaque `LoopExit`. Si un relèvement É13 rejoué porte sur la boucle, son terme de séquence canonique remplace la valeur produite ou le contenu de la liste fraîche (426 fonctions).
* **Rejeu.** `replayed` vaut vrai seulement si deux contrôles réussissent. `replay_outcome_tree` vérifie le condensat BLAKE3 canonique, l’ordre topologique de l’arène, la correspondance un-à-un entre steps et événements du monde (nonces, racines écrites), l’ordre des steps, la fraîcheur des versions et l’ensemble exact des sorties atteignables. Une seconde passe indépendante relance ensuite l’abaissement du source authentifié, le monde, les relèvements et l’évaluation, et doit retrouver le même `WorldState` et le même condensat. `closed` exige aussi l’absence de `f.assumptions` ouvertes.

Sur les 8 996 modèles certifiés, on compte 91 751 steps opaques, 22 089 sites de propagation implicite hors steps et au plus 18 chemins par fonction.

## Abstentions

Une ligne non certifiée reçoit la première cause rencontrée : entrée, budget, construction refusée, puis hypothèse ouverte.

| Cause | combined | +world |
|---|---:|---:|
| Source invalide, décorateur ou `async def` à l’entrée | 742 | 742 |
| Budget de 1 024 valeurs ou 256 blocs dépassé | 45 | 45 |
| `yield`, `yield from`, `await` (générateurs, coroutines) | 110 | 110 |
| `exec`, `eval`, `locals`, `vars`, `globals`, `compile` | 67 | 67 |
| Hypothèse de liaison ouverte (récursion par nom global) | 40 | 16 |
| Boucle non relevée | — | 2 978 |
| Budget de 64 chemins dépassé | 0 | 0 |
| Échec de rejeu | 0 | 0 |
| **Total** | **1 004** | **3 958** |

Le budget de chemins existe mais aucune fonction du corpus ne l’atteint. Une jonction fusionne les chemins au lieu de les dupliquer.

## Équivalence

Le chemin de preuve d’équivalence est inchangé. L’évaluateur sert seulement à la couverture. `verify_ir_equivalence` et `verify_module_equivalence` refusent toujours toute preuve dès qu’un événement opaque n’est pas couvert par un relèvement ou une feuille scalaire. Ils ne fusionnent ni ne réordonnent jamais deux appels opaques.

Le passage final donne zéro fausse preuve sur 100 000 négatifs, avec 2 500 divergences attestées et 97 500 abstentions (97,5 %). Sur 2 000 positifs, 1 400 égalités sont démontrées (rappel de 70 %) et 600 restent indéterminées. De nouveaux tests vérifient qu’un ordre d’appels opaques différent, un retour dépendant d’un appel opaque, ou une mutation cachée entre deux lectures donnent `Unknown` par les trois points d’entrée. Les arbres de résultats des deux côtés restent distincts.

## Protocole

Le pilote mélange les 112 000 lignes (graine 138). Il ne transmet que le texte source avec un numéro de corrélation, puis rétablit les identifiants pour le scoreur officiel. Les champs `template`, `category`, `inputs`, `idiom`, `size`, `repo`, `module`, `label` et `equivalent` ne sont jamais transmis. Aucune fonction du corpus n’est exécutée. Le dénominateur inclut les refus et les dépassements de budget. Le flux en mode release a pris 121,02 s, hors préparation et notation (98,97 s au point V2p).

Le développement et le réglage ont utilisé un corpus indépendant de 4 000 fonctions extraites de `/usr/lib/python3/dist-packages`, hors `bench/v3_proof`. Le banc n’a servi qu’aux passages complets et aux comptes agrégés ci-dessus. Sur ce corpus de développement, le mode combined atteint 82,3 % et +world 66,3 %.

## Limites

Une fonction couverte a toutes ses sorties observables modélisées. Cela ne signifie pas qu’elles soient interprétées. Un step opaque reste une fonction non interprétée de ses entrées et versions. Un résumé de boucle ne décrit que les entrées vivantes, les racines élargies et des sorties gardées opaques. Il sur-approxime le comportement sans l’expliquer. La couverture combinée mesure donc la capacité à représenter la fonction de façon fermée et rejouable, pas la capacité à prouver des propriétés de ses boucles. Le scoreur fait confiance aux booléens fournis. Leur sens est celui défini ci-dessus.

**Contrôles.** Intégrité du corpus, ABI v2 (64 lignes), formatage et Clippy validés. Les 482 tests Rust passent, dont 50 pour sci-norm et 17 pour la suite de séquences.
