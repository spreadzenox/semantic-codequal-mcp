# Profondeur : ce que chaque niveau coûte et ce qu'il rapporte

[English](DEPTH.md) · [Résultats complets](RESULTS.md) (en anglais) · [Charges utiles exactes](MCP-QUICKSTART.md)

`depth` dit combien de travail sci peut fournir pour répondre. Il fonctionne comme un budget de réflexion : l'appelant dit combien de temps il peut attendre.

- **Niveau 0** : le cœur déterministe seul. C'est la seule partie qui peut bloquer un changement.
- **Niveau 1** : de petits réseaux lisent ce que le cœur mesure. Ils répondent à « ces deux fonctions sont-elles des doublons ? » par une probabilité, et désignent la ligne coûteuse d'une fonction.
- **Niveau 2** : un encodeur de code tourne sur votre processeur. sci retrouve une fonction par son sens, même réécrite sous un autre nom, et montre les fonctions existantes les plus proches de chaque changement.

Le verdict (`PASS`, `WARN`, `FAIL`, `UNKNOWN`) ne dépend jamais de la profondeur. Tout ce que les modèles ajoutent est un avis, marqué `ML_CALIBRATED` ou `G3_VECTOR`.

## Le compromis en un tableau

| | Niveau 0 | Niveau 1 | Niveau 2 |
|---|---|---|---|
| **Coût** | | | |
| À télécharger | rien | 3,4 Mo | 513 Mo |
| Après une modification : mise à jour, recherche, contrôle (médiane) | 473 ms | 609 ms | 1,44 s |
| Idem, 9 fois sur 10 sous | 855 ms | 958 ms | 2,23 s |
| Première modification d'une session | 914 ms | 966 ms | 6,63 s |
| Mémoire du serveur en session | 133 Mo | 169 Mo | 1,7 Go |
| Premier index, pour 100 000 lignes | 11,1 s | 11,1 s | 8 min 07 s sur un serveur partagé à 4 cœurs, 2 min 52 s sur 8 cœurs dédiés |
| Recherche de doublons sur 170 409 lignes : mémoire | 2,6 Go | 2,6 Go | 4,2 Go |
| **Gain** | | | |
| Réécritures d'une fonction existante reconnues comme doublons | 0 sur 45 | 28 sur 45 | 25 sur 45 |
| Fonction retrouvée dans les 10 premières à partir du brouillon de l'agent | 11 sur 68 | 11 sur 68 | 68 sur 68 |
| Fonction réécrite à l'aveugle, retrouvée dans les 10 premières | 12 sur 50 | 12 sur 50 | 48 sur 50 |
| Doublons, F1 strict sur le jeu d'audit | 0,29 | 0,64 | 0,90 |
| Doublons réécrits, F1 sur le jeu d'audit | 0,20 | 0,29 | 0,85 |

Les temps sont mesurés avec un serveur MCP déjà lancé, comme le vit un agent, sur une machine partagée à 4 cœurs, avec 68 modifications réelles d'agents sur trois dépôts. Protocole et réserves : [RESULTS.md](RESULTS.md).

## Quel niveau, quand

| Situation | Niveau | Pourquoi |
|---|---|---|
| Intégration continue, seul le verdict compte | 0 | Rien à télécharger, rien que des preuves et des bornes. |
| L'agent est en train d'écrire | 1 | Coûte 129 ms de plus par modification et transforme « indéterminé » en « doublon probable, p = 0,97, ouvrez ces deux fonctions ». |
| Avant d'écrire une nouvelle fonction | 2 | La recherche par le sens retrouve la fonction existante sous un autre nom. |
| Revue de code d'une modification | 2 | L'agent peut attendre ; les pistes sont trouvées par le sens autant que par la forme. |
| Audit du dépôt entier | 1, ou 2 sur un petit dépôt | Au niveau 1, un dépôt de 170 409 lignes est couvert en deux appels ; au niveau 2, un appel note 1 824 de ses 7 230 paires candidates en 9 min 14 s. |
| Machine avec peu de mémoire, ou très grand dépôt | 0 ou 1 | Le niveau 2 garde l'encodeur en mémoire (1,7 Go pour le serveur). |

## Le régler

Par ordre de priorité :

1. **Par appel.** Chacun des huit outils d'analyse accepte `"depth": 0 | 1 | 2`.
   ```json
   {"repo": ".", "head": "WORKTREE", "depth": 2}
   ```
2. **Par machine.** `SCI_DEPTH` dans l'environnement du serveur. `sci init --client claude --depth 2` l'écrit dans la configuration MCP du client.
3. **Par défaut.** Niveau 1 si les modèles sont installés, niveau 0 sinon.

`max_depth` dans `.sci-gate.toml` plafonne les trois pour un dépôt, par exemple `max_depth = 1` en intégration continue.

Un niveau demandé qui n'est pas installé retombe sur le niveau inférieur, et la réponse le dit dans `data.ml.depth` (`requested`, `effective`, `note`). La réponse déterministe n'est jamais retenue.

## Ce que l'agent lit à chaque niveau

| Outil | Le niveau 1 ajoute | Le niveau 2 ajoute |
|---|---|---|
| `compare_chunks` | `data.ml.p_duplicate` et `is_duplicate`, ou `abstained` avec sa `reason` ; `reason.message` le dit en une phrase | la même chose, décidée avec les vecteurs de code ; si ce modèle s'abstient, `data.ml.depth1` donne à côté la réponse du modèle du niveau 1, sans fusion |
| `check_diff` | `data.ml.probable_duplicates` pour les fonctions modifiées, résumé dans `recommendation` | `data.ml.nearest_existing` : les fonctions existantes les plus proches de chaque fonction modifiée |
| `find_duplicates`, `scan_repo` | `data.ml.probable_duplicates`, code de production d'abord, tests comptés à part | des pistes trouvées aussi par proximité de sens |
| `find_existing_implementation` | rien | des candidats `"evidence": "G3_VECTOR"` : proximité de sens, jamais une preuve |
| `estimate_resource_cost` | `data.ml.cost` : classes de coût, alerte si elle se justifie, ligne la plus coûteuse | la même chose |
| `index_repository`, `update_index` | rien | `data.ml.vectors` : fonctions encodées, et si l'index est `complete` |

## Le temps, en détail

Avec un serveur déjà lancé (médiane sur 68 modifications) :

| Appel après une modification | Niveau 0 | Niveau 1 | Niveau 2 |
|---|---|---|---|
| `update_index` | 282 ms | 311 ms | 794 ms |
| `find_existing_implementation` | 64 ms | 97 ms | 184 ms |
| `check_diff` | 138 ms | 198 ms | 374 ms |
| Les trois ensemble | 473 ms | 609 ms | 1,44 s |
| En plus du niveau 0, par fonction modifiée | | 129 ms | 836 ms |

Trois choses à savoir sur le niveau 2 :

- **Le premier index encode chaque fonction une fois.** Il lit les 128 premiers jetons de chaque fonction, ce qui suffit à la reconnaître. Sur notre serveur partagé à 4 cœurs, sans rien d'autre en cours, cela prend 8 min 07 s pour 100 000 lignes sur les trois dépôts du banc pris ensemble : 6 min 20 s sur rich, 6 min 52 s sur sqlglot, et 12 min 37 s sur peewee, dont le code contient environ deux fois plus de fonctions par ligne. Sur des cœurs dédiés, l'encodeur lit environ 2 366 jetons par seconde avec 8 fils et 1 242 avec 4 : 2 min 52 s et 5 min 28 s pour 100 000 lignes. L'index peut être interrompu : les vecteurs sont mis en cache au fur et à mesure, et l'appel suivant reprend. Depuis un terminal, `sci index --depth 2` s'en charge, affiche sa progression chaque minute et reprend où il s'est arrêté.
- **Ensuite, seules les fonctions modifiées sont réencodées**, ce qui garde une modification interactive.
- **La ligne de commande charge l'encodeur chaque fois qu'elle a du code nouveau à encoder** : 4,74 s pour un `update-index` après une modification, contre 591 ms au niveau 1. Un appel qui trouve ses vecteurs déjà enregistrés ne le charge pas (954 ms pour le `check-diff` qui suit). Le serveur MCP le charge une seule fois, en arrière-plan, dès son démarrage. Un appel qui arrive avant que l'encodeur soit prêt l'attend tant que son budget de temps le permet : une modification envoyée à l'instant où le serveur démarre prend 6,63 s, les suivantes 1,44 s. Passé ce budget, sci répond sans l'encodeur et le dit (`data.g3.reason` pour une recherche, `data.ml.depth.note` pour un contrôle) : il suffit de redemander quelques secondes plus tard.

Le niveau 2, demandé dans un appel ou configuré avec `SCI_DEPTH`, élargit les budgets de temps : 10 s pour les outils interactifs, 600 s pour ceux qui parcourent le dépôt. Une analyse du dépôt qui épuise son budget rend ce qu'elle a, marque la réponse comme incomplète, et note les paires restantes à l'appel suivant.

Sous le niveau 2, les outils qui parcourent le dépôt (`index_repository`, `scan_repo`, `find_duplicates`) ont 60 s par appel. Ce n'est pas assez pour un grand dépôt. Sur 51 dépôts analysés au niveau 1 sur une machine partagée à 4 cœurs, 9 (de 96 210 à 203 756 lignes de Python) ont demandé de 61 s à 241 s pour `scan_repo` : avec le réglage par défaut, ils rendent une réponse partielle, marquée comme telle. Sur les 2 plus grands (244 992 et 341 620 lignes), le premier index a lui-même pris 71 s et 67 s, et un index arrêté à son budget n'est pas repris : l'appel suivant recommence et s'arrête au même endroit. Pour un dépôt de plus de 100 000 lignes environ, réglez le budget dans `.sci-gate.toml` à sa racine (600 s au plus) :

```toml
version = 1
index_timeout_ms = 600000
```

### Ce que l'index lit de chaque fonction

L'index classe une fonction d'après ses premiers jetons, sa vue de tête. Les vecteurs exacts que jugent les modèles ne sont calculés que pour les fonctions qu'un appel compare. Une vue de tête plus courte rend donc le premier index moins cher et laisse plus de calcul pour plus tard, pour les fonctions plus longues qu'elle : quand un appel en compare une, et quand un scan du dépôt entier note leurs paires. `SCI_HEAD_TOKENS` règle sa longueur : 128 par défaut, de 64 à 512. Trois longueurs ont été mesurées sur les mêmes brouillons et le même serveur partagé à 4 cœurs :

| Vue de tête | Premier index, pour 100 000 lignes | Helper dans les 10 premiers (premier) | Les fonctions proches nomment le helper | Réécriture à l'aveugle dans les 10 premiers (premier) |
|---|---|---|---|---|
| 128 jetons (défaut) | 8 min 44 s | 68 sur 68 (48 sur 68) | 32 sur 45 | 50 sur 50 (47 sur 50) |
| 160 jetons | 9 min 47 s | 67 sur 68 (54 sur 68) | 37 sur 45 | 48 sur 50 (44 sur 50) |
| 256 jetons | 13 min 27 s | 68 sur 68 (56 sur 68) | 37 sur 45 | 49 sur 50 (45 sur 50) |

Les temps sont ceux du passage le plus lent de chaque longueur ; la vitesse de ce serveur varie d'environ un dixième d'un passage à l'autre. Les trois longueurs retrouvent les mêmes helpers, au bruit près de ces petits ensembles. Une vue plus longue classe plus souvent le helper en premier à partir du brouillon d'un agent et le nomme plus souvent à côté d'une modification ; sur les réécritures à l'aveugle, c'est la vue la plus courte qui fait le mieux. 128 est le réglage par défaut parce qu'il garde le premier index sous dix minutes pour 100 000 lignes sur ce serveur, avec de la marge. Ce qu'il rend en échange : la phrase `recommendation` d'une vérification nomme moins souvent la fonction existante (20 sur 45 brouillons qui la réécrivent, contre 29 sur 45 avec 256 jetons ; la fonction reste dans la liste des fonctions les plus proches que porte la réponse), les modifications les plus lentes prennent plus de temps (1,62 s de plus qu'au niveau 0 neuf fois sur dix, contre 1,16 s avec 256 jetons), et un scan du dépôt entier note moins de paires par appel (1 824 sur sqlglot, contre 3 984). Sur une machine dont les cœurs lui appartiennent, la vue longue tient dans la limite : avec `SCI_HEAD_TOKENS=256`, les trois mêmes dépôts ont pris 7 min 26 s pour 100 000 lignes sur 4 cœurs dédiés et 3 min 54 s sur 8, encodage seul. Là, 256 est le meilleur réglage. Chaque longueur a ses propres enregistrements dans le cache : changer le réglage réencode les vues de tête.

## La mémoire

| | Niveau 0 | Niveau 1 | Niveau 2 |
|---|---|---|---|
| Serveur MCP pendant une session de modifications | 133 Mo | 169 Mo | 1,7 Go |
| `index_repository` sur 170 409 lignes | 711 Mo | 711 Mo | 2,2 Go |
| `find_duplicates` sur le même dépôt | 2,6 Go | 2,6 Go | 4,2 Go |

Les analyses du dépôt entier gardent des modules analysés en mémoire. `SCI_MODULE_CACHE_MB` (8 par défaut) borne ce cache : une valeur plus petite utilise moins de mémoire et couvre moins de paires par appel sur un grand dépôt. `SCI_ENCODER_THREADS` fixe le nombre de fils de l'encodeur.

## Jusqu'où croire une probabilité

- Sur le jeu d'audit, les modèles sont bien calibrés : précision stricte de 1,00 au niveau 1 et de 0,99 au niveau 2.
- Sur de vrais dépôts, la probabilité est trop optimiste. En relisant à la main un échantillon des premières paires listées dans le code de production, au niveau 1 : 4 sur 30 étaient de vrais doublons, 19 sur 30 étaient proches (même forme, à regarder) et 7 sur 30 étaient sans rapport. Au niveau 2 : 5 sur 30, 12 sur 30 et 13 sur 30.
- Lisez donc « doublon probable » comme « ouvrez ces deux fonctions », pas comme « supprimez-en une ». C'est aussi pourquoi aucun score appris ne peut faire échouer un contrôle.
- Les modèles ont été entraînés et mesurés sur Python. Les autres langages reçoivent le niveau 0, quel que soit le niveau demandé.

## La règle de décision, fixée avant de mesurer

Les niveaux 1 et 2 ont été gardés ou abandonnés selon une règle écrite avant les mesures finales :

- **On y va** : au moins 5 points gagnés sur une mesure clé, au plus 2 s de plus par fonction, au plus 10 minutes pour 100 000 lignes.
- **On abandonne** : moins de 2 points gagnés partout, ou plus de 30 s par fonction, ou un GPU obligatoire.
- **Sinon** : on garde le niveau pour le côté coût seulement. C'était le cas attendu : un gain pour désigner la ligne coûteuse, aucun sur les doublons.

### Niveau 1 : on y va

- **Gain.** +62 points sur les réécritures d'agents reconnues comme doublons (0 sur 45 sans modèle, 28 sur 45 au niveau 1), et +35 points de F1 strict sur le jeu d'audit. Rien sur la recherche (+0 points), comme attendu : il juge des paires, il ne les cherche pas.
- **Temps.** 129 ms de plus par fonction modifiée, 9 fois sur 10 sous 200 ms. L'index est le même qu'au niveau 0.
- **Matériel.** Pas de GPU, 3,4 Mo à télécharger.

### Niveau 2 : on y va

- **Gain.** +84 points pour retrouver la fonction existante à partir du brouillon d'un agent, +72 points sur les fonctions réécrites à l'aveugle, +61 points de F1 strict sur le jeu d'audit.
- **Temps par fonction.** 836 ms de plus qu'au niveau 0, 9 fois sur 10 sous 1,62 s : dans la limite de 2 s.
- **Premier index.** 8 min 07 s pour 100 000 lignes sur notre serveur partagé à 4 cœurs, la machine la plus lente sur laquelle nous mesurons, sans rien d'autre en cours : dans la limite de 10 minutes. Ce chiffre est celui des trois dépôts du banc pris ensemble, la mesure que le banc définissait avant tout résultat. Un par un : 6 min 20 s sur rich, 6 min 52 s sur sqlglot, 12 min 37 s sur peewee. Sur des cœurs dédiés : 2 min 52 s avec 8 et 5 min 28 s avec 4. Ce verdict n'était pas un feu vert au départ : les premières constructions lisaient 256 jetons de chaque fonction et prenaient 13 min 27 s pour 100 000 lignes sur le serveur partagé. En lire 128 retrouve les mêmes fonctions ([tableau](#ce-que-lindex-lit-de-chaque-fonction)) et c'est devenu le réglage par défaut. Le premier index se paie une fois et peut être interrompu puis repris.
- **Là où la limite reste dépassée.** Un code aussi dense que celui de peewee sur une machine aussi lente que ce serveur : 12 min 37 s pour 100 000 lignes. Le niveau 2 n'est jamais le réglage par défaut, et pour une telle paire la réponse est le niveau 1 ou une vue de tête plus courte.
- **Matériel.** Pas de GPU. 513 Mo à télécharger et 1,7 Go de mémoire pour le serveur.

### Ce qui ne compte pas comme un gain

Le modèle de coût appris passe la règle d'audit, et sur des modifications réelles il signale 0 sur 5 modifications coûteuses là où les bornes du cœur en signalent 3 sur 5. Il est livré comme un avis (classes de coût, ligne coûteuse d'une fonction) et n'est une raison d'aucun des deux verdicts.

Sur `compare_chunks`, le niveau 2 ne reconnaît pas plus de réécritures d'agents que le niveau 1 (25 sur 45 contre 28 sur 45) : son modèle s'abstient plus souvent. Pour 9 sur 45 de ces abstentions, le modèle du niveau 1 répond « doublon », et sci montre cette réponse à côté de l'abstention. Le gain du niveau 2 est dans la recherche et dans les fonctions existantes les plus proches d'un changement, pas dans cette réponse.
