# sci — votre agent écrit du code ; sci lui dit ce qui existe déjà et ce que ça va coûter

[English](README.md) · [Niveaux de profondeur](docs/DEPTH.fr.md) · [Résultats](docs/RESULTS.md) · [Démarrage MCP](docs/MCP-QUICKSTART.md)

`sci` est un moteur local de qualité de code pour les agents de programmation, servi par MCP et en ligne de commande.

- **Avant que l'agent écrive une fonction**, sci cherche celle que le dépôt possède déjà.
- **Après la modification**, sci contrôle le diff : logique dupliquée, boucles coûteuses, requêtes N+1. Il répond par un verdict, les éléments qui le justifient et les lignes à ouvrir.
- **Là où rien ne peut être prouvé**, de petits modèles appris ajoutent une probabilité calibrée au lieu de « indéterminé » : *ces deux fonctions sont probablement les mêmes, p = 0,99, ici et ici*. L'agent ouvre le code et décide.

Un seul exécutable Rust (50 Mo avec le moteur de modèles, 26 Mo sans). Aucun service, aucun GPU, aucun code ne quitte la machine. MIT ou Apache-2.0.

```text
agent ──MCP──▶ sci ──▶ cœur déterministe    analyse, alignement, preuves bornées, coûts exacts   → peut bloquer
                  └──▶ modèles appris       probabilité de doublon, ligne coûteuse d'une         → avis seulement
                       (optionnels, depth)  fonction, recherche par le sens
```

Un score appris ne fait jamais échouer un contrôle. Seul le cœur déterministe, sous la politique versionnée dans votre dépôt, peut répondre `FAIL`.

## Ce que l'agent lit

Un agent écrit dans [rich](https://github.com/Textualize/rich) une fonction qui existe déjà sous le nom `pick_bool`. `check_diff` au niveau 1 :

```json
{
  "tool": "check_diff",
  "verdict": "WARN",
  "recommendation": "Probable duplicate (learned, p = 1.00): `pick_bool` at rich/_pick.py:1 and `resolve_flag` at rich/flag_resolver.py:4. Open both: if they do the same job, keep one. Advisory, the verdict does not depend on it.",
  "data": {
    "ml": {
      "probable_duplicates": [
        {
          "names": ["pick_bool", "resolve_flag"],
          "left":  {"path": "rich/_pick.py", "start_line": 1, "end_line": 14},
          "right": {"path": "rich/flag_resolver.py", "start_line": 4, "end_line": 10},
          "p_duplicate": 1.0,
          "is_duplicate": true,
          "evidence": "ML_CALIBRATED",
          "proof_level": "P1_HEURISTIC"
        }
      ]
    }
  }
}
```

(Champs abrégés. La réponse complète contient aussi le rapport de contrôle, les identifiants des instantanés et une note de lecture.)

## Profondeur : combien de temps l'agent peut attendre

Un seul paramètre, `depth`, sur les huit outils d'analyse. Il fonctionne comme un budget de réflexion : l'appelant dit combien de temps il peut y passer.

| | Niveau 0 | Niveau 1 | Niveau 2 |
|---|---|---|---|
| Ce qui tourne | le cœur déterministe | + de petits réseaux qui lisent les mesures du cœur | + un encodeur de code sur votre processeur |
| À télécharger | rien | 3,4 Mo | 513 Mo |
| Après une modification (mise à jour, recherche, contrôle) | 473 ms | 609 ms | 1,44 s |
| Mémoire du serveur en session | 133 Mo | 169 Mo | 1,7 Go |
| Premier index, pour 100 000 lignes | 11,1 s | 11,1 s | 8 min 07 s sur un serveur partagé à 4 cœurs, 2 min 52 s sur 8 cœurs dédiés |
| Réécritures d'une fonction existante reconnues comme doublons | 0 sur 45 | 28 sur 45 | 25 sur 45 |
| Fonction réécrite à l'aveugle, retrouvée dans les 10 premières | 12 sur 50 | 12 sur 50 | 48 sur 50 |

Les temps sont des médianes, serveur MCP déjà lancé, sur une machine partagée à 4 cœurs. Par défaut : niveau 1 si les modèles sont installés, niveau 0 sinon. Le niveau se règle par appel (`"depth": 2`), par machine (`SCI_DEPTH`, ou `sci init --depth 2`), et se plafonne par dépôt (`max_depth` dans `.sci-gate.toml`). Si un niveau n'est pas disponible, sci répond au niveau inférieur et le dit dans `data.ml.depth.note`.

Détail, mesures et comment choisir : [docs/DEPTH.fr.md](docs/DEPTH.fr.md).

## Mesuré

La règle pour livrer un niveau : sur un jeu d'audit tenu à l'écart de l'entraînement, le cœur avec modèles doit battre le cœur seul sur chaque mesure.

| Jeu d'audit (2 532 paires, 1 829 fonctions) | Sans modèle | Niveau 1 | Niveau 2 |
|---|---|---|---|
| Doublons, F1 strict | 0,29 | 0,64 | 0,90 |
| Doublons réécrits (types 3 et 4), F1 | 0,20 | 0,29 | 0,85 |
| Lignes en double dans une fonction, F1 | 0,57 | 0,96 | 0,97 |
| Fonction existante retrouvée dans les 10 premières | 0,60 | 1,00 | 1,00 |
| Fonctions coûteuses signalées, F1 | 0,00 | 0,74 | 0,72 |
| Ligne coûteuse désignée en premier | 0,05 | 0,96 | 0,96 |

Fausses alertes de coût sur des fonctions déjà optimales : 0 sur 1 120.

Ce jeu est fait de clones de benchmark et de motifs de coût construits. Sur trois dépôts réels (sqlglot, rich, peewee, 290 253 lignes de Python), avec des modifications écrites par des agents :

- **Réécritures d'une fonction existante** (45 modifications) : `compare_chunks` répond « doublon » pour 0 sur 45 au niveau 0, 28 sur 45 au niveau 1 et 25 sur 45 au niveau 2. Sur 23 modifications correctes, il répond « doublon » à tort pour 4 sur 23 au niveau 1 et 3 sur 23 au niveau 2.
- **Retrouver la fonction à partir d'un brouillon** : dans les 10 premiers résultats pour 11 sur 68 brouillons au niveau 0 et 68 sur 68 au niveau 2. Pour 50 fonctions réécrites par un modèle qui ne les a jamais vues : 12 sur 50 puis 48 sur 50.
- **Doublons probables relus à la main** (échantillon des 100 premières listées par dépôt, code de production) : au niveau 1, 4 sur 30 vrais doublons, 19 sur 30 proches et 7 sur 30 sans rapport ; 77 % méritent d'être ouverts.
- **Coût** : sur des modifications réelles, le modèle de coût appris n'ajoute presque rien au cœur (0 sur 5 modifications coûteuses signalées par le modèle, 3 sur 5 par le cœur).
- **Un vrai agent** (144 essais, douze tâches, deux passages) : quand le dépôt contient déjà la fonction, l'agent la réutilise 13 sur 20 fois avec la version déterministe précédente, 11 sur 20 au niveau 1 et 19 sur 20 au niveau 2, et laisse 7, 9 et 1 doublons. C'est le niveau 2 qui change ce que fait un agent réel ; le niveau 1 n'a pas montré d'effet propre dans ces essais.

Tout cela, avec le protocole, les rapports bruts et ce qui a raté en chemin : [docs/RESULTS.md](docs/RESULTS.md) (en anglais).

## Installation

```sh
curl -fsSL https://codequal.jpesquet.tech/install.sh | sh              # exécutable + modèles du niveau 1 (3,4 Mo)
curl -fsSL https://codequal.jpesquet.tech/install.sh | sh -s -- --depth 2   # + l'encodeur de code (513 Mo)
```

Le script télécharge l'exécutable pour votre machine (Linux et macOS, x86-64 et arm64), le vérifie contre le fichier `SHA256SUMS` de la version, le place dans `~/.local/bin` et lance `sci models install`. Il ne modifie aucun profil de shell.

Puis, dans votre dépôt :

```sh
sci init --client claude        # ou codex, cursor, opencode ; ajoutez --depth 2 pour en faire le défaut
sci models status               # quels niveaux sont disponibles
sci doctor --json               # vérifie l'installation, la politique et un aller-retour
```

`sci init` écrit la configuration MCP du client (`.mcp.json`, `.cursor/mcp.json`, `.codex/config.toml` ou `opencode.json`) et un `.sci-gate.toml` de départ, puis construit l'index : 15,5 s pour les 170 409 lignes de sqlglot sur notre serveur. `--dry-run` montre ce qui serait écrit. `--hook` ajoute un contrôle des fichiers indexés avant chaque commit. Commitez `.sci-gate.toml` : tant qu'il ne l'est pas, chaque vérification signale que le fichier de règles a changé.

L'index continue ensuite de servir au fil des modifications et des commits : un appel dont l'état exact n'est pas indexé part du dernier index et ne relit que les fichiers qui ont changé. `sci index` le remet à jour après un gros changement (0,7 s sur sqlglot), et `sci index --depth 2` encode chaque fonction une fois pour le niveau 2, en affichant sa progression et en reprenant où il s'est arrêté.

À la connexion, le serveur dit à l'agent quand appeler quel outil. Si votre client ne transmet pas les instructions du serveur au modèle, mettez les deux règles dans son fichier d'instructions (`CLAUDE.md`, `AGENTS.md`, …) :

```text
Before writing a new function, call sci's find_existing_implementation with your draft.
Before finishing, call sci's check_diff with base HEAD and head WORKTREE, and read its recommendation.
```

Suivi pour de vrai sur notre serveur, téléchargements compris, du lancement de la commande d'installation à la première réponse reçue par l'agent : 4,9 s sur rich, 10,9 s sur peewee, 20,1 s sur sqlglot. Le serveur télécharge à la vitesse d'un centre de données ; ailleurs, comptez en plus le temps de recevoir 22 Mo. Détails dans [docs/RESULTS.md](docs/RESULTS.md) (en anglais).

Depuis les sources :

```sh
cargo build --locked --release -p sci-cli --features ml    # sans --features ml : exécutable déterministe seul
./target/release/sci models install --depth 2
```

En intégration continue, l'action GitHub contrôle chaque pull request et écrit un résumé :

```yaml
- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- uses: spreadzenox/semantic-codequal-mcp@v3
  with: { depth: 1 }
```

`v3` est une étiquette mobile : la dernière version 3.x de l'action, qui installe sci 3.2.0. Quand le dépôt contient un fichier que sci ne sait pas lire, le contrôle répond `UNKNOWN` ; le résumé nomme ces fichiers et ce qui a été trouvé malgré tout, et le verdict revient une fois ces fichiers listés sous `exclude` dans `.sci-gate.toml` sur la branche de base.

## Outils

Les seize mêmes outils par MCP (`snake_case`) et en ligne de commande (`sci <outil-en-kebab-case> --input <fichier|-> --json`), avec le même schéma d'entrée et la même enveloppe de réponse.

| Outil | Ce qu'il répond | `depth` |
|---|---|---|
| `index_repository` | Indexe un commit. Au niveau 2, encode aussi chaque fonction (en cache, incrémental ensuite). | oui |
| `update_index` | Met l'index à jour du commit vers le répertoire de travail après une modification. | oui |
| `find_existing_implementation` | « Ce brouillon existe-t-il déjà ici ? » Prend du texte source ; rien n'est écrit sur disque. | oui |
| `check_diff` | Le contrôle : applique la politique versionnée à un changement, liste ce qu'il faut relire. | oui |
| `compare_chunks` | Ces deux plages sont-elles des doublons ? Alignement, preuve s'il en existe une, probabilité sinon. | oui |
| `find_duplicates` | Plages dupliquées dans tout le dépôt, puis doublons probables. | oui |
| `scan_repo` | Points chauds de refactorisation et de coût du dépôt. | oui |
| `estimate_resource_cost` | Bornes CPU et mémoire d'une fonction ; ligne coûteuse quand la borne est opaque. | oui |
| `compare_resource_cost` | Coût d'une fonction avant et après un changement. | |
| `find_factorizable_duplicates` | Paires avec une fonction commune synthétisée, rejouée et vérifiée. | |
| `compare_functions` | Signatures, effets et flot de contrôle de deux fonctions. | |
| `prove_equivalence` | Preuve bornée que deux fonctions sont équivalentes, ou contre-exemple. | |
| `inspect_semantic_ir` | La représentation intermédiaire sur laquelle sci raisonne. | |
| `get_duplication_metrics` | Jetons dupliqués, au total ou pour un changement. | |
| `get_gate_report` | Un ancien rapport de `check_diff`, par son identifiant. | |
| `get_analysis_coverage` | Ce qui a été analysé, ce qui a été écarté et pourquoi. | |

Langages : Python, TypeScript, JavaScript, Go et Rust pour le cœur déterministe. Les modèles appris ont été entraînés et mesurés sur Python.

## Comment il décide

- **Cœur déterministe.** Frontaux Tree-sitter, représentation intermédiaire SSA, alignement local de suites d'instructions, normalisation et e-graph pour des preuves d'équivalence bornées (Z3 optionnel), bornes de coût rationnelles exactes sur six unités (opérations CPU, mémoire maximale, allocations, allers-retours base de données et HTTP, lignes parcourues), analyse SQL et ORM pour les requêtes N+1.
- **Niveaux de preuve.** Chaque constat en porte un, de `P1_HEURISTIC` à `P4_DEMONSTRATED`. La politique de `.sci-gate.toml` dit quel niveau peut bloquer. Elle est lue dans le commit de base : un changement ne peut pas affaiblir son propre contrôle.
- **Modèles appris.** Niveau 1 : deux petits réseaux sur des mesures que le cœur calcule déjà, et un réseau de graphe sur les instructions d'une fonction, qui désigne sa ligne coûteuse. Niveau 2 : les mêmes têtes sur les vecteurs d'un encodeur de code qui tourne sur votre processeur. Chaque lot de modèles est vérifié au chargement (empreintes, liste d'opérateurs autorisés, drapeau d'audit) ; un lot qui n'a pas passé son audit est refusé et la réponse déterministe est renvoyée telle quelle.
- **Abstention.** Quand un modèle n'est pas sûr, il le dit, avec la raison, au lieu de deviner.

## Limites

- **La probabilité est optimiste sur du code réel.** Elle a été calibrée sur des clones de benchmark. Dans un vrai dépôt, une paire annoncée à p = 0,99 est le plus souvent « proche », pas « identique » : lisez-la comme « à ouvrir ». Elle ne change jamais un verdict.
- **Des copies, pas des intentions.** Le modèle de paires reconnaît une fonction recopiée puis modifiée. Deux écritures indépendantes du même besoin lui échappent souvent ; c'est la recherche par le sens du niveau 2 qui les rapproche.
- **Python seulement pour les modèles appris.** Les autres langages ont le cœur déterministe.
- **Le niveau 2 se paie une fois.** Le premier index encode les 128 premiers jetons de chaque fonction : 8 min 07 s pour 100 000 lignes sur un serveur partagé à 4 cœurs, 2 min 52 s sur 8 cœurs dédiés. Un code dense prend plus longtemps : 12 min 37 s pour 100 000 lignes pour peewee sur ce serveur partagé. Ensuite seul ce qui change est réencodé. Un appel en ligne de commande au niveau 2 qui a du code nouveau à encoder charge d'abord l'encodeur (4,74 s pour un `update-index`) ; le serveur MCP le charge une seule fois, en arrière-plan, à son démarrage.
- **Les analyses de dépôt entier consomment de la mémoire** : jusqu'à 2,6 Go au niveau 0 et 4,2 Go au niveau 2 sur 170 409 lignes. `SCI_MODULE_CACHE_MB` échange de la mémoire contre de la couverture.
- **Les grands dépôts demandent un budget plus large.** Sous le niveau 2, un appel sur le dépôt entier a 60 s. Au-delà de 100 000 lignes de Python environ, une analyse du dépôt entier demande plus (de 61 s à 241 s sur 9 dépôts de 96 210 à 203 756 lignes) et répond partiellement tant que `index_timeout_ms` n'est pas relevé dans `.sci-gate.toml`. Un index arrêté à son budget n'est pas repris. Voir [les niveaux](docs/DEPTH.fr.md).
- **Les alertes de coût sont le côté faible sur du code réel.** Le modèle de coût appris est fort sur le jeu d'audit et ajoute peu sur des modifications réelles. Les règles du cœur reconnaissent une forme sans connaître la taille des données : sur 102 alertes lues dans 50 petits dépôts, aucune ne méritait d'être signalée à un mainteneur, contre 38 sur 96 pour le code dupliqué. Un agent qui modifie la fonction peut juger une alerte ; dans un rapport de dépôt entier, prenez une alerte de coût comme une piste.
- **Petits échantillons.** Trois dépôts, quelques dizaines de modifications, étiquettes posées du côté de l'auteur avec un assistant IA, pas par un tiers. Le jeu d'audit a été ouvert trois fois pendant la mise au point ; le jeu de test n'a jamais été ouvert.

## Documentation

- [docs/DEPTH.fr.md](docs/DEPTH.fr.md) : les trois niveaux de profondeur, ce que chacun coûte et rapporte.
- [docs/RESULTS.md](docs/RESULTS.md) : audits, mesures sur dépôts réels, relecture à la main, essais avec agents (en anglais).
- [docs/MCP-QUICKSTART.md](docs/MCP-QUICKSTART.md) : charges utiles exactes de chaque outil, fichier de politique, budgets de temps.
- [docs/VALIDATION-REPORT-V3.md](docs/VALIDATION-REPORT-V3.md), [docs/AGENT-AB-OSS-BENCHMARK-V3.1.md](docs/AGENT-AB-OSS-BENCHMARK-V3.1.md) : validation antérieure du cœur déterministe.
- [docs/ADDING-A-LANGUAGE.md](docs/ADDING-A-LANGUAGE.md).

## Licence

MIT ou Apache-2.0, à votre choix. Les modèles appris sont distribués sous les mêmes termes ; l'encodeur de code est [CodeRankEmbed](https://huggingface.co/nomic-ai/CodeRankEmbed) (MIT), redistribué avec sa notice.
