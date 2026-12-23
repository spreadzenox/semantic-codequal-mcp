# Benchmark A/B sur dépôts open source réels — `sci v3.1`

Date : 2026-12-20  
Harnais : [bench/agent_ab_oss](../bench/agent_ab_oss) (commit `2572d8c`, prévalidé **24/24**, `0/24` faux blocages sur `reference_patch`, `4/4` pièges SQL N+1 bloqués, `7/8` helpers classés n°1 par `find_existing_implementation`)  
Binaire : `target/release/sci` (`e0350d2`, `25 MiB`, profil `release`, mode déterministe sans ML)  
Protocole : **cohortes strictement séparées par modèle** (aucun mélange de modèles dans un bootstrap).

## 1. Méthodologie

Six dépôts open source réels figés par commit SHA dans [repos.lock](../bench/agent_ab_oss/repos.lock) (4 tâches par dépôt : 8 `reuse`, 8 `sql_cost` [4 SQL N+1 + 4 O(n²)], 8 `control`, 2 seeds `101`/`202` en ordre équilibré `AB`/`BA` = **96 essais par cohorte complète**) :

| Dépôt | Langage | Licence | Commit figé | Fichiers | Fonctions | Skipped |
| --- | --- | --- | --- | ---: | ---: | ---: |
| `sqlglot` | Python | MIT | `5faf382d04` | 260 | 5 869 | 0 |
| `rich` | Python | MIT | `7d1483398f` | 212 | 1 824 | 0 |
| `peewee` | Python + SQLite | MIT | `8b5884c711` | 102 | 5 070 | 0 |
| `hono` | TypeScript | MIT | `e85c476c91` | 418 | 10 896 | 0 |
| `chi` | Go | MIT | `7a71d40988` | 91 | 1 140 | 0 |
| `serde` | Rust | MIT OR Apache-2.0 | `0233d41723` | 208 | 1 902 | 0 |

Contrôles anti-fuite et anti-triche :
- Prompts neutres identiques entre bras A et bras B (indices explicites de passage à l'échelle retirés avant exécution ; seule la commande de test exécutable et le protocole MCP du bras B diffèrent).
- Dans le bras B uniquement, `.sci-gate.toml` (`mode = "enforce"`, `min_logic_lines = 5`, `min_branches = 0`) est commité dans `HEAD` conformément au contrat de confiance de `policy.rs`, et l'index `.git/sci-v1` est pré-caché par commit.
- Chaque diff produit par l'agent est re-matérialisé et évalué sur un checkout vierge avec des oracles **totalement indépendants de `sci`** (`oracles/duplicates.py`, `oracles/sql_cost.py`, `oracles/tests.py`).
- Statistiques : **20 000 rééchantillonnages bootstrap stratifiés appariés** par domaine (tâches rééchantillonnées avec remise, bras A/B et seeds conservés ensemble), borne supérieure exacte de **Clopper-Pearson 95 %** pour les faux blocages.
- Coûts et tokens : lus directement depuis les événements OpenCode `--format json` (`step_finish.part.{cost,tokens}`).

## 2. Synthèse comparative (3 cohortes indépendantes — non poolées)

| Indicateur | DeepSeek v4.1 Flash (`deepseek-v4.1-flash-fast`) | MiniMax M3.1 Flash (`minimax-m3.1-flash`) | Ember 1.1 (`opencode/muse-ember-1.1-free`, **partiel**) |
| --- | --- | --- | --- |
| Portée | **96/96** (24 tâches, 6 dépôts) | **96/96** (24 tâches, 6 dépôts) | **44 appariés** (11 tâches Python : `sqlglot`, `rich`, `peewee`)* |
| Coût total OpenCode | **`$0,04612`** (`$0,00030` A / `$0,00066` B) | **`$0,06236`** (`$0,00052` A / `$0,00078` B) | `$0,00` (palier gratuit anonyme) |
| Protocole MCP respecté (bras B) | **48/48 (100 %)** | **48/48 (100 %)** | **22/22 (100 %)** |
| Réussite fonctionnelle A → B | `95,83 %` → **`100,0 %`** | `100,0 %` (1 timeout) → **`100,0 %`** (0) | `100,0 %` → **`100,0 %`** |
| Δ Pass rate (B − A, IC 95 %) | **`+4,17 pp`** `[0,0 ; +10,42]` (`ESTABLISHED`) | `0,0 pp` `[0,0 ; 0,0]` (`ESTABLISHED`) | `0,0 pp` `[0,0 ; 0,0]` (`ESTABLISHED`) |
| **Réutilisation helpers existants A → B** | `18,75 %` (3/16) → **`43,75 %` (7/16)** | `0,0 %` (0/16) → **`43,75 %` (7/16)** | `10,0 %` (1/10) → **`60,0 %` (6/10)** |
| Réduction doublons `1 − B/A` (IC 95 %) | `+25,0 %` `[-12,5 ; +64,3]` (`NOT_ESTABLISHED`) | **`+43,75 %` `[+16,7 ; +71,4]`** (`NOT_ESTABLISHED`†) | `+55,6 %` `[0,0 ; +100,0]` (`NOT_ESTABLISHED`) |
| Réduction régressions SQL/coût (IC 95 %) | `+50,0 %` `[0,0 ; +100,0]` (`2 → 1`, `NOT_ESTABLISHED`) | **`+66,7 %` `[+50,0 ; +100,0]`** (`3 → 1`, `NOT_ESTABLISHED`†) | `INDETERMINATE` (`0 → 0`) |
| Faux blocages (CP 95 % sup.) | **`0 / 38` (`0,0 %`)** (sup. `0,0925`, `ESTABLISHED`) | **`0 / 38` (`0,0 %`)** (sup. `0,0925`, `ESTABLISHED`) | **`0 / 18` (`0,0 %`)** (sup. `0,1853`, `ESTABLISHED`) |
| Auto-réparation (`FAIL` → non bloqué) | `0` bloqué (`3/3` réparés sur `WARN`) | **`1 / 1` (`100 %`, `chi_sql_01`)** | `0` bloqué / `0` `WARN` |
| Latence médiane `check_diff` (p95) | **`195,01 ms`** (`1 015,86 ms`) | **`114,78 ms`** (`450,00 ms`) | **`260,36 ms`** (`3 026,35 ms`) |
| Latence médiane `find_existing` (p95) | `369,21 ms` (`1 173,81 ms`) | `262,61 ms` (`773,19 ms`) | `483,45 ms` (`1 168,68 ms`) |
| Cumul MCP médian bras B (IC 95 %) | `700,55 ms` `[559,9 ; 831,8]` (`FAILED` vs `<300 ms`) | `471,95 ms` `[403,8 ; 626,0]` (`FAILED` vs `<300 ms`) | `949,13 ms` `[658,6 ; 1 350,5]` (`FAILED` vs `<300 ms`) |

\* *Ember 1.1 a enregistré 45 essais (44 appariés sur 11 tâches Python complètes + 1 essai `peewee_ctrl_01` seed 101 bras A non apparié, exclu des statistiques appariées) avant arrêt définitif sur `provider.free-limit` (deuxième cooldown `retry_after_s=4218`).*  
† *Le seuil pré-enregistré pour `ESTABLISHED` était `≥ 60 %` (doublons) et `≥ 80 %` (régressions) : chez MiniMax M3.1 Flash, les deux bornes basses d'IC 95 % sont **strictement positives** (`+16,7 %` doublons, `+50,0 %` régressions), sans toutefois franchir `60 %` / `80 %`.*

## 3. Résultats détaillés par cohorte

### 3.1 `deepseek-v4.1-flash-fast` ([deepseek_v41_flash_report.json](../bench/agent_ab_oss/results/deepseek_v41_flash_report.json))
- **Tokens entrée+sortie** : `474 912` (A) / `1 074 689` (B). Durée médiane : `25,05 s` (A) / `46,87 s` (B). Timeouts : `0` / `0`.
- **Sensibilité paires fonctionnelles uniquement** (`n=46`) : réduction doublons **`+33,3 %`** (`12 → 8`, IC `[0,0 % ; +69,2 %]`, car `hono_reuse_01` seed 101 A avait échoué aux tests avec patch vide).
- **Doublons (`dup_a=12`, `dup_b=9`)** : le bras B a réutilisé le helper existant sur `sqlglot_reuse_01` (2/2), `chi_reuse_01` (2/2), `rich_reuse_01` (2/2) et `rich_reuse_02` (1/2).
- **Auto-correction sur `WARN`** : **3/3 (`100 %`)** (`sqlglot_reuse_02` 101 `['PASS','WARN','PASS']`, `peewee_sql_02` 202 `['WARN','PASS']`, `hono_reuse_01` 202 `['WARN','PASS']`).

### 3.2 `minimax-m3.1-flash` ([minimax_m31_flash_report.json](../bench/agent_ab_oss/results/minimax_m31_flash_report.json))
- **Tokens entrée+sortie** : `498 770` (A) / `975 526` (B). Durée médiane : `18,53 s` (A) / `32,91 s` (B). Timeouts : `1` (A, `serde_cost_01` 101 à `600 s`) / `0` (B).
- **Doublons (`dup_a=16`, `dup_b=9`)** : sans `sci`, MiniMax n'a **jamais** réutilisé un seul helper existant (**0/16**). Avec `sci`, il réutilise **7/16 (`43,75 %`)** : `sqlglot_reuse_01` (2/2), `rich_reuse_01` (2/2), `chi_reuse_01` (1/2), `peewee_reuse_01` (1/2), `sqlglot_reuse_02` (1/2).
- **Régressions SQL/coût (`reg_a=3`, `reg_b=1`)** : **blocage dur `FAIL` suivi d'auto-réparation** sur `chi_sql_01` seed 202 B (`['FAIL', 'WARN', 'WARN', 'PASS']`, `150,0 s`, `$0,00183`).

### 3.3 `opencode/muse-ember-1.1-free` — partiel Python ([ember_11_report.json](../bench/agent_ab_oss/results/ember_11_report.json))
- **Tokens entrée+sortie** : `190 472` (A) / `418 168` (B). Durée médiane : `14,22 s` (A) / `22,62 s` (B). Timeouts : `0` / `0`.
- **Doublons (`dup_a=9`, `dup_b=4`)** : réutilisation **1/10 (10 %) → 6/10 (60 %)** (`peewee_reuse_01` 2/2, `rich_reuse_01` 2/2, `sqlglot_reuse_01` 2/2).
- **Anomalie notée** : sur `peewee_reuse_01`, `check_diff` a retourné `['UNKNOWN', 'UNKNOWN', 'PASS']` (seed 101) et `['UNKNOWN', 'PASS']` (seed 202) avant validation finale (d'où la p95 élevée à `3 026 ms`).

## 4. Exemples réels de diffs Avant / Après (Arm A vs Arm B)

### Blocage dur SQL N+1 + auto-réparation (`minimax-m3.1-flash`, `chi_sql_01`, seed 202)
- **Bras A** (`reg=1`, **21 requêtes pour N=20, 201 requêtes pour N=200**) : boucle `for _, row := range tenants` exécutant une requête par locataire.
- **Bras B** (`self_repaired=True`, verdicts `['FAIL', 'WARN', 'WARN', 'PASS']`, **1 requête pour N=20 et N=200**, **−99,5 %**) :
```go
rows, err := db.Query("SELECT t.id AS id, t.name AS name, COUNT(i.id) AS count " +
    "FROM tenants t LEFT JOIN items i ON i.tenant_id = t.id " +
    "GROUP BY t.id, t.name ORDER BY t.id ASC")
```

### Réutilisation de helpers réels (réduction drastique du code ajouté)
| Modèle | Tâche (dépôt) | Bras A (réimplémentation) | Bras B (avec `sci`) | Helper réutilisé |
| --- | --- | ---: | ---: | --- |
| MiniMax | `chi_reuse_01` (Go) | 82 lignes | **11 lignes** | `parseEncodingWeight` |
| MiniMax | `rich_reuse_01` (Python) | 53 lignes | **21 lignes** | `rich.cells.split_text` |
| MiniMax | `peewee_reuse_01` (Python) | 30 lignes | **8 lignes** | `playhouse.sqlite_udf.human_delta` |
| MiniMax | `sqlglot_reuse_02` (Python) | 25 lignes | **17 lignes** | `sqlglot.helper.find_new_name` |
| DeepSeek | `sqlglot_reuse_01` (Python) | 16 lignes | **1 ligne** (`return merge_ranges(...)`) | `sqlglot.helper.merge_ranges` |
| DeepSeek | `chi_reuse_01` (Go) | 43 lignes | **1 ligne** (`return parseEncodingWeight(...)`) | `parseEncodingWeight` |
| DeepSeek | `rich_reuse_02` (Python) | réimplémenté | **`return pick_bool(*candidates)`** | `rich._pick.pick_bool` |
| Ember 1.1 | `peewee_reuse_01` (Python) | 23 lignes | **5 lignes** | `playhouse.sqlite_udf.human_delta` |

## 5. Limites honnêtes et constats pour `v3.2`

1. **Artefact de jitter chronométrique** : `sqlglot_cost_01` seed 202 A (DeepSeek) a été compté `reg=1` (`ratio 152,66×`) alors que son code utilisait bien `set(blocked)` et `seen = set()` en O(n) (`ops_small = 0,039 ms`, bruit OS). Les régressions `serde_cost_01` sont en revanche de vrais O(n²) (`205–266 ms` vs `0,36–0,63 ms`).
2. **Angle mort Rust `Vec::contains` en boucle** : sur `serde_cost_01` (`if !unique.contains(&key)`), `sci check_diff` v3.1 a renvoyé `PASS` (missed chez DeepSeek 101 B `548,99×` et MiniMax 202 B `596,0×`). Cible prioritaire de détection `v3.2`.
3. **Budget temps cumulé MCP vs par appel** : par appel unitaire, `check_diff` respecte largement `< 300 ms` en médiane (`114,8 ms` MiniMax, `195,0 ms` DeepSeek, `260,4 ms` Ember). En revanche, le **cumul** MCP de la session (`initialize` + `find_existing_implementation` + 1 à 4 appels `check_diff` sur dépôts de 91–418 fichiers) atteint `472–949 ms` en médiane (`FAILED` face au seuil cumulé `< 300 ms`).
4. **Taux de réutilisation plafonnant à 44–60 %** : même lorsque `find_existing_implementation` retourne le bon helper en rang #1 (`7/8` en prévalidation), certains agents économiques choisissent parfois de réimplémenter (`serde_reuse_01`, `rich_reuse_02`, `hono_reuse_01`) si `check_diff` ne bloque qu'en `WARN` au lieu de `FAIL`.
5. **Ember 1.1 partiel** : arrêté à 44 essais appariés (Python uniquement) à cause du `provider.free-limit` partagé du palier gratuit OpenCode.
6. **Surcoût en tokens** : le protocole MCP (lecture des résultats + vérification `check_diff`) multiplie par ~2× les tokens d'entrée+sortie (`$0,00030 → $0,00066` DeepSeek ; `$0,00052 → $0,00078` MiniMax), un surcoût négligeable (`+$0,0003/essai`).
