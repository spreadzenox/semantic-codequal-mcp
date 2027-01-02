# sci — ce que votre projet contient déjà, pour l'agent qui écrit son code

[English](README.md) · [Commandes (en anglais)](docs/COMMANDS.md) · [Résultats (en anglais)](docs/RESULTS.md) · [Ajouter un langage (en anglais)](docs/ADDING-A-LANGUAGE.md) · [Site](https://codequal.jpesquet.tech)

Un agent qui ne connaît pas votre dépôt réécrit ce qui s'y trouve. `sci` le lui dit avant qu'il n'écrive : *cette fonction existe, elle est ici, et cette librairie que vous utilisez déjà fait le reste*.

- **Un seul programme**, {n:size.binary}, rien d'autre à télécharger. Ni service, ni GPU, ni compte ; aucun code ne quitte la machine.
- **Treize langages, un seul moteur** : Python, TypeScript, JavaScript, Go, Rust, C, C++, C#, Java, Kotlin, Swift, Ruby, PHP. Java, Kotlin et Swift sont les derniers venus : les chiffres ci-dessous portent sur les dix autres.
- **L'agent n'a rien à retenir.** `sci init` branche Claude Code, Codex, Cursor, opencode, Antigravity ou Muse Code : les réponses arrivent à chaque demande et avant chaque écriture.

```sh
curl -fsSL https://codequal.jpesquet.tech/install.sh | sh
cd votre-projet && sci init
```

MIT ou Apache-2.0.

## Ce que l'agent voit

Vous demandez une fonction qui affiche une taille de fichier. L'agent en écrit une pour [rich](https://github.com/Textualize/rich) :

```python
def human_size(n):
    """Size in bytes as text for people, 1 kB is 1000 bytes."""
    units = ["bytes", "kB", "MB", "GB", "TB", "PB"]
    i = 0
    while n >= 1000 and i < len(units) - 1:
        n /= 1000
        i += 1
    return f"{n:.1f} {units[i]}"
```

```text
$ sci find --code draft.py --path rich/show.py
Read decimal in rich/filesize.py: written otherwise, it may do this job, but not every result is the same. Extend it, or call it if that difference does not matter.

 58 %  rich/filesize.py:52  decimal
       not interchangeable: with n=5, one returns "5.0 bytes" and the other returns "5 bytes"; they differ by f"{:.1f} {}" / nothing, i / "kB", n / _to_str and 12 more in these statements; 4 statements differ
```

Les deux n'ont aucune ligne en commun. sci a lu les noms, les appels et la forme de chacune, puis les a exécutées côte à côte pour dire où elles diffèrent. Quand le projet n'a rien, il répond `sci is not sure of any of these`, et nomme les plus proches, trois au plus, à ouvrir avant de la réécrire.

## Commandes

| | | jusqu'où s'y fier |
|---|---|---|
| `sci init` | branche les agents de ce projet ; `--dry-run` montre ce qui serait écrit | |
| `sci find split a list into chunks` | les fonctions du projet, puis de ses librairies, qui font ce que disent ces mots ; `--code brouillon.ts --path src/new.ts` à partir d'un brouillon | la bonne dans les cinq premières : voir [Mesuré](#mesuré) |
| `sci check [--base main]` | ce que vos changements répètent, avec la correction quand elle peut s'écrire ; `--list` donne à un agent tout ce qu'il y a à comparer | le peu qu'il dit est le plus sûr ; `--list` est à ouvrir et à trier |
| `sci guard` | la même chose avant un commit, trois au plus | parle à un commit sur dix ; la moitié de ses avertissements valent l'arrêt |
| `sci audit [dossier]` | ce qui est répété ou inutile et vaut un nettoyage, dix choses au plus | sept sur dix valent la peine ; neuf sur dix une fois que l'agent a ouvert chaque endroit |
| `sci duplicates [dossier]` | tout ce que le projet contient plusieurs fois, le plus sûr d'abord ; `--all` ajoute constantes, réglages, requêtes et règles | presque tout est vrai ; la moitié aux deux tiers valent une fusion |
| `sci clean [dossier]` | le travail d'un agent qui écrit une fois ce qui l'est plusieurs fois. Dites au vôtre : *lance `sci clean` et suis-le* | 200 corrections justes sur 202, 193 seraient fusionnées telles quelles |
| `sci fix [dossier] [--apply]` | les corrections que sci sait écrire seul ; `--check "<vos tests>"` reprend ce qu'ils refusent | peu, et sûres |
| `sci unused [dossier]` | le code que rien ne nomme ; `--patch` donne le diff, `--apply` retire ce qui est sûr | neuf sur dix doivent partir |
| `sci callers Classe.methode` | qui l'appelle, types et imports suivis | des cibles qu'il connaît, 99 sur 100 sont justes |
| `sci slow --run "<vos tests>"` | les lance, puis encore avec dix fois plus de lignes en base : les requêtes envoyées pour chaque ligne, les index absents. Python avec SQLite | les comptes sont exacts ; c'est à vous de dire s'ils importent |
| `sci slow --list [dossier]` | pour un agent : chaque fonction qui peut être lente, à ouvrir et à trier | une liste à trier, pas une réponse |

Code de sortie 1 quand `check` ou `guard` a quelque chose à dire, celui de votre commande après `slow --run`, `--json` partout. Votre code n'est changé que par `--apply` ; `sci init` écrit sa configuration. `sci --help` donne toutes les options. **Comment chacune a été mesurée, quels seuils ont été manqués, et comment lire chaque réponse : [docs/COMMANDS.md](docs/COMMANDS.md)** (en anglais).

**Par MCP** (`sci mcp`), l'agent dispose de `find_existing_implementation`, `check_diff`, `find_duplicates`, `find_callers`, `audit` et `find_slow_code`, qui ne font que lire.

**Le réflexe** installé par `sci init` répond à quatre moments : quand une demande arrive, avec les fonctions qui peuvent en faire une partie ; avant une écriture qui répète une fonction existante, refusée une fois, avec le nom et le code de cette fonction ; avant une écriture qui casse un fichier, en une ligne ; et quand l'agent va s'arrêter, pour chaque fonction qu'il laisse en double. Il répond en {n:hook.time} environ et ne retient jamais une écriture plus de 8 s. [Ce qu'il dit, et à quel agent](docs/COMMANDS.md#over-mcp-and-with-an-agent) (en anglais).

**Dans la CI** :

```yaml
- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- uses: spreadzenox/semantic-codequal-mcp@v5
```

Elle écrit dans le résumé de la tâche ce que la pull request répète. Deux modèles qui votent jugent la moitié de ces alertes utiles, un lecteur plus sévère une sur six : la tâche n'échoue donc que si vous le demandez, avec `fail: true`.

## Mesuré

Tout est mesuré sur des dépôts publics figés à un commit : [`corpus.json`](bench/v4/corpus.json) et [`unseen.json`](bench/v4/rivals/unseen.json). La méthode, les échecs et les tableaux complets : [docs/RESULTS.md](docs/RESULTS.md).

**Retrouver une fonction réécrite.** Un modèle a réécrit des fonctions d'après leur description, sans voir leur code, dans 11 dépôts en dix langages que personne n'avait regardés. Rien dans sci n'a été réglé dessus. Où l'outil place-t-il l'originale ?

| {n:near.n} réécritures | en premier | dans les cinq premiers |
|---|---|---|
| **sci** | **{n:near.first.sci}** | **{n:near.five.sci}** |
| jscpd 5.4.4, réglé au plus large | {n:near.first.jscpd} | {n:near.five.jscpd} |
| semble 0.9.2 | {n:near.first.semble} | {n:near.five.semble} |
| codebase-memory | {n:near.first.cbm} | {n:near.five.cbm} |

**Quelques lignes qu'une petite fonction fait déjà.** Qui raccourcit du code laisse une trace : un commit où quelques lignes deviennent l'appel d'une fonction déjà présente. Dans 2 715 commits de ce genre, de 654 dépôts publics que sci n'avait jamais lus, il a reçu la fonction telle qu'elle était avant. Celle que l'auteur a appelée était parmi ses trois premières pour 58,7 % des commits, contre 43,9 % pour une simple recherche de mots ; le C (47 %) et le C++ (43 %) restent sous la moitié. Quand sci s'en tient aux 15 % de cas dont il est le plus sûr, un modèle lecteur a jugé que 66 réponses sur 100 étaient un appel à faire tel quel, sous les 80 demandés. sci ne le dit donc jamais de lui-même : `sci find --code`, `find_existing_implementation` et `sci check --list` écrivent « may do these lines » (« fait peut-être ces lignes »), et c'est à vous de juger.

**Les doublons d'un dépôt.** Les mêmes et 8 autres, 19 dépôts, lecture à l'aveugle : faut-il réunir ces copies ?

| | signalements | utiles | utiles en tout, estimation |
|---|---|---|---|
| **sci** | {n:dup.told.sci} | **{n:dup.sci}** | **{n:dup.found.sci}** |
| codebase-memory | {n:dup.told.cbm} | {n:dup.cbm} | {n:dup.found.cbm} |
| PMD CPD | {n:dup.told.pmd} | {n:dup.pmd} | {n:dup.found.pmd} |
| jscpd, réglé pour tout trouver | {n:dup.told.jscpd} | {n:dup.jscpd} | {n:dup.found.jscpd} |

**Savoir où va un appel.** Part de tous les appels, librairies standard et installées comprises, dont la cible exacte est connue :

| C | PHP | Go | Rust | C# | C++ | TypeScript | Python | Ruby | JavaScript |
|---|---|---|---|---|---|---|---|---|---|
| {n:calls.c} | {n:calls.php} | {n:calls.go} | {n:calls.rust} | {n:calls.csharp} | {n:calls.cpp} | {n:calls.typescript} | {n:calls.python} | {n:calls.ruby} | {n:calls.javascript} |

Comparées aux compilateurs et à des programmes suivis pendant leur exécution, 99 à 100 % de ces cibles sont justes.

**Vitesse.** Sur quatre cœurs qui ne font rien d'autre, 1 million de lignes, dix langages à parts égales, est lu en 8 à 10 s la première fois, et 4 millions en 32 à 41 s. Un seul gros projet peut demander plus : 32 s pour 406 000 lignes de C# sur une machine chargée, à quatre cœurs partagés, où le rapport complet des doublons a pris 69 s. Une modification coûte ensuite 0,2 s, et une demande attend au plus 0,3 s sur 1 million de lignes, 0,9 s sur 4 millions, 95 fois sur 100.

**De vrais agents.** Sur des demandes tirées de l'histoire de vrais dépôts, choisies parce qu'un agent y avait réécrit une fonction déjà présente, les agents réutilisent bien plus souvent l'existant avec la version 5 :

| | tâches, essais | sans sci | avec sci | tokens lus | durée |
|---|---|---|---|---|---|
| Claude Sonnet 5.6 | 33, deux fois | 9 sur 66 | **43 sur 66** | +1 % | +36 s |
| Codex | 12, une fois | 5 sur 12 | **9 sur 12** | −5 % | −27 s |
| Gemini Helium | 21, une fois | 1 sur 21 | **11 sur 21** | +15 % | +20 s |
| Muse Ember 1.1 | 21, deux fois | 2 sur 42 | **20 sur 42** | +16 % | +43 s |

Ce sont des cas difficiles, pas le travail de tous les jours : sur d'autres tâches, où les agents trouvent déjà la fonction neuf fois sur dix, la version 4 n'avait rien changé qu'on puisse prouver. Sur cinquante demandes à la suite dans six projets, il reste 51 à 63 % de fonctions écrites deux fois en moins, et autant de lenteurs. [Le détail, et ce qui a été manqué](docs/RESULTS.md#8-real-agents).

**Des dépôts scellés jusqu'à la fin.** Trente et un dépôts dans treize langages, ouverts une seule fois par le programme terminé, face à des seuils écrits avant. Code inutilisé dit sûr à enlever : 91 % juste, tenu. Tous les autres sont manqués : doublons annoncés par défaut, 49 % valent une fusion pour 80 visés ; premières lignes de `sci audit`, 70 % utiles pour 90 ; doublons trouvés, 58 % de ce qu'un lecteur a vu pour 85 ; lenteurs, 2 % : sans lancer votre code, sci ne sait pas ce qui est lent. [Le tableau](docs/RESULTS.md#11-repositories-kept-sealed-until-the-end).

## Comment ça marche

```text
source ─▶ tree-sitter ─▶ un petit traducteur par langage ─▶ un seul arbre, un seul vocabulaire
                                                             │
      noms, types, cibles des appels · copies · recherche · chances · exécution · correction
                     (chacun écrit une seule fois, pour tous les langages)
```

- **La recherche** réunit les mots du code, ses appels et sa forme, et une table de sens de {n:meaning.size} apprise pour cela (aucun réseau à faire tourner : 0,1 s pour 100 000 lignes).
- **Les chances** viennent de petits arbres de décision, moins de 100 Ko chacun, les mêmes pour tous les langages : un langage jamais vu obtient presque la même justesse. Pour `find --code` et `check`, un réseau de 8,2 Mo lit ensuite les deux fonctions côte à côte, et on fait la moyenne des deux avis.
- **L'exécution** fait tourner les deux fonctions dans un interpréteur de notre arbre, à l'intérieur de sci : ni processus, ni fichier, ni réseau, aucun de vos programmes confié à la machine. Elle les compare dans des situations fabriquées, et montre la première où elles diffèrent.
- **L'avis du langage** : avant de dire qu'un fichier Python, JavaScript, Ruby ou PHP ne se lit plus en entier, dans le hook, `sci check` ou `sci guard`, `sci` demande à `python3`, `node`, `ruby` ou `php`, s'il le trouve dans votre `PATH`, de lire le texte sans l'exécuter (`ast.parse`, `--check`, `-c`, `-l`). Cela se passe dans un dossier privé et vide, sans vos variables d'environnement sauf `HOME` et un `PATH` dont les dossiers du projet sont retirés. Si le langage lit le fichier, ou ne répond pas à temps (une seconde avant une écriture, cinq pour `check` et `guard`), rien n'est dit. Aucun autre fichier n'est vérifié ainsi, et aucun réglage ne permet de le désactiver.
- **Les librairies** : la librairie standard de chaque langage est incluse ; les paquets installés sont lus une fois par version, sur votre machine. Pour Java et Kotlin, `sci` lit les déclarations dans les jars compilés que gardent Maven et Gradle, sans rien lancer ni télécharger.

L'index vit dans `.git/sci-v4`. Effacez-le quand vous voulez.

## Limites

- **Une chance n'est pas une preuve.** « Mêmes résultats dans 120 situations générées » est un indice, pas un théorème.
- **Ce qui est vrai ne mérite pas toujours d'être changé** : sci donne donc deux chiffres. Une copie annoncée en est presque toujours une (99 fois sur 100). Savoir si elle mérite d'être écrite une seule fois est une autre question : 64 à 71 sur 100 pour les longues (huit instructions ou plus), 49 à 52 pour les autres, moins dans un projet qui a peu de copies. Ce sont des parts trouvées par genre de réponse sur quatre tirages de dépôts, par des modèles lecteurs, pas par des mainteneurs, et non une chance propre à chaque réponse. Les quatre tirages ne s'accordent pas de près. Longues copies, dans les projets qui en ont 15 ou plus : 71, 66, 75, puis 67 sur 100. Courtes, dans les projets qui en ont 50 ou plus : 64, 46, 48, puis 45. Chaque tirage vérifiait aussi les chiffres annoncés avant lui, et aucun des quatre ne les a tous trouvés justes. Les chiffres annoncés aujourd'hui sont les quatre tirages réunis. Ce que sci trouve moins probable est compté à la fin, et montré par `--all`.
- **Librairies** : la bonne fonction est dans les cinq premières réponses {n:libs.top5} du temps. Celles des librairies standard sont les mieux trouvées ; celles des petits paquets sont rarement assez sûres pour être annoncées.
- **`sci slow` sans `--run` ne sait pas ce qui est lent** : il lit le code et montre où un travail se répète. Avec `--run`, il ne voit que ce que vos tests exécutent. [Combien de fois chacun avait raison](docs/COMMANDS.md#limits-of-sci-slow-and-sci-fix) (en anglais).
- **`sci fix`** écrit peu de corrections ; lancez vos tests. En C++, C#, Go, Rust, Kotlin et Swift, `--apply` n'écrit qu'avec eux, `--check "<vos tests>"` : trop de corrections compilaient et étaient fausses. Il refuse les fichiers dont des changements ne sont pas enregistrés.
- **JavaScript et TypeScript sans types** concentrent la plupart des appels inconnus.
- Jugé du côté de l'auteur : les lecteurs étaient des modèles d'IA qui ignoraient l'outil jugé, pas des personnes.
- Linux et macOS, x86-64 et arm64. Pas de version Windows.

## Depuis la version 3

Un seul programme remplace le binaire, les modèles à télécharger et les niveaux de profondeur. Disparus : `depth`, `.sci-gate.toml`, le transport HTTP, les preuves d'équivalence bornées, et les douze outils en plus des quatre ci-dessus. `sci init` écrit la nouvelle configuration. La version 3.2 reste disponible sous son étiquette.

## Compiler

```sh
cargo build --locked --release -p sci-app     # target/release/sci
```

## Licence

MIT ou Apache-2.0, au choix. Déclarations des librairies standard et des paquets, et ce qui a servi à entraîner les modèles : [THIRD-PARTY.md](THIRD-PARTY.md).
