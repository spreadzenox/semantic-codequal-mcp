# P58/P59 • contrôle Python

**Les quatre critères passent.** Sur 367 paires, 55 propositions sont correctes et 0 erronées. La précision observée est de 100.00 % (Wilson à 95 % [93.47 %, 100.00 %]). Sa borne basse reste sous 95 %. Le rappel atteint 50.00 % (55/110, [40.82 %, 59.18 %]). Le contrôle ne remplace pas la revue humaine multi-dépôts.

Sur 1 000 modifications propres, **aucun faux blocage** (Wilson [0.00 %, 0.38 %]). Sur 120 introductions positives, le moteur en bloque 30, soit 25.00 % (Wilson [18.11 %, 33.44 %]). Les décisions à chaud et à froid concordent. Les [résultats du script gelé](v3-2-factorizable-report.json) détaillent les douze projets, les abstentions, les intervalles et les 2 000 rééchantillonnages par composant.

| Index | Diffs | p50 ms | p95 ms | Max ms | Délais dépassés |
|---|---:|---:|---:|---:|---:|
| Base préindexée | 1120 | 56.480498 | 121.412440 | 699.171535 | 0 |
| Vide | 1120 | 76.085120 | 142.381710 | 697.908195 | 0 |

## Protocole et limites

Le pilote mélange les trois flux avec la graine 138. Il conserve les identifiants hors du moteur et transmet à `eval_factor_v3` uniquement les chemins et les sources gauche/droite ou avant/après. Chaque cas utilise un dépôt Git temporaire sur tmpfs, avec politique de base en mode enforce. Le chronomètre mesure l’aller-retour JSONL sur stdio, capture et analyse incrémentale comprises. Après la passe à froid, le pilote supprime le cache et indexe uniquement la base. Le script impose un identifiant unique. Le JSON publié couvre donc la passe à chaud et la table restitue séparément la mesure à froid. Une première passe sur disque avant renforcement des contrôles SSA donnait 133,618 ms au p95 à chaud.

La recherche compare des fonctions entières de même forme de graphe. Elle refuse notamment les écritures sur attribut ou indice, les appels non résolus et les retours multiples. Pour un corps fermé identique, la preuve porte sur la réinsertion exacte dans chaque fonction. Elle conserve les sorties exceptionnelles et les effets potentiels des opérateurs dynamiques dans les frontières SSA. Elle ne démontre pas la pureté d’une surcharge Python arbitraire. Le squelette partagé reste une suggestion en lecture seule. La sélection restrictive explique le rappel limité.
