# ADR-003 — IR sémantique et connaissances partielles

## Statut

Proposé.

## Contexte

Les frontends Python et TypeScript rencontrent des appels dynamiques, des attributs calculés, des modules externes et du code incomplet. Une perte d’information sur les aliases, les effets ou la provenance introduirait des équivalences artificielles et masquerait des coûts dominants. Le moteur doit exploiter les fragments résolus au sein d’une même fonction.

## Décision

Adopter l’IR commune SSA/CFG/DFG/PDG et le graphe d’appels décrits dans [le contrat IR](../02-architecture-and-ir.md#2-contrat-de-lir-commune). Inclure spans source, types, intervalles, symboles, conditions de chemin, contraintes, états mémoire, effets, exceptions, allocations et hypothèses. Les métadonnées couvrent les dépendances externes et les cibles dynamiques incomplètes.

Modéliser chaque fait par `Knowledge<T>` (`Exact`, `Approx`, `Conditional`, `Unknown`). Joindre par enveloppe conservatrice et maintenir les liens de provenance quand le domaine est élargi. Pour chaque occurrence opaque, conserver un `UnknownOrigin` et son `SymbolId` unique, ses arguments, résultats possibles, dépendances et effets. Référencer une même valeur SSA sans réidentifier son origine. Un `phi` entre deux sites opaques préserve les deux identités et leurs arêtes. Les motifs de recherche peuvent rapprocher deux classes d’opacité, et les preuves travaillent sur la provenance complète. Calculer `ResolutionMetrics` en compteurs par fragment, par fonction et pour le snapshot.

Garder les opérations de langage dynamique sous forme abstraite. Réserver la projection LLVM aux régions et profils suffisamment résolus, en documentant représentation numérique, hypothèses de lowering, mémoire et observables aux frontières. La normalisation N1–N4 produit des témoins versionnés et N5 emploie, selon la capacité, un modèle SMT direct ou une validation LLVM bornée. [Alive2, PLDI 2021](https://users.cs.utah.edu/~regehr/alive2-pldi21.pdf).

## Compromis

| Dimension | Compromis |
| --- | --- |
| Couverture | L’IR conserve les régions dynamiques et les erreurs récupérées. Les sous-ensembles prouvables dépendent du frontend et des profils modélisés. |
| Précision | Les unions, élargissements et effets conservateurs peuvent réduire la précision et la capacité de factorisation. |
| Rigueur formelle | Les hypothèses satisfiables et les observables sont des éléments du résultat de preuve. Les faits encore opaques maintiennent les obligations ouvertes. |
| Latence | Le calcul de dépendances et de points fixes est borné. Les requêtes réutilisent le cache versionné et les résumés par unité. |
| Complexité | Les graphes, tables d’identités et validateurs exigent une convention stable d’encodage et une validation croisée Rust/JSON. |

## Alternatives rejetées

- Utiliser un symbole générique pour toutes les inconnues, ce qui rendrait indiscernables deux producteurs d’effets ou de valeurs.
- Abaisser tout Python/TypeScript vers LLVM immédiatement, ce qui forcerait des approximations au niveau des opérations de langage avant l’analyse.
- Limiter la représentation à un AST normalisé, ce qui laisse implicites les dépendances mémoire, les états d’exceptions et les conditions de flot utiles aux deux axes.

## Risques & mitigations

- **Explosion des chemins et des ensembles de cibles.** Borner le calcul par unités de travail, utiliser jointures et élargissements, conserver les causes par références et exposer la couverture.
- **Faux positifs de preuve sur des appels opaques.** Tester deux sites identiques syntaxiquement mais produisant des effets distincts, y compris derrière un `phi` et dans une boucle. Valider `must ⊆ may`, la dominance et chaque précondition réellement utilisée par les règles.
- **Incompatibilités de données.** Épingler les versions de frontend, IR, passes et vérificateur dans les clés. Recalculer en cas de version incompatible et dédupliquer les artefacts par encodage canonique.
