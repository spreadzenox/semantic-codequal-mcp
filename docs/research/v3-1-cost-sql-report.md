# V3-1 — Coûts rationnels et SQL

**PASS** sur les 1 000 paires du banc fermé. Les 30 880 bornes attendues couvrent le maximum de cinq mesures par cellule, sans sous-estimation ni valeur manquante. Le [rapport JSON](v3-1-cost-sql-report.json) détaille les 80 familles et leurs intervalles de Wilson bilatéraux à 95 %. Aucun contre-exemple ne subsiste.

| Strate | VP | VN | FP | FN | Rappel et IC 95 % | Fausses alertes et IC 95 % |
|---|---:|---:|---:|---:|---|---|
| stdlib | 100 | 100 | 0 | 0 | 100 % [96,301 – 100] | 0 % [0 – 3,699] |
| arrays | 100 | 100 | 0 | 0 | 100 % [96,301 – 100] | 0 % [0 – 3,699] |
| orm | 100 | 100 | 0 | 0 | 100 % [96,301 – 100] | 0 % [0 – 3,699] |
| sql | 100 | 100 | 0 | 0 | 100 % [96,301 – 100] | 0 % [0 – 3,699] |
| io_chains | 100 | 100 | 0 | 0 | 100 % [96,301 – 100] | 0 % [0 – 3,699] |
| **Ensemble** | **500** | **500** | **0** | **0** | **100 % [99,238 – 100]** | **0 % [0 – 0,762]** |

| Unité | Bornes vérifiées | Sous-estimations | Manquantes |
|---|---:|---:|---:|
| `cpu_ops` | 6 040 | 0 | 0 |
| `peak_ram_bytes` | 6 040 | 0 | 0 |
| `alloc_volume_bytes` | 6 040 | 0 | 0 |
| `db_roundtrips` | 8 920 | 0 | 0 |
| `http_roundtrips` | 640 | 0 | 0 |
| `sql_rows_scanned` | 3 200 | 0 | 0 |

## Méthode et limites

L’option JSON `"cost_v3": true` des deux outils de coût ajoute `data.cost_v3`. La clé associe cliché, chemin, fonction, version d’analyse et empreinte du catalogue. Le calcul à la demande garde le rapport v2 pour le ML. Le pont accepte DDL, SQLAlchemy, TypeORM et Prisma. Les outils détectent les modèles SQLAlchemy du module courant. Le banc privilégie le DDL physique sur les déclarations ORM.

L’exemple `eval_cost_v3` lit uniquement l’entrée standard de `run.py`. Il relie les appels Python aux sites IR, propage les effets DB et HTTP avec `analyze_v3`, puis évalue les expressions avec des rationnels sur 128 bits. Les lots incomplets sont arrondis par excès. Les gardes modulaires et les ensembles de clés déjà vues limitent les appels du profil fermé. Chaque paire fournit la comparaison des six ordres de croissance. Le verdict fini compare les bornes de l’unité principale à la plus grande taille. En SQL direct, il signale la perte d’un accès indexé sur la relation externe. Le plafond de visites conserve un passage sur les n candidats et, en cas de jointure, au plus une correspondance interne par clé primaire. Un index admissible ne garantit pas son choix par le moteur.

Pour les noyaux CPython, le parcours de la fonction d’entrée exclut la préparation et inclut les générateurs, copies, décalages et sondages de liste. Le modèle réserve 64 instructions par étape ou élément copié, 512 octets cumulés par étape, 4 Kio par élément matérialisé et 64 Kio fixes pour la mémoire. Il inclut le dépliage des arguments et les entiers produits par `range`. Ces marges sont propres aux noyaux et dimensions du banc. La validation reste finie, sans garantie sur les entrées libres ni sur les bibliothèques tierces.

## Reproduction et compatibilité

- Les commandes `run.py` et `report.py` du [protocole](../../bench/v3_cost/README.md) utilisent les mesures Docker scellées. `oracle.py --verify` valide les 1 000 cas et 400 plans par moteur. Aucune régénération de l’oracle.
- `check_abi_v2.py --verify` confirme les 64 lignes et la parité FP32. SHA-256 de la référence ABI v2 `519262330e1eb43f34a0e9c0eca069042c8f7e643624c1693bfbcd70d4e1ff15`.
- Aucun changement dans `sci-cost`, le catalogue, `sci-sql` ou le ML. Les 180 règles du catalogue sont valides.
- `python3 fixtures/m1_5/acceptance.py target/release/sci` confirme 16 réponses identiques entre CLI et MCP sur deux exécutions, ainsi que les contrôles de délai et de validation.
- Cargo en mode verrouillé, deux tâches de compilation et tests en série. 420 tests Rust réussis, dont 10 nouveaux tests d’intégration, aucun échec ni test ignoré. Formatage et Clippy avec avertissements bloquants validés.
  Une exécution pendant la compilation release a échoué dans `egraph_ablation_keep_drop` puis sur le verrou empoisonné du test suivant. La reprise intégrale sans compilation concurrente a réussi sans modification de `sci-norm`.
- Audit des 239 paquets de `cargo metadata --locked --format-version 1`. Aucune licence manquante et aucune dépendance exclusivement GPL ou AGPL.
