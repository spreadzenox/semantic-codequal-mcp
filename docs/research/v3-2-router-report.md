# Routage facultatif avant vérification

Sur les 20 000 paires mélangées (graine 138), le routeur déterministe conserve **100 %** des équivalences construites, avec **100 %** d’accord et un p95 à chaud de **0,070069 ms** au rang supérieur. Mesure release après amorçage, de l’analyse des deux sources à la décision, hors transport. Le pilote conserve les identifiants et transmet uniquement les deux sources à `eval_router_v3`.

| Référence / prédiction | Now | Later | SkipAdvisory |
|---|---:|---:|---:|
| Now | 10 000 | 0 | 0 |
| Later | 0 | 5 000 | 0 |
| SkipAdvisory | 0 | 0 | 5 000 |

Première passe avec priorité aux appels opaques, 95 % d’accord, 87,5 % de rétention, p95 de 0,065522 ms. La décision corrigée conserve les calculs de séquence mixtes dans Later. **Ce second passage réutilise le corpus** après consultation des scores agrégés. Un rejeu du binaire final sur les mêmes entrées reproduit la matrice et donne un p95 de 0,067646 ms. Une confirmation indépendante reste nécessaire avant activation par défaut.

Le classement compte les embranchements et opérateurs et détecte séquences et appels dans le CST. Il est indépendant de F2/2, sans modèle ONNX. Toute erreur d’analyse ou entrée hors budget renvoie Now. La voie facultative reste désactivée par défaut. Seule l’exploration peut ignorer une paire, qui reste inconnue. Les preuves et les blocages gardent leur vérification intégrale.

[Résultats bruts](v3-2-router-report.json)
