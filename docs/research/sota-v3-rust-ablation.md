# Bio-BLAST v3 • ablation Rust

**Aucun des cinq contrastes retenu.** Le test porte sur 200 composants indépendants de la bibliothèque standard Python, soit 800 paires positives et 200 pièges. Les 40 composants de développement sont exclus du calcul. Le pilote de `ablation_v3` reçoit les sources et l’identifiant de restitution, sans annotations. Il exécute les six profils en ordre tournant avec le même budget par paire. Le chronomètre mesure la recherche après abaissement commun. La mémoire est le maximum résident du processus partagé sous Linux, donc ne permet pas d’isoler le surcoût d’un profil.

## Premier résultat

Une localisation exacte requiert une IoU ≥ 0,70 sur chaque côté. Le taux de succès au rang 1 inclut les rejets corrects des pièges.

| Profil | Exactes | Rang 1 | Précision | Rappel | Span-F1 | p50 ms | p95 ms | Pic octets | Tronquées |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| baseline | 323 | 0.330 | 0.38135 | 0.40375 | 0.39223 | 12.592 | 76.995 | 7065600 | 31 |
| two_hit | 321 | 0.328 | 0.38443 | 0.40125 | 0.39266 | 9.757 | 67.939 | 7065600 | 18 |
| nul_inverse | 325 | 0.332 | 0.38371 | 0.40625 | 0.39466 | 14.323 | 80.818 | 7065600 | 36 |
| weighted_seeds | 323 | 0.330 | 0.38135 | 0.40375 | 0.39223 | 12.677 | 79.766 | 7065600 | 31 |
| maximal_repeats | 323 | 0.330 | 0.38135 | 0.40375 | 0.39223 | 12.519 | 77.144 | 7065600 | 31 |
| combined | 323 | 0.330 | 0.38683 | 0.40375 | 0.39511 | 10.544 | 72.826 | 7065600 | 24 |

Aucun dépassement de délai ni saturation. Les six profils dépassent le plafond de troncature de 1 %. Les autres budgets sont respectés (p95 de 100 ms, mémoire de 512 Mio, saturation de 1 %, aucun délai dépassé).

## Tests appariés par composant

Le script gelé `bench/v3_blast/ablate.py` recalcule les ratios sur 10 000 rééchantillonnages appariés avec la graine 20261219. Chaque permutation unilatérale échange les résultats par composant sur 2 000 tirages. La procédure de Holm à 5 % s’arrête au premier rang car p dépasse 0,01.

| Contraste | Δ Span-F1 | IC 95 % Δ | IC 95 % ratio | p brute | Seuil de Holm | Décision |
|---|---:|---:|---:|---:|---:|---|
| combined | 0.002879 | [-0.003254, 0.009838] | [0.991760, 1.025184] | 0.228386 | 0.010000 | Drop |
| two_hit | 0.000432 | [-0.004409, 0.003889] | [0.988819, 1.009864] | 0.470265 | 0.012500 | Drop |
| nul_inverse | 0.002429 | [0.000000, 0.007362] | [1.000000, 1.019544] | 0.502749 | 0.016667 | Drop |
| maximal_repeats | 0.000000 | [0.000000, 0.000000] | [1.000000, 1.000000] | 1.000000 | 0.025000 | Drop |
| weighted_seeds | 0.000000 | [0.000000, 0.000000] | [1.000000, 1.000000] | 1.000000 | 0.050000 | Drop |

Les masques pondérés et les répétitions maximales ne changent pas le Span-F1 mesuré. Les gains ponctuels des trois autres profils restent compatibles avec un gain nul. Chaque contraste échoue à la fois sur la borne inférieure de l’intervalle du gain, le test corrigé et le plafond de troncature. Le profil de référence lui-même reste hors budget. Ces mesures sur paires isolées ne permettent pas de conclure sur une recherche à l’échelle d’un dépôt entier.

[Mesures, graines et décisions brutes](sota-v3-rust-ablation.json)
