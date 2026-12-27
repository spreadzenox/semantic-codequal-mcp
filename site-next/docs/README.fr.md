# sci — ce que votre projet contient déjà, pour l'agent qui écrit son code

[English](README.md) · [Résultats (en anglais)](docs/RESULTS.md) · [Ajouter un langage (en anglais)](docs/ADDING-A-LANGUAGE.md) · [Site](https://codequal.jpesquet.tech)

Un agent qui ne connaît pas votre dépôt réécrit ce qui s'y trouve. `sci` le lui dit avant qu'il n'écrive : *cette fonction existe, elle est ici, et cette librairie que vous utilisez déjà fait le reste*.

- **Un seul programme**, {n:size.binary}, rien d'autre à télécharger. Ni service, ni GPU, ni compte ; aucun code ne quitte la machine.
- **Dix langages, traités de la même façon** : Python, TypeScript, JavaScript, Go, Rust, C, C++, C#, Ruby, PHP.
- **L'agent n'a rien à retenir.** `sci init` branche Claude Code, Codex, Cursor, opencode ou Antigravity : les réponses arrivent à chaque demande et avant chaque écriture.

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
`decimal` in rich/filesize.py may serve: read it before writing.

 38 %  rich/filesize.py:52  decimal
       not interchangeable: with n=5, one returns "5.0 bytes" and the other returns "5 bytes"; 6 statements differ
```

Les deux n'ont aucune ligne en commun. sci a lu les noms, les appels et la forme de chacune, puis les a exécutées côte à côte pour dire où elles diffèrent. Quand le projet n'a rien, il répond `Nothing here surely does this job`, et nomme la plus proche.

## Commandes

| | |
|---|---|
| `sci init [claude\|codex\|cursor\|opencode\|antigravity]` | brancher les agents de ce projet ; `--dry-run` montre ce qui serait écrit |
| `sci find split a list into chunks` | les fonctions du projet, puis de ses librairies, qui font ce que disent ces mots (en anglais) |
| `sci find --code draft.ts --path src/new.ts` | la même chose, à partir d'un brouillon |
| `sci check [--base main]` | ce que vos changements répètent, avec la correction quand elle peut être écrite ; code de sortie 1 si quelque chose est trouvé |
| `sci duplicates [dossier]` | ce que le projet contient plusieurs fois, les réunions les plus sûres d'abord |
| `sci fix [dossier] [--apply]` | retirer des doublons : les différences, ou les fichiers modifiés ; avec `--check "<commande>"`, ce que vos tests ou votre compilateur refusent est repris |
| `sci callers Classe.methode` | qui l'appelle, en suivant types et imports |
| `sci slow [dossier]` | le travail qui grossit plus vite que les données |

`--json` donne du JSON partout. Par MCP (`sci mcp`), l'agent dispose de `find_existing_implementation`, `check_diff`, `find_duplicates` et `find_callers`, qui ne font que lire. Claude Code demande avant le premier usage de chacun : ajoutez `mcp__sci` aux outils autorisés pour l'éviter.

**Le réflexe** installé par `sci init` répond à trois moments :

1. à l'arrivée d'une demande : au plus six fonctions du projet qui peuvent en faire une partie, et au plus trois de ses librairies ;
2. avant une écriture qui répète une fonction existante : elle est refusée une fois, avec le code de cette fonction. La même écriture renvoyée passe ;
3. avant une écriture qu'une fonction existante raccourcirait : une note d'une à quatre lignes.

Il répond en {n:hook.time} environ, et ne retient jamais une écriture plus de 8 s, quoi qu'il arrive. Codex et l'application Antigravity n'utilisent ce qu'un projet apporte qu'une fois ce projet approuvé : ouvrez-le là-bas et acceptez.

**Dans la CI** :

```yaml
- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- uses: spreadzenox/semantic-codequal-mcp@v4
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

**Vitesse.** Sur quatre cœurs, 1 million de lignes est lu en 8 à 10 s la première fois, et 4 millions en 32 à 41 s. Une modification coûte ensuite 0,2 s, et une demande attend au plus 0,3 s sur 1 million de lignes, 0,9 s sur 4 millions, 95 fois sur 100.

**De vrais agents.** Avec cette version, Codex réutilise la fonction existante dans {n:live.sci} tâches difficiles, contre {n:live.none} sans sci : trop peu de tâches pour montrer une différence. Il met 7 s de plus par tâche et lit 24 % de tokens en plus. Trois autres modèles, sur une version d'avant la sortie : aucun effet prouvé non plus, et une phrase dans `AGENTS.md` a fait aussi bien avec le modèle essayé.

## Comment ça marche

```text
source ─▶ tree-sitter ─▶ un petit traducteur par langage ─▶ un seul arbre, un seul vocabulaire
                                                             │
      noms, types, cibles des appels · copies · recherche · chances · exécution · correction
                     (chacun écrit une seule fois, pour les dix langages)
```

- **La recherche** réunit les mots du code, ses appels et sa forme, et une table de sens de {n:meaning.size} apprise pour cela (aucun réseau à faire tourner : 0,1 s pour 100 000 lignes).
- **Les chances** viennent de petits arbres de décision, moins de 100 Ko chacun, les mêmes pour tous les langages : un langage jamais vu obtient presque la même justesse. Pour `find --code` et `check`, un réseau de 8,2 Mo lit ensuite les deux fonctions côte à côte, et on fait la moyenne des deux avis.
- **L'exécution** fait tourner les deux fonctions dans un interpréteur de notre arbre, à l'intérieur de sci : ni processus, ni fichier, ni réseau, aucun de vos programmes confié à la machine. Elle les compare dans des situations fabriquées, et montre la première où elles diffèrent.
- **Les librairies** : la librairie standard de chaque langage est incluse ; les paquets installés sont lus une fois par version, sur votre machine.

L'index vit dans `.git/sci-v4`. Effacez-le quand vous voulez.

## Limites

- **Une chance n'est pas une preuve.** « Mêmes résultats dans 120 situations générées » est un indice, pas un théorème.
- **Près de la moitié du rapport des doublons ne mérite pas d'être réunie** : sur 69 lues, 54 % sont utiles (39 à 68 %). Ce que sci trouve moins probable est compté à la fin, et montré par `--all`.
- **Librairies** : la bonne fonction est dans les cinq premières réponses {n:libs.top5} du temps. Celles des librairies standard sont les mieux trouvées ; celles des petits paquets sont rarement assez sûres pour être annoncées.
- **`sci slow` n'annonce rien de lui-même** : sur des projets jamais vus, un lecteur aurait agi sur une alerte {n:slow.useful}. C'est une piste pour qui la demande.
- **`sci fix`** propose peu de corrections, seulement les sûres ; lancez vos tests. Sur 30 dépôts que personne ici n'avait utilisés, {n:fix.passed} des {n:fix.covered} corrections couvertes par des tests les ont passés ({n:fix.pct}) ; neuf sur dix étaient dans du code de test. Le C++ était à 12 sur 21 et n'a pas pu être remesuré : là, `--apply` demande `--check`. Il refuse les fichiers dont les changements ne sont pas enregistrés dans git.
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
