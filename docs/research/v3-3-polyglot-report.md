# V3-3 · Mesures polyglottes v3.1

**Les trois seuils sont atteints.** La recherche retrouve 916 cibles sur 1000 avec un p95 de 48.234453 ms. L’équivalence prouve les 2 400 cas positifs sans fausse preuve sur 200 000 paires négatives. Le contrôle bloque 113 des 120 injections avec une précision de 100%, zéro faux blocage sur 1 000 et un p95 de 276.681501 ms. Aucun dépassement de délai sur les dix dépôts.

Base Git `3e0241c34fb62eaaa413fb99991d8d70175ce76f` avec modifications locales non commitées. Le rapport JSON donne les empreintes des fichiers Rust, les révisions amont et le détail des mesures.

La v3.0 réduisait les brouillons à huit gabarits et l’ancienne mesure donnait 78/1 000. La v3.1 traduit les structures et masque les noms et les chaînes. Le banc annonce une médiane de 1,0 pour la concordance des branches et des boucles, 992 formes normalisées, zéro échec de masquage et 1 000 sources syntaxiquement valides. Une traduction peut perdre des instructions, en particulier dans les appels imbriqués. Le correctif de positive_div_floor fait retourner 0 aux deux variantes pour x < 0 dans les cinq langages. La vérification représentative fournie avec la tâche porte sur 560 appels dont 240 à x négatif, sans divergence. Cette campagne ne réexécute pas ces appels et ne lance pas Docker.

## Environnement et protocole

Linux 6.12.113+deb13-amd64 x86_64 GNU/Linux, AMD EPYC 7543P (4 vCPU), MemTotal:       16383268 kB. rustc 1.100.1 (20ddd0171 2026-11-25), cargo 1.100.1 (3acc79c0c 2026-11-05), Python 3.13.5. Compilation release avec deux tâches.

- retr — `10:52:44 up 62 days, 20:09,  5 users,  load average: 2.52, 4.84, 6.21`
- diff — `10:58:24 up 62 days, 20:14,  5 users,  load average: 4.71, 4.30, 5.49`
- cross — `10:35:00 up 62 days, 19:51, 5 users, load average: 11.66, 6.64, 5.30`

Les clones jetables utilisent chacun la révision verrouillée avec un unique fichier de politique ajouté par plomberie Git. Les exclusions de repos.lock s’appliquent en amont. L’index froid démarre sans cache SCI, sans purger les caches du système. La mesure à chaud utilise update_index sur la même révision et vérifie que zéro fonction est réindexée. Les deux séries utilisent 24 échauffements par dépôt puis un mélange déterministe par dépôt. La recherche interroge un instantané sans y ajouter le brouillon. Pour le contrôle, git apply et la restauration sont hors chronomètre. Le temps couvre Engine.execute, capture comprise. Les p95 utilisent le rang supérieur.

## Index et latences par dépôt

Indexation de la série de recherche, en ms. Les exclusions de politique sont comptées sur les chemins des onze extensions prises en charge dans chaque arbre Git verrouillé. La colonne suivante compte les exclusions supplémentaires du frontal. Les dix index sont complets pour les deux séries. Le JSON donne aussi les mesures d’indexation du contrôle des diffs.

| Dépôt | Fichiers | Fonctions | Exclus par politique | Exclus par frontal | Ignorés | Froid | À chaud | Recherche p95 | Diff p95 | Délais dépassés |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| chi | 91 | 1140 | 0 | 0 | 0 | 590.01 | 94.93 | 20.67 | 87.67 | 0 |
| clap | 267 | 4145 | 71 | 0 | 0 | 1565.95 | 166.03 | 25.98 | 145.58 | 0 |
| click | 77 | 1848 | 14 | 0 | 0 | 2133.29 | 83.60 | 22.64 | 265.75 | 0 |
| flask | 66 | 1401 | 17 | 0 | 0 | 1212.10 | 86.44 | 20.15 | 140.89 | 0 |
| full-stack-fastapi-template | 130 | 616 | 22 | 0 | 0 | 562.53 | 128.59 | 68.95 | 80.80 | 0 |
| hono | 418 | 10896 | 11 | 0 | 0 | 5138.13 | 234.29 | 41.61 | 170.48 | 0 |
| httpx | 60 | 1134 | 0 | 0 | 0 | 1644.57 | 98.27 | 34.12 | 848.60 | 0 |
| rich | 176 | 1796 | 36 | 0 | 0 | 3517.91 | 126.89 | 22.90 | 195.86 | 0 |
| sqlalchemy | 602 | 31959 | 80 | 0 | 0 | 50917.01 | 1091.99 | 53.14 | 702.43 | 0 |
| zod | 521 | 10052 | 7 | 0 | 0 | 4852.84 | 265.42 | 49.19 | 211.55 | 0 |

## Résultats du scoreur scellé

### Recherche interlangue

Le classement structurel utilise les paramètres, les contrôles imbriqués dans l’ordre du parcours, les fréquences d’opérateurs, les appels et leur arité, les fermetures et les petits entiers. Il ignore le texte des noms et des chaînes, les chemins et la langue dans le score. Les égalités de score conservent l’ordre de l’index. Un second profil réduit certains enchaînements d’expressions pour tolérer les traductions partielles. Les macros à crochets peuvent être relues comme tableaux pour extraire les sous-expressions. Une correspondance structurelle reste une suggestion, sans valeur de preuve.

Le banc a servi aux itérations de développement. Ces résultats ne mesurent pas la généralisation sur des dépôts inédits. Des fonctions distinctes ont la même structure après masquage. Des surcharges et des fonctions contenues dans des macros ont aussi des limites de source différentes de celles du banc.

SQLAlchemy compte 31 959 fonctions. Le p95 de recherche est de 53,139395 ms, le maximum de 63,04124 ms. La montée en charge reste visible pendant les 24 requêtes d’échauffement avec un p95 de 315,233116 ms, hors score. Le seuil de 150 ms s’applique aux requêtes à chaud. La recherche Python sur un corpus exclusivement Python conserve la voie historique. Cette voie ne concerne aucune des requêtes interlangues.

```json
{
  "retrieval": {
    "hits": 916,
    "macro_recall_by_repo": 0.916,
    "p95_ms": 48.234453,
    "passed": true,
    "queries": 1000,
    "recall_at_10": 0.916,
    "recall_by_direction": {
      "go->javascript": 1.0,
      "go->python": 0.992424,
      "go->rust": 0.8,
      "go->typescript": 0.776119,
      "javascript->go": 0.92,
      "javascript->python": 0.977273,
      "javascript->rust": 0.72,
      "javascript->typescript": 0.895522,
      "python->go": 0.84,
      "python->javascript": 1.0,
      "python->rust": 0.72,
      "python->typescript": 0.852941,
      "rust->go": 0.84,
      "rust->javascript": 1.0,
      "rust->python": 0.946565,
      "rust->typescript": 0.895522,
      "typescript->go": 0.96,
      "typescript->javascript": 1.0,
      "typescript->python": 0.992424,
      "typescript->rust": 0.88
    },
    "recall_by_repo": {
      "chi": 0.89,
      "clap": 0.78,
      "click": 0.99,
      "flask": 0.98,
      "full-stack-fastapi-template": 0.97,
      "hono": 0.87,
      "httpx": 0.98,
      "rich": 1.0,
      "sqlalchemy": 0.93,
      "zod": 0.77
    },
    "thresholds": {
      "recall_at_10_min": 0.9,
      "warm_p95_ms_max": 150.0,
      "warmups_per_repo_min": 20
    },
    "warmup_deficits": {},
    "warmups_per_repo": {
      "chi": 24,
      "clap": 24,
      "click": 24,
      "flask": 24,
      "full-stack-fastapi-template": 24,
      "hono": 24,
      "httpx": 24,
      "rich": 24,
      "sqlalchemy": 24,
      "zod": 24
    }
  }
}
```

### Équivalence conditionnelle

Les quatre threads utilisent le même contrat pour les deux classes. Les bornes sont de 2³¹ pour les entrées et de 65 536 pour les séquences, avec `rust_release=false` et `dynamic_params=true`. La mesure complète utilise le solveur interne (`SCI_VERIFY_FORCE_FALLBACK=1`) et un délai de 10 s par paire. La tentative exploratoire avec Z3 a été interrompue après la fin de la campagne interne. Les preuves sont conditionnelles aux hypothèses de domaine et aux lois embarquées. Les essais représentatifs ne suffisent jamais à conclure à l’égalité.

| Classe | Equal | Different | Unknown | Abstention |
|---|---:|---:|---:|---:|
| Négatifs | 0 | 67 500 | 132 500 | 66,25 % |
| Positifs | 2 400 | 0 | 0 | 0 % |

Au total, 132 500 des 202 400 paires restent indécidées (65,46 %). Le résultat ne signifie donc pas que tous les contre-exemples ont été trouvés.

Le calcul des verdicts dure 371,543131028 s. Le p50 par paire vaut 2,559789 ms et le p95 vaut 21,275267 ms. Les résultats des deux premières séries ont été conservés lors des dernières optimisations propres à `check_diff`. Les sources locales référencées dans le JSON correspondent à la vérification finale.

```json
{
  "cross_lang": {
    "negatives": {
      "Different": 67500,
      "Unknown": 132500,
      "abstention_rate": 0.6625,
      "false_proofs": 0,
      "total": 200000
    },
    "passed": true,
    "positives": {
      "Equal": 2400,
      "abstention_rate": 0.0,
      "recall": 1.0,
      "total": 2400
    },
    "thresholds": {
      "false_proofs_max": 0,
      "positive_recall_min": 0.9
    }
  }
}
```

### P58 et P59

Le contrôle partage le contenu des fichiers inchangés, leurs analyses et leurs jetons avec l’index. Il consulte directement la présence de l’instantané en base. Les fonctions modifiées servent de point de départ à la recherche de doublons dans tout le périmètre. La comparaison avec la version antérieure d’une paire intervient après certification. Les ajouts de commentaires indépendants peuvent réutiliser les intervalles corrigés après comparaison des arbres syntaxiques. Pour un ajout Python indépendant en fin de fichier, le module complet est validé et seule la nouvelle fonction est normalisée. En cas de doute, le moteur réanalyse le fichier.

Le contrôle incrémental cible les fonctions entières. Il ne restitue pas tous les doublons historiques et ne fait pas l’exploration exhaustive de fragments internes de l’analyse complète. Les blocages exigent un certificat d’identité ou une factorisation vérifiée. Le corpus négatif comprend uniquement des insertions de commentaires et les cas positifs sont des injections synthétiques. La précision observée ne permet pas de prédire le taux de faux blocages en production.

```json
{
  "p58p59": {
    "false_blocks": 0,
    "false_negatives": 7,
    "negatives": 1000,
    "p95_ms": 276.681501,
    "passed": true,
    "per_repo": {
      "chi": {
        "negatives": 100,
        "positives": 12,
        "true_negatives": 100,
        "true_positives": 12
      },
      "clap": {
        "negatives": 100,
        "positives": 12,
        "true_negatives": 100,
        "true_positives": 12
      },
      "click": {
        "negatives": 100,
        "positives": 12,
        "true_negatives": 100,
        "true_positives": 12
      },
      "flask": {
        "negatives": 100,
        "positives": 12,
        "true_negatives": 100,
        "true_positives": 12
      },
      "full-stack-fastapi-template": {
        "false_negatives": 1,
        "negatives": 100,
        "positives": 12,
        "true_negatives": 100,
        "true_positives": 11
      },
      "hono": {
        "negatives": 100,
        "positives": 12,
        "true_negatives": 100,
        "true_positives": 12
      },
      "httpx": {
        "negatives": 100,
        "positives": 12,
        "true_negatives": 100,
        "true_positives": 12
      },
      "rich": {
        "negatives": 100,
        "positives": 12,
        "true_negatives": 100,
        "true_positives": 12
      },
      "sqlalchemy": {
        "false_negatives": 2,
        "negatives": 100,
        "positives": 12,
        "true_negatives": 100,
        "true_positives": 10
      },
      "zod": {
        "false_negatives": 4,
        "negatives": 100,
        "positives": 12,
        "true_negatives": 100,
        "true_positives": 8
      }
    },
    "positives": 120,
    "precision": 1.0,
    "recall": 0.941667,
    "thresholds": {
      "false_blocks_max": 0,
      "p95_ms_max": 300.0,
      "precision_min": 0.95,
      "warmups_per_repo_min": 20
    },
    "true_positives": 113,
    "warmup_deficits": {},
    "warmups_per_repo": {
      "chi": 24,
      "clap": 24,
      "click": 24,
      "flask": 24,
      "full-stack-fastapi-template": 24,
      "hono": 24,
      "httpx": 24,
      "rich": 24,
      "sqlalchemy": 24,
      "zod": 24
    }
  }
}
```

## Reproduction

Depuis la racine du projet après compilation, utiliser des clones jetables dans `$r` et un répertoire de résultats `$p`. Le pilote réinitialise ces clones et supprime leurs fichiers non suivis. Les empreintes SHA-256 des prédictions figurent dans le JSON.

```sh
b=bench/v3_polyglot
e=target/release/examples/eval_polyglot_v3
"$e" retrieval "$b/retrieval_queries.jsonl.gz" "$r" "$p/retr.jsonl"
python3 "$b/eval_polyglot.py" --retrieval "$p/retr.jsonl"
SCI_VERIFY_FORCE_FALLBACK=1 "$e" cross-lang "$b/cross_lang_negatives.jsonl.gz" "$b/cross_lang_positives.jsonl.gz" "$p/cross_fallback.jsonl" 4
python3 "$b/eval_polyglot.py" --cross-lang "$p/cross_fallback.jsonl"
"$e" p58p59 "$b/p58_p59_manifest.json" "$r" "$p/diff.jsonl"
python3 "$b/eval_polyglot.py" --p58p59 "$p/diff.jsonl"
```

## Vérifications

ABI v2 OK, 64 rows, baseline SHA-256 1f16e290907152d412770089f8535ec69fc49481ad88f2341988e1899198d3a7

Audit Cargo de 246 paquets, zéro licence absente et zéro dépendance exclusivement GPL ou AGPL.

- `scope_check` — OK (only crates/sci-core/** and crates/sci-store/** modified)
- `cargo_fmt` — OK (cargo fmt --all -- --check, exit 0)
- `cargo_clippy` — OK (cargo clippy --locked --workspace --all-targets -- -D warnings, exit 0)
- `cargo_test_workspace` — OK (715 passed, 0 failed, 0 ignored)
- `release_build` — OK (sci-cli, sci-core, extract_features, eval_polyglot_v3)
- `abi_v2` — ABI v2 OK, 64 rows, baseline SHA-256 1f16e290907152d412770089f8535ec69fc49481ad88f2341988e1899198d3a7
- `acceptance_m1_5` — 17 responses matched across CLI/MCP and two independent replays; timeout and validation passed
- `license_audit` — OK (246 packages, 0 missing, 0 GPL/AGPL-only)
