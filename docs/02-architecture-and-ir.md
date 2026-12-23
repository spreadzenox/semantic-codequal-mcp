# Architecture cible et IR sémantique

Spécification de phase 0. Le moteur, l’API de bibliothèque, le CLI et le serveur MCP sont en Rust. Python est le premier langage **analysé**. Le frontend TypeScript vient ensuite, puis les frontends C, C++ et Rust. Le dossier `ml/` contient les travaux Python hors ligne. Le cœur et le serveur MCP sont distribués sous `MIT OR Apache-2.0`.

## 1. Workspace Cargo et chemin d’exécution

Les flèches dans la colonne de droite indiquent les dépendances directes entre crates internes. Les composants métier exposent des types et des fonctions indépendants du transport.

| Crate | Responsabilité | Dépendances internes |
| --- | --- | --- |
| `sci-ir` | Types communs, validation, sérialisation canonique, symboles, treillis, métriques et requêtes sur graphes | — |
| `sci-frontend-py` | CST incrémental, AST, liaisons lexicales, imports, lowering, SSA et dépendances observées | `sci-ir` |
| `sci-norm` | Passes N1–N4, empreintes et témoins des réécritures | `sci-ir` |
| `sci-blast` | Flux d’opcodes, motifs PDG, graines, alignements et analyse des frontières de factorisation | `sci-ir`, `sci-norm` |
| `sci-cost` | Analyse CPU/mémoire, résumés paramétriques et propagation par contexte | `sci-ir` |
| `sci-store` | Cache SQLite, graphe inverse, index inversé BLAST et stockage des générations HNSW | `sci-ir` |
| `sci-ml` | Tokenisation et tenseurs en Rust, inférence CPU via `ort`, encodeurs, modèle pairwise, student coût | `sci-ir` |
| `sci-verify` | Obligations de preuve, Z3, adaptateur LLVM/Alive2 et contre-exemples | `sci-ir`, `sci-norm` |
| `sci-core` | API publique, snapshots, invalidation, orchestration, preuves, décisions et politiques | Toutes les crates ci-dessus |
| `sci-mcp` | Adaptation au protocole MCP, validation des paramètres, annulation et pagination | `sci-core` |
| `sci-cli` | Commandes de scan, comparaison, coût et gate CI, rendu texte/JSON, codes de sortie | `sci-core` |

`ml/` couvre calibration et constitution des corpus, entraînement, distillation et export ONNX. Un paquet de modèle contient le graphe ONNX, le tokenizer, les contrats d’entrées/sorties, les paramètres de calibration, les digests et la provenance des artefacts. Rust charge des artefacts locaux épinglés et validés, avec le fournisseur CPU. Z3 et l’éventuel outil Alive2 sont des dépendances natives derrière des adaptateurs Rust. Leur disponibilité détermine les modes de preuve annoncés. Le serveur exécute l’analyse statique et l’inférence. Les programmes analysés et les benchmarks s’exécutent uniquement dans les bancs de mesure isolés. [Interface Rust `ort`](https://github.com/pykeio/ort), [Z3](https://github.com/Z3Prover/z3), [Alive2](https://github.com/AliveToolkit/alive2).

```mermaid
flowchart LR
    S[Source et snapshot Git] --> F[Frontend tree-sitter / Ruff]
    F --> I[IR commune et connaissances partielles]
    I --> N[Normalisation N1 à N4]
    N --> G1[G1 exact / normalisé]
    G1 --> G2[G2 structure / Code-BLAST]
    G2 --> G3[G3 pairwise / vecteurs]
    G3 --> G4[G4 Z3 / Alive2, niveau N5]
    I --> C[Noyau de coût]
    C --> M[Student ONNX optionnel]
    G4 --> R[Résultat, preuves et décision]
    M --> R
    I <--> D[Cache SQLite adressé par contenu]
    G2 <--> X[Index BLAST / HNSW]
    G3 <--> X
    R <--> D
    R --> A[API Rust, MCP et CLI]
```

Le frontend utilise `tree-sitter` pour les bornes, la CST incrémentale et la récupération après erreur. `ruff_python_parser` fournit l’AST des régions interprétables pour le dialecte Python configuré. Le frontend rapproche les spans par octets et conserve la provenance des régions ambiguës sous forme d’opérations abstraites. La résolution d’un import, d’un builtin, d’un attribut, d’une surcharge ou d’un appel s’appuie sur les justifications disponibles dans le snapshot. Le lowering garde l’identité et les transitions exceptionnelles de `await`, `yield`, `try/finally` et des opérations à dispatch dynamique. [Grammaire Python de Tree-sitter](https://github.com/tree-sitter/tree-sitter-python), [workspace Ruff](https://github.com/astral-sh/ruff/blob/main/Cargo.toml).

Le MVP de phase 1 livre le frontend Python, l’IR, G1, Code-BLAST v1 déterministe en G2, le noyau de coût déterministe v1, le cache incrémental et les interfaces Rust/CLI/MCP, avec abstention pour les capacités absentes. Après le MVP, l’axe A ajoute le pairwise, les embeddings et la vérification avancée. En parallèle, l’axe B ajoute la calibration et la distillation vers le student. Chaque axe consomme les mêmes versions d’IR et les mêmes snapshots et publie ses propres artefacts.

### Snapshots, cache et index

1. Énumérer les entrées analysables selon la configuration. En CI, calculer `git diff --name-status -z --find-renames <base> <cible>` entre les deux snapshots choisis. En local, inclure index Git, arbre de travail et nouveaux fichiers admissibles. Vérifier les digests des fichiers lus, manifestes, stubs, configuration et résumés externes. Prévoir un scan complet au premier passage ou en l’absence de base exploitable. Pour un renommage, invalider ancien et nouveau noms si la résolution en dépend.
2. Mettre à jour les modules touchés, puis leurs unités sémantiques. Enregistrer des arêtes typées vers définitions, imports, résolutions externes, stubs, résumés d’effets et contrats de coût. Propager sur le graphe inverse jusqu’au point fixe par composante fortement connexe. Comparer les digests d’interface et de résumés exportés pour arrêter la propagation fine. Les dépendances opaques portent un jeton de portée (module, package ou environnement) invalidé en cas de changement compatible. Les suppressions invalident aussi les entrées qui dépendaient d’une résolution absente ou devenue ambiguë.
3. Adresser chaque résultat par `BLAKE3(encodage_canonique(domaine, identité_sémantique_unité, hash_code, hash_deps_transitives, hash_config, versions_frontend_ir_normaliseur_modèle_vérificateur, hash_hypothèses, profil_sémantique, paramètres_de_l’étape))`. Distinguer les étapes par domaine et inclure uniquement les versions pertinentes, ou une sentinelle explicite. Calculer `hash_deps_transitives` sur le graphe condensé avec membres, arêtes et résumés triés. Pour une paire, inclure les deux clés, la correspondance des entrées/sorties et les bornes de preuve. Pour une recherche ou une E-value, inclure la génération de corpus, la configuration d’index et le digest de calibration. Le coût inclut le contexte d’appel, le catalogue de contrats et le profil de mesure, dont le matériel pour les estimations calibrées. La décision inclut seuils et exemptions via le digest de politique.
4. SQLite conserve blobs et métadonnées par digest, références du snapshot, dépendances inverses et postings BLAST. Construire HNSW comme artefact immuable par génération, avec ordre d’insertion fixe et graine versionnée, et vérifier son digest avant de publier sa référence. Publier atomiquement les références et la génération dans une transaction SQLite. Les lecteurs épinglent la génération jusqu’à fin de requête. En cas d’échec, la dernière génération complète reste lisible et la génération incomplète peut être reprise ou reconstruite. Les résultats d’annulation et les arrêts au plafond de temps mural sont signalés comme partiels et écartés du cache des résultats complets.

### Interfaces et budgets

Les interfaces partagent `scan(snapshot)`, `compare_chunks(snapshot, A, B)`, `find_duplicates(snapshot, scope)`, `estimate_cost(snapshot, chunk, context)` et `check_gate(snapshot, policy)`. Un fragment est référencé par snapshot, fichier et plage d’octets, puis résolu en instructions IR avec diagnostics de couverture. Les réponses exposent versions, spans, hypothèses, qualité de résolution, résultat, état de complétude, preuves éventuelles et décision de politique. Le CLI renvoie `0` pour succès (`PASS` ou `WARN`), `1` pour `FAIL` et `2` pour erreur d’exécution. Le MCP expose la même décision sous forme de données structurées.

Le VPS cible dispose de 4 vCPU et d’environ 5,6 Go de RAM libres. Le plafond RSS initial proposé pour le service est de 4 Gio, dont 1,25 Gio pour la résidence et le travail ONNX, 0,75 Gio pour SQLite et les pages d’index, 0,75 Gio pour les analyses, 0,75 Gio pour le vérificateur et 0,5 Gio pour le reste. Limiter à quatre workers CPU au total en comptant les threads natifs, avec au plus une inférence et une vérification lourde simultanées si les crédits CPU/RAM le permettent. Exécuter scans longs et reconstruction d’index en tâches paginées, évincer les modèles inactifs et limiter le top-k. Mesurer RSS crête, cache froid/chaud et latence p95 sur des dépôts Python représentatifs avant d’activer les modèles en ligne. L’entraînement et la distillation utilisent ponctuellement une RTX 3090/4090 louée via API, avec une enveloppe GPU de 10–30 € par campagne.

## 2. Contrat de l’IR commune

### Types Rust

Les identifiants catégoriels ci-dessous sont présentés sous forme d’alias. L’implémentation peut les envelopper dans des newtypes à représentation JSON identique. Un `Id` est un `u32` local à sa table, dans le module pour `FileId` et `FnId`, dans la fonction pour les autres tables. Un `SymbolId` est un identifiant opaque de 256 bits sérialisé en hexadécimal minuscule.

```rust
type Id = u32;
type FileId = Id;
type FnId = Id;
type InstId = Id;
type BlockId = Id;
type ValueId = Id;
type ExprId = Id;
type ConstraintId = Id;
type AssumptionId = Id;
type DepId = Id;
type SymbolId = String;

enum Language { Python, TypeScript, C, Cpp, Rust }
struct Span { file: FileId, start: u64, end: u64 }
struct SourceFile { id: FileId, path: String, digest: String }
struct ModuleIr {
    schema_version: u32,
    language: Language,
    files: Vec<SourceFile>,
    functions: Vec<FunctionIr>,
}
struct FunctionIr {
    id: FnId,
    span: Span,
    entry: BlockId,
    params: Vec<ValueId>,
    values: Vec<Value>,
    blocks: Vec<Block>,
    cfg: Vec<CfgEdge>,
    dfg: Vec<DfgEdge>,
    pdg: Vec<PdgEdge>,
    expressions: Vec<SymbolicExpr>,
    constraints: Vec<Constraint>,
    aliases: Vec<Alias>,
    assumptions: Vec<Assumption>,
    unknowns: Vec<UnknownOrigin>,
    calls: Vec<CallSite>,
    external_deps: Vec<ExternalDep>,
}

struct Block { id: BlockId, insts: Vec<Instruction> }
struct Instruction {
    id: InstId,
    opcode: String,
    args: Vec<ValueId>,
    results: Vec<ValueId>,
    phi_inputs: Vec<PhiInput>,
    effects: EffectMask,
    mutations: Vec<Mutation>,
    raises: Knowledge<TypeSet>,
    allocation: Option<Allocation>,
    span: Span,
}
struct PhiInput { cfg_edge: Id, value: ValueId }
enum FlowKind { Normal, True, False, Exception, Finally, Resume, Return, Raise, Yield }
struct CfgEdge {
    id: Id, from: BlockId, to: Option<BlockId>, kind: FlowKind,
    guard: Option<ConstraintId>,
}
struct DfgEdge { value: ValueId, user: InstId, operand: u32, via: Option<Id> }
enum Dependence { Data, Control, Memory, Effect, Exception }
struct PdgEdge { from: InstId, to: InstId, kind: Dependence }

struct Value {
    id: ValueId,
    declared_types: Option<TypeSet>,
    types: Knowledge<TypeSet>,
    range: Knowledge<ValueRange>,
    expr: Knowledge<ExprId>,
}
struct TypeSet { atoms: Vec<String>, open: bool }
struct ValueRange {
    repr: String,
    lower: Option<String>, upper: Option<String>, finite: bool,
    may_nan: bool, may_neg_inf: bool, may_pos_inf: bool, may_neg_zero: bool,
}
struct SymbolicExpr {
    id: ExprId, op: String, args: Vec<ExprId>, value: Option<ValueId>,
    literal: Option<String>, symbol: Option<SymbolId>,
}
struct Constraint { id: ConstraintId, predicate: ExprId }
enum AliasKind { Must, May, Disjoint }
struct Alias { left: ValueId, right: ValueId, fact: Knowledge<AliasKind> }
struct Mutation { target: ValueId, before: ValueId, after: ValueId, guard: Option<ConstraintId> }
struct EffectMask { must: u32, may: u32 }
struct Allocation {
    object: ValueId, size_bytes: Knowledge<ExprId>, escapes: Knowledge<bool>,
}
enum AssumptionKind { Type, Range, Dispatch, NoAlias, Purity, Environment, Bound }
struct Assumption { id: AssumptionId, kind: AssumptionKind, predicate: ConstraintId, span: Span }

enum Knowledge<T> {
    Exact(T),
    Approx(T),
    Conditional(T, Vec<Assumption>),
    Unknown(UnknownOrigin),
}
enum OriginKind { DynamicCall, ExternalModule, DynamicAttribute, Eval, PartialParse, Join, Widening }
struct UnknownOrigin {
    id: SymbolId, kind: OriginKind, span: Span, inst: Option<InstId>,
    operands: Vec<ValueId>, results: Vec<ValueId>, dependencies: Vec<DepId>,
    effects: EffectMask, causes: Vec<SymbolId>,
}
struct CallTarget { symbol: String, function: Option<FnId>, external_dep: Option<DepId> }
struct CallSite { inst: InstId, targets: Knowledge<Vec<CallTarget>> }
struct ExternalDep { id: DepId, key: String, digest: Option<String> }
```

- Les spans sont des intervalles `[start, end)` en octets dans le texte UTF-8 décodé de l’entrée identifiée par `SourceFile.digest` (digest des octets lus). Pour une source dans un autre encodage, le frontend garde une table de correspondance avec les offsets d’origine. Conserver les sauts de ligne. Les chemins sont relatifs à la racine du snapshot. Les offsets d’un bloc synthétique peuvent être égaux. Le frontend conserve le lien originaire quand une réécriture joint plusieurs spans.
- Toute valeur est un paramètre ou a exactement une définition. Les usages ordinaires sont dominés par leur définition. `phi` a une entrée par arête entrante, indexée par `cfg_edge`, et sélectionne sa valeur sur cette arête. Le CFG porte branches, gardes symboliques, exceptions, sorties et reprises. Scinder un bloc après chaque opération qui peut changer de successeur (exception ou suspension comprise) pour préserver le site d’origine et l’état SSA sur chaque arête. `to = null` désigne une sortie du fragment ou de la fonction suivant la vue. `guard = null` signifie absence de condition supplémentaire sur cette arête. Les contraintes de chemin conjoignent ses gardes, et les chemins alternatifs restent séparés ou sont réunis par disjonction.
- Le DFG référence valeurs, utilisateurs et positions d’opérandes (positions des `phi_inputs` pour un `phi`). Le PDG combine dépendances de données, de contrôle, de mémoire, d’effets et d’exceptions, avec arêtes pour les conflits potentiels. Pour les mutations, `before` et `after` sont les versions SSA de l’état mémoire de la région. Une région inconnue reçoit un état mémoire conservateur qui recoupe toute région potentiellement aliasée. Chaque appel indexe son site, ses cibles internes/externes et, le cas échéant, son origine inconnue. Le graphe d’appels du snapshot est l’union des sites après résolution des références de modules. Une liste `Approx` de cibles doit couvrir toutes les cibles possibles dans le modèle, sinon le fait reste `Unknown`.
- `declared_types` conserve la déclaration ou annotation, dont la valeur probante est propre au frontend. `types` porte les types statiquement établis (`Exact`) ou possibles (`Approx` avec couverture justifiée), et `open` autorise des types supplémentaires. `TypeSet.atoms` et `opcode` utilisent des registres versionnés, dont `py.call_opaque`, `py.getattr_opaque`, `mem.state` et des types qualifiés par module. Un opcode inconnu du consommateur rend la capacité concernée indisponible. `ValueRange` représente une enveloppe inclusive des valeurs numériques. Ses bornes sont des chaînes décimales exactes dans la représentation `repr` (`bigint`, `i64`, `f64` par exemple), `null` indique une borne finie non renseignée, `finite = false` exclut toute valeur finie. Les drapeaux préservent les valeurs flottantes particulières. Les expressions symboliques constituent un DAG typé par les opérateurs et valeurs référencés, avec feuilles `value`, `literal` ou `symbol`. Un `Constraint.predicate` doit être booléen dans la sémantique du profil.
- `EffectMask` porte les bits certains et possibles, avec `must & !may == 0`. Les bits 0 à 9 codent respectivement lecture mutable, écriture mutable, I/O, allocation, exception, suspension, non-déterminisme, accès externe, réflexion et divergence possible. Pour une opération opaque, `may` inclut chaque effet permis par son interface et tous les effets connus si elle n’est pas bornée. `raises` porte les types possibles d’exceptions. Une allocation décrit objet, expression de taille et échappement, même si les deux faits restent inconnus.

### Schéma JSON de transport

JSON Schema Draft 2020-12, v1. Tous les champs d’un objet sont présents. Les `Option` sont `null` en l’absence de valeur. L’adaptateur de transport sérialise les variantes `Knowledge` avec `kind`, remplace les hypothèses par leurs identifiants et `UnknownOrigin` par une référence `origin` vers `unknowns`. Les enums unitaires utilisent `snake_case` avec `typescript` pour `TypeScript`. La validation Rust complète le schéma par contrôle des références, de l’unicité, de la dominance, des types d’expressions et des invariants ci-dessus. `nat` est borné au plus grand entier exact interopérable avec JSON/JavaScript.

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "additionalProperties": false,
  "required": ["schema_version", "language", "files", "functions"],
  "properties": {
    "schema_version": {"const": 1},
    "language": {"enum": ["python", "typescript", "c", "cpp", "rust"]},
    "files": {"type": "array", "items": {"$ref": "#/$defs/file"}},
    "functions": {"type": "array", "items": {"$ref": "#/$defs/function"}}
  },
  "$defs": {
    "id": {"type": "integer", "minimum": 0, "maximum": 4294967295},
    "nat": {"type": "integer", "minimum": 0, "maximum": 9007199254740991},
    "symbol": {"type": "string", "pattern": "^[a-f0-9]{64}$"},
    "ids": {"type": "array", "items": {"$ref": "#/$defs/id"}},
    "maybe_id": {"anyOf": [{"$ref": "#/$defs/id"}, {"type": "null"}]},
    "span": {"type": "object", "additionalProperties": false, "required": ["file", "start", "end"], "properties": {"file": {"$ref": "#/$defs/id"}, "start": {"$ref": "#/$defs/nat"}, "end": {"$ref": "#/$defs/nat"}}},
    "file": {"type": "object", "additionalProperties": false, "required": ["id", "path", "digest"], "properties": {"id": {"$ref": "#/$defs/id"}, "path": {"type": "string"}, "digest": {"$ref": "#/$defs/symbol"}}},
    "function": {
      "type": "object", "additionalProperties": false,
      "required": ["id", "span", "entry", "params", "values", "blocks", "cfg", "dfg", "pdg", "expressions", "constraints", "aliases", "assumptions", "unknowns", "calls", "external_deps"],
      "properties": {
        "id": {"$ref": "#/$defs/id"}, "span": {"$ref": "#/$defs/span"}, "entry": {"$ref": "#/$defs/id"}, "params": {"$ref": "#/$defs/ids"},
        "values": {"type": "array", "items": {"$ref": "#/$defs/value"}},
        "blocks": {"type": "array", "items": {"$ref": "#/$defs/block"}},
        "cfg": {"type": "array", "items": {"$ref": "#/$defs/cfg"}},
        "dfg": {"type": "array", "items": {"$ref": "#/$defs/dfg"}},
        "pdg": {"type": "array", "items": {"$ref": "#/$defs/pdg"}},
        "expressions": {"type": "array", "items": {"$ref": "#/$defs/expr"}},
        "constraints": {"type": "array", "items": {"$ref": "#/$defs/constraint"}},
        "aliases": {"type": "array", "items": {"$ref": "#/$defs/alias"}},
        "assumptions": {"type": "array", "items": {"$ref": "#/$defs/assumption"}},
        "unknowns": {"type": "array", "items": {"$ref": "#/$defs/unknown"}},
        "calls": {"type": "array", "items": {"$ref": "#/$defs/call"}},
        "external_deps": {"type": "array", "items": {"$ref": "#/$defs/dep"}}
      }
    },
    "knowledge": {"oneOf": [
      {"type": "object", "additionalProperties": false, "required": ["kind", "value"], "properties": {"kind": {"enum": ["exact", "approx"]}, "value": {}}},
      {"type": "object", "additionalProperties": false, "required": ["kind", "value", "assumptions"], "properties": {"kind": {"const": "conditional"}, "value": {}, "assumptions": {"$ref": "#/$defs/ids", "minItems": 1, "uniqueItems": true}}},
      {"type": "object", "additionalProperties": false, "required": ["kind", "origin"], "properties": {"kind": {"const": "unknown"}, "origin": {"$ref": "#/$defs/symbol"}}}
    ]},
    "types": {"type": "object", "additionalProperties": false, "required": ["atoms", "open"], "properties": {"atoms": {"type": "array", "items": {"type": "string"}, "uniqueItems": true}, "open": {"type": "boolean"}}},
    "range": {
      "type": "object", "additionalProperties": false,
      "required": ["repr", "lower", "upper", "finite", "may_nan", "may_neg_inf", "may_pos_inf", "may_neg_zero"],
      "properties": {"repr": {"type": "string"}, "lower": {"type": ["string", "null"]}, "upper": {"type": ["string", "null"]}, "finite": {"type": "boolean"}, "may_nan": {"type": "boolean"}, "may_neg_inf": {"type": "boolean"}, "may_pos_inf": {"type": "boolean"}, "may_neg_zero": {"type": "boolean"}}
    },
    "k_types": {"allOf": [{"$ref": "#/$defs/knowledge"}, {"properties": {"value": {"$ref": "#/$defs/types"}}}]},
    "k_range": {"allOf": [{"$ref": "#/$defs/knowledge"}, {"properties": {"value": {"$ref": "#/$defs/range"}}}]},
    "k_expr": {"allOf": [{"$ref": "#/$defs/knowledge"}, {"properties": {"value": {"$ref": "#/$defs/id"}}}]},
    "k_bool": {"allOf": [{"$ref": "#/$defs/knowledge"}, {"properties": {"value": {"type": "boolean"}}}]},
    "k_alias": {"allOf": [{"$ref": "#/$defs/knowledge"}, {"properties": {"value": {"enum": ["must", "may", "disjoint"]}}}]},
    "k_targets": {"allOf": [{"$ref": "#/$defs/knowledge"}, {"properties": {"value": {"type": "array", "items": {"$ref": "#/$defs/target"}}}}]},
    "value": {"type": "object", "additionalProperties": false, "required": ["id", "declared_types", "types", "range", "expr"], "properties": {"id": {"$ref": "#/$defs/id"}, "declared_types": {"anyOf": [{"$ref": "#/$defs/types"}, {"type": "null"}]}, "types": {"$ref": "#/$defs/k_types"}, "range": {"$ref": "#/$defs/k_range"}, "expr": {"$ref": "#/$defs/k_expr"}}},
    "block": {"type": "object", "additionalProperties": false, "required": ["id", "insts"], "properties": {"id": {"$ref": "#/$defs/id"}, "insts": {"type": "array", "items": {"$ref": "#/$defs/inst"}}}},
    "inst": {
      "type": "object", "additionalProperties": false,
      "required": ["id", "opcode", "args", "results", "phi_inputs", "effects", "mutations", "raises", "allocation", "span"],
      "properties": {"id": {"$ref": "#/$defs/id"}, "opcode": {"type": "string"}, "args": {"$ref": "#/$defs/ids"}, "results": {"$ref": "#/$defs/ids"}, "phi_inputs": {"type": "array", "items": {"$ref": "#/$defs/phi"}}, "effects": {"$ref": "#/$defs/effects"}, "mutations": {"type": "array", "items": {"$ref": "#/$defs/mutation"}}, "raises": {"$ref": "#/$defs/k_types"}, "allocation": {"anyOf": [{"$ref": "#/$defs/allocation"}, {"type": "null"}]}, "span": {"$ref": "#/$defs/span"}}
    },
    "phi": {"type": "object", "additionalProperties": false, "required": ["cfg_edge", "value"], "properties": {"cfg_edge": {"$ref": "#/$defs/id"}, "value": {"$ref": "#/$defs/id"}}},
    "cfg": {"type": "object", "additionalProperties": false, "required": ["id", "from", "to", "kind", "guard"], "properties": {"id": {"$ref": "#/$defs/id"}, "from": {"$ref": "#/$defs/id"}, "to": {"$ref": "#/$defs/maybe_id"}, "kind": {"enum": ["normal", "true", "false", "exception", "finally", "resume", "return", "raise", "yield"]}, "guard": {"$ref": "#/$defs/maybe_id"}}},
    "dfg": {"type": "object", "additionalProperties": false, "required": ["value", "user", "operand", "via"], "properties": {"value": {"$ref": "#/$defs/id"}, "user": {"$ref": "#/$defs/id"}, "operand": {"$ref": "#/$defs/id"}, "via": {"$ref": "#/$defs/maybe_id"}}},
    "pdg": {"type": "object", "additionalProperties": false, "required": ["from", "to", "kind"], "properties": {"from": {"$ref": "#/$defs/id"}, "to": {"$ref": "#/$defs/id"}, "kind": {"enum": ["data", "control", "memory", "effect", "exception"]}}},
    "expr": {"type": "object", "additionalProperties": false, "required": ["id", "op", "args", "value", "literal", "symbol"], "properties": {"id": {"$ref": "#/$defs/id"}, "op": {"type": "string"}, "args": {"$ref": "#/$defs/ids"}, "value": {"$ref": "#/$defs/maybe_id"}, "literal": {"type": ["string", "null"]}, "symbol": {"anyOf": [{"$ref": "#/$defs/symbol"}, {"type": "null"}]}}},
    "constraint": {"type": "object", "additionalProperties": false, "required": ["id", "predicate"], "properties": {"id": {"$ref": "#/$defs/id"}, "predicate": {"$ref": "#/$defs/id"}}},
    "alias": {"type": "object", "additionalProperties": false, "required": ["left", "right", "fact"], "properties": {"left": {"$ref": "#/$defs/id"}, "right": {"$ref": "#/$defs/id"}, "fact": {"$ref": "#/$defs/k_alias"}}},
    "effects": {"type": "object", "additionalProperties": false, "required": ["must", "may"], "properties": {"must": {"type": "integer", "minimum": 0, "maximum": 1023}, "may": {"type": "integer", "minimum": 0, "maximum": 1023}}},
    "mutation": {"type": "object", "additionalProperties": false, "required": ["target", "before", "after", "guard"], "properties": {"target": {"$ref": "#/$defs/id"}, "before": {"$ref": "#/$defs/id"}, "after": {"$ref": "#/$defs/id"}, "guard": {"$ref": "#/$defs/maybe_id"}}},
    "allocation": {"type": "object", "additionalProperties": false, "required": ["object", "size_bytes", "escapes"], "properties": {"object": {"$ref": "#/$defs/id"}, "size_bytes": {"$ref": "#/$defs/k_expr"}, "escapes": {"$ref": "#/$defs/k_bool"}}},
    "assumption": {"type": "object", "additionalProperties": false, "required": ["id", "kind", "predicate", "span"], "properties": {"id": {"$ref": "#/$defs/id"}, "kind": {"enum": ["type", "range", "dispatch", "no_alias", "purity", "environment", "bound"]}, "predicate": {"$ref": "#/$defs/id"}, "span": {"$ref": "#/$defs/span"}}},
    "unknown": {
      "type": "object", "additionalProperties": false,
      "required": ["id", "kind", "span", "inst", "operands", "results", "dependencies", "effects", "causes"],
      "properties": {"id": {"$ref": "#/$defs/symbol"}, "kind": {"enum": ["dynamic_call", "external_module", "dynamic_attribute", "eval", "partial_parse", "join", "widening"]}, "span": {"$ref": "#/$defs/span"}, "inst": {"$ref": "#/$defs/maybe_id"}, "operands": {"$ref": "#/$defs/ids"}, "results": {"$ref": "#/$defs/ids"}, "dependencies": {"$ref": "#/$defs/ids"}, "effects": {"$ref": "#/$defs/effects"}, "causes": {"type": "array", "items": {"$ref": "#/$defs/symbol"}, "uniqueItems": true}}
    },
    "target": {"type": "object", "additionalProperties": false, "required": ["symbol", "function", "external_dep"], "properties": {"symbol": {"type": "string"}, "function": {"$ref": "#/$defs/maybe_id"}, "external_dep": {"$ref": "#/$defs/maybe_id"}}},
    "call": {"type": "object", "additionalProperties": false, "required": ["inst", "targets"], "properties": {"inst": {"$ref": "#/$defs/id"}, "targets": {"$ref": "#/$defs/k_targets"}}},
    "dep": {"type": "object", "additionalProperties": false, "required": ["id", "key", "digest"], "properties": {"id": {"$ref": "#/$defs/id"}, "key": {"type": "string"}, "digest": {"anyOf": [{"$ref": "#/$defs/symbol"}, {"type": "null"}]}}}
  }
}
```

### Treillis, identité et métriques

Pour chaque domaine `T`, l’ordre d’information est l’inclusion inverse des ensembles de comportements permis par le fait. La jointure de flux élargit l’ensemble vers la plus petite enveloppe représentable. `Exact` exprime un fait exact dans son domaine, `Approx` une surapproximation sûre, `Conditional` un fait valide sous la conjonction satisfiable de ses hypothèses, et `Unknown` l’absence de borne exploitable. Hors de sa garde, un fait conditionnel autorise toute valeur du domaine. Les chemins infaisables sont le fond par inclusion d’états et sont traités à part. Sur l’information, `Unknown` est le minimum sémantique, avec des provenances différentes conservées même quand leur concrétisation est identique. La jointure conserve `Exact` si les faits exacts coïncident et `Conditional` si les alternatives justifient le même fait sous une garde commune. Elle produit sinon une union conservatrice (`Approx`) ou `Unknown`. Par exemple, on peut réunir les intervalles via leur enveloppe et conserver des types ouverts, avec un nœud `phi` qui garde les alternatives originales. En boucle ou dans une SCC d’appels, l’élargissement borné arrête la croissance des domaines tout en conservant les origines.

`SymbolId` identifie une occurrence opaque dans une unité du snapshot. Il dérive d’un digest canonique du domaine, de l’identité d’unité, de l’ancre syntaxique, du rôle du résultat et du rang de l’occurrence. Le validateur compare le tuple d’origine conservé par le producteur lorsqu’un ID existe déjà et rejette une collision. Deux appels `f(x)` opaques en deux sites distincts reçoivent deux symboles, même avec les mêmes arguments. Deux usages de la même valeur SSA gardent le même symbole. Un site exécuté plusieurs fois représente plusieurs évaluations, distinguées par le contexte d’exécution et la version d’état dans le modèle de preuve. Les jointures et élargissements peuvent créer un identifiant dérivé dont `causes` référence tous les parents et dont les `phi` conservent les arêtes. Les index de recherche peuvent employer une classe générique d’opacité. L’IR, les témoins et les preuves gardent les identités individuelles.

Calculer `ResolutionMetrics` en compteurs entiers par fragment, par fonction et par codebase. Pour chaque famille de faits ci-dessous, conserver `applicable`, `evaluated`, `exact`, `approx`, `conditional`, `unknown` et `usable` pour la capacité concernée. La somme des quatre états égale `evaluated`. Calculer `exact_rate = exact / applicable`, `usable_rate = usable / applicable` et `coverage = evaluated / applicable`. Publier le même décompte sur la tranche arrière des sorties et des effets observés.

| Famille | Dénominateur et ventilation |
| --- | --- |
| Dispatch | Sites d’appels. Ventiler aussi cibles monomorphes, ensembles connus et sites opaques. |
| Types et intervalles | Valeurs SSA pour les types, valeurs potentiellement numériques pour les intervalles. |
| Alias | Paires requises par la vérification ou la passe, avec couverture de la liste évaluée. |
| Effets et exceptions | Instructions. Compter aussi celles dont le masque conservateur maximal empêche une transformation. |
| Syntaxe et couverture | Instructions abstraites et plages non abaissées, en nombre et en octets, pour signaler les zones récupérées. |

Pour la codebase, sommer les compteurs d’unités disjointes avant de diviser et agréger séparément les octets source uniques. Sérialiser un ratio à dénominateur nul comme `null`. Publier la version de la métrique et les budgets. Le vérificateur décide sur la fermeture des obligations de preuve et leurs dépendances effectives. Un taux global élevé ne décharge aucune obligation.

### Lowering LLVM

L’IR abstraite est la représentation de référence pour Python et TypeScript. Abaisser vers LLVM uniquement des régions dont la sémantique est couverte par un contrat de lowering comprenant types/représentations, dispatch, alias, effets, exceptions, terminaison pertinente, entiers, flottants et observables aux frontières. Une spécialisation conditionnelle exporte chaque précondition et sa portée. Un appel opaque reste une opération abstraite avec ses entrées, sorties, dépendances et états mémoire. Les futurs frontends C/C++/Rust peuvent produire une projection LLVM plus large sous leur profil de compilation, qui explicite notamment UB, `poison`, flags de flottants et cible. Un résultat sur LLVM remonte vers l’IR commune seulement si les hypothèses de cette projection ont été établies ou déclarées.

## 3. Normalisation progressive et cascade de gates

Le profil sémantique fixe le dialecte et les observables de la comparaison. Pour Python, inclure valeurs retournées, liens d’alias entre sorties et entrées, mutations visibles, exceptions et ordre des effets, sorties anticipées, séquence des suspensions et terminaison lorsqu’elle est observable. Le profil de preuve doit spécifier comment il traite les observations liées à la réflexion, à l’identité, à l’introspection et à l’environnement d’exécution. La comparaison d’un fragment explicite son interface et les hypothèses sur les états d’entrée.

| Niveau | Transformation ou comparaison | Condition d’emploi comme preuve |
| --- | --- | --- |
| N1 | Flux lexical canonique, trivia hors sémantique, alpha-renommage par portée et liaison. Conserver chaînes/documentation observables, indentation et noms publics. | Renommage valide uniquement si la liaison et l’observation des noms, notamment `locals()` ou `eval`, sont couvertes. Un fingerprint peut être construit pour la recherche même en l’absence de cette justification. |
| N2 | Numérotation canonique SSA, CFG/DFG et frontières, signatures des dépendances de mémoire et de contrôle. | Tout changement d’ordre requiert indépendance démontrée et préservation de l’ordre des observables. L’égalité d’empreintes déclenche une comparaison canonique et le contrôle du contexte. |
| N3 | Propagation de constantes et d’intervalles, simplifications algébriques, suppression de branches infaisables et valeurs mortes. | Vérifier types, dispatch, alias, effets, ordre d’évaluation, divergence, exceptions, débordements, NaN, arrondis et zéros signés selon la règle. Par exemple, `x * 0 → 0` demande de justifier le type, l’évaluation de `x` et la sémantique de la multiplication. |
| N4 | Forme symbolique normalisée, spécialisation par type, domaine de valeurs ou cible d’appel sous `Assumption` explicite. | Chaque précondition est enregistrée, propagée et testée pour satisfiabilité. Les branches hors hypothèses restent dans l’IR commune. |
| N5 | Comparaison formelle des ensembles de comportements observables de deux fragments appariés. | Deux inclusions pour l’équivalence, avec modèle fidèle et domaine de preuve explicite. |

Une réécriture conserve l’ordre et les opérations si un effet, une exception ou un comportement numérique pertinent reste possible. Chaque passe enregistre identifiant de règle, version, spans, substitutions et faits ayant déchargé ses gardes. L’encodage canonique trie les ensembles et les parcours, définit les départages et conserve l’ordre des listes sémantiques. Les empreintes de recherche et les témoins de preuve ont des domaines distincts. Pour un snapshot et des artefacts épinglés, les passes et le parcours de gate utilisent l’ordre stable des candidats et des budgets logiques déterministes. Les limites de temps mural servent d’arrêt de service et renvoient un résultat partiel. Un score ML dépend du backend et de l’artefact de calibration épinglés, avec quantification et départage figés pour une politique qui l’exploite.

| Gate | Action et résultat |
| --- | --- |
| G1 Exact/Normalisé | Recherche par digest de contenu et signatures N1–N4, puis test d’égalité canonique et validation des témoins, interfaces, profils et dépendances. Une normalisation justifiée peut clore la comparaison avec preuve. |
| G2 Structurel et Code-BLAST | Génère candidats, bornes source, alignements et contraintes de factorisation. Les scores structurels ordonnent les candidats. |
| G3 Pairwise/Vecteur | Recherche top-k sémantique pour augmenter le rappel, calcule au besoin les descripteurs de structure des candidats ainsi ajoutés, puis évalue les candidats et les paires arbitraires. Conserve les mesures de couverture. |
| G4 Z3/Alive2 | Vérifie les paires restantes éligibles dans un budget borné, ou une paire explicitement demandée. Utilise Z3 en comparant `A ⊆ B` et `B ⊆ A`, y compris définissabilité et traces d’effets. Pour deux relations déterministes et totales dans le domaine, la recherche d’un témoin de divergence s’écrit `SAT(pre ∧ obs_A ≠ obs_B)`. Une réfutation requiert un témoin concret valide pour le modèle source. Dans le sous-ensemble LLVM, Alive2 vérifie le raffinement dans chaque direction. Un succès borné donne une preuve conditionnelle sur un domaine satisfiable explicitement couvert par ces bornes, ou une preuve complète si la totalité du domaine est couverte. Timeout, opération non encodée ou absence de couverture entraînent l’abstention. |

Les portes manquantes et l’épuisement du budget sont annoncés avec la couverture. G1 peut terminer avant G4 avec un certificat. `sci-verify` produit une portée, le profil et les hypothèses, les digests d’IR, versions du vérificateur et des règles, bornes et obligations déchargées, avec témoin en cas de différence. Les deux sens d’Alive2 sont nécessaires car le résultat natif est un raffinement d’IR LLVM. [Alive2, PLDI 2021](https://users.cs.utah.edu/~regehr/alive2-pldi21.pdf).

La décision `PASS` / `WARN` / `FAIL` relève de la politique. Les scores de G2/G3 et les signaux coût déclenchent au plus `WARN` par défaut. Une duplication peut bloquer sur preuve G1/G4 applicable au domaine du gate, ou sur autorisation explicite via seuil configuré couvrant type de signal, version d’artefact, couverture minimale et périmètre. Une preuve conditionnelle n’entre dans la règle fondée sur la preuve que si la politique accepte ses hypothèses et que le contexte du gate les satisfait. L’insuffisance d’information est observable et donne `WARN` si elle concerne une vérification requise ou un résultat incomplet. Les exemptions versionnées lient règle, portée et empreinte sémantique, avec motif et échéance. Elles modifient la décision de politique, et la réponse conserve l’analyse brute et l’exemption appliquée.

## 4. Code-BLAST et modèle pairwise

### Double indexation et alignement local

Pour chaque fonction, indexer les opérations et positions afin qu’un fragment puisse être adressé par plage, même sans limite prédécoupée. Les chunks explicitement enregistrés ont les mêmes représentations, des postings dédupliqués par coordonnées de fonction et une correspondance vers le code source.

1. **Séquence canonique.** Encoder opcode, classe d’opérandes, profondeur de bloc et bornes de blocs, avec correspondance ordinal → `InstId` → plage source. Utiliser des ancres stables ordonnées sur la séquence. La profondeur et les transitions empêchent de confondre des structures de contrôle différentes.
2. **Motifs PDG.** Étiqueter les nœuds par classe d’opcode, types et effets, puis appliquer un ou deux tours de Weisfeiler–Lehman sur les multiensembles triés d’étiquettes voisines, avec sens et type des arêtes. Exclure les positions des labels. Sans modification du PDG, le motif est invariant au réordonnancement des instructions indépendantes. Les hashes servent de candidats, avec vérification de correspondance des motifs avant emploi structurel. [Weisfeiler–Lehman Graph Kernels](https://jmlr.org/papers/v12/shervashidze11a.html).
3. **Seeding.** Projeter des *spaced k-mers* avec des masques versionnés et extraire des minimizers à départage déterministe. Interroger les postings d’opcodes et de motifs et regrouper les hits par fonction et diagonale avec tolérance aux gaps. Un filtre DUST adapté aux triplets d’opcodes limite les séquences répétitives. Le filtre IDF `ln((1 + nb_fonctions)/(1 + df)) + 1` limite l’effet du boilerplate fréquent. Appliquer le filtrage aux graines, puis autoriser l’extension au travers de ces régions. En intra-fonction écarter la diagonale d’identité et comparer les occurrences dédupliquées, y compris si deux régions se chevauchent. Conserver le chevauchement pour le diagnostic de factorisation.
4. **Code-BLOSUM.** Aligner des clones OSS licenciés et des refactorisations vérifiées, stratifier par langage et mode d’IR, et pondérer par famille de clones pour réduire la répétition. Estimer les fréquences conjointes symétrisées `q(a,b)` de substitutions alignées et le bruit de fond `p(a)p(b)` des symboles ou motifs, avec lissage documenté. Utiliser `round(scale × log₂(q(a,b)/(p(a)p(b))))`, vérifier le score moyen négatif sous le bruit de fond, et calibrer les pénalités d’ouverture et d’extension de gap sur validation hors dépôt. Versionner matrice, alphabet, lissage et pénalités ensemble.
5. **Extension gap-aware.** Étendre à gauche et à droite des seeds avec X-drop, puis appliquer Smith–Waterman local à gaps affines dans les bandes d’intérêt. Arrêter après chute de score, frontière réelle de fragment ou épuisement du budget de cellules. Utiliser des bandes extensibles, des points de reprise et une reconstruction du chemin d’alignement pour borner la mémoire. L’alignement livre les ordinals début inclus/fin excl, les correspondances et gaps, ainsi que les spans source et les sous-régions traversées. Les bornes exactes de l’alignement retenu proviennent du traceback, y compris à l’intérieur d’une même fonction. La longueur n’a pas de plafond sémantique prédéfini. En cas de coupe par budget, étiqueter la région comme tronquée et exposer la couverture. La recherche par graines et bandes conserve un rappel empirique.
6. **Significativité.** Pour un score brut `S`, estimer `E = K × m_eff × n_eff × exp(-λ × S)` si le modèle convient. `m_eff` et `n_eff` représentent la taille effective parcourue de la requête et de l’espace de recherche, y compris les comparaisons intra-fonction et les masques de graines. Estimer `K, λ` avec des négatifs du même pipeline, en tenant compte des gaps, des régions répétées et de la composition. Contrôler la qualité de l’ajustement hors échantillon et recalibrer par dépôt ou par strate lorsque les données suffisent. En cas d’écart, utiliser le nombre attendu de hits sous un nul empirique (par exemple des négatifs appariés en longueur et en composition, avec permutations par blocs). Rendre l’E-value indisponible si le nul manque de support, en particulier en queue. L’E-value est un nombre attendu de hits fortuits dans l’espace déclaré. [Statistiques d’alignement local, NCBI](https://www.ncbi.nlm.nih.gov/BLAST/tutorial/Altschul-1.html).
7. **Factorisabilité.** Extraire `live_in` des définitions externes au chunk, `live_out` des définitions utilisées après le chunk, `effect_mask`, contraintes d’alias et vecteur d’entrées/sorties du CFG, y compris `return`, `yield`, `raise`, reprise et sorties multiples. Évaluer une correspondance typée des frontières, l’ordre des effets et la possibilité d’extraire une région à entrée unique. Proposer `score = 100 × (0,30 × compat_in + 0,25 × compat_out + 0,25 × compat_effets + 0,20 × compat_cfg)` sur composantes dans `[0,1]`, avec détails et version de politique. Marquer extraction automatique inéligible en cas de chevauchement, de sortie incompatible, de dépendance opaque sur la frontière ou d’effet non préservé. Produire un score absent si une composante ne peut pas être évaluée. La validation d’un refactoring exige les preuves applicables à la nouvelle interface.

### Comparaison arbitraire et statut

`compare_chunks(A, B)` travaille aussi sans hit d’index et sur des fragments hors d’une base de clones préindexée. Pour les entrées courtes, un cross-encoder léger reçoit les deux flux de tokens, leurs positions et les features de diff IR (alignement, motifs, effets, frontières, qualité de résolution). Pour les fragments longs, encoder par fenêtres chevauchantes sur blocs ou régions, puis appliquer une late interaction token/région avec appariement et réduction symétriques tenant compte de la couverture et des fenêtres sans correspondance. Les fenêtres parcourent toute la longueur si le budget le permet. Exposer les plafonds et la couverture par fragment. Fixer l’ordre canonique de la paire, les départages, les règles de pooling et les règles de fusion par version. Fournir un masque de disponibilité par modalité (source, IR, PDG, alignement, vecteurs) et un masque d’inconnues par token/feature, distinct du padding. Entraîner aussi sur des entrées masquées et des négatifs difficiles (boilerplate, structure identique avec effets différents), avec séparation par dépôt et famille de clones, puis calibrer sur des données séparées selon longueur et couverture.

Pour le rappel Type-4, évaluer `CodeRankEmbed` comme bi-encodeur source exporté hors ligne et validé en ONNX CPU. Encoder fonctions entières lorsque la fenêtre le permet, régions et fenêtres chevauchantes à plusieurs échelles. HNSW fournit des candidats vecteurs. Fusionner leurs rangs avec l’index BLAST par somme de rangs réciproques pondérée et départages stables, puis réévaluer les paires avec le modèle pairwise. Exporter le tokenizer et valider sa parité avec Rust. [Fiche CodeRankEmbed](https://huggingface.co/nomic-ai/CodeRankEmbed).

Le résultat comporte `similarity_pct` (score calibré dans `[0,100]` lorsqu’un scorer est applicable, `null` sinon), `is_duplicate` (booléen) et exactement un statut. Conserver à part E-value, preuves, seuil, couverture, motifs d’abstention et score de factorisabilité. Les probabilités de proximité et les preuves peuvent coexister, par exemple un score élevé pour deux fragments dont une différence de comportement est démontrée.

| Statut | Critère | `is_duplicate` |
| --- | --- | --- |
| `PROVEN_EQUIVALENT` | Certificat G1 ou double inclusion G4 dans tout le domaine demandé, sans hypothèse de spécialisation supplémentaire. | `true` |
| `PROVEN_CONDITIONAL` | Équivalence démontrée sous hypothèses satisfiables explicites et sous bornes si nécessaire. | `true` si le contexte de comparaison satisfait ces conditions |
| `PROBABLE` | Couverture suffisante et score pairwise calibré au seuil configuré de duplication ou au-dessus. | `true` |
| `PROVEN_DIFFERENT` | Contre-exemple concret et valide dans le domaine demandé, signalant un observable divergent. | `false` |
| `INSUFFICIENT_INFO` | Pas de conclusion démontrée et signal sous le seuil, indisponible, hors calibration ou insuffisamment couvert. | `false` |

Donner priorité à la preuve ou au contre-exemple valide dans le domaine demandé, puis à l’équivalence établie sur un sous-domaine explicite, puis au résultat probabiliste. Si un contre-exemple réfute le domaine entier mais qu’un sous-domaine est équivalent, renvoyer `PROVEN_DIFFERENT` avec la preuve conditionnelle secondaire. Une divergence entre deux résultats formels dans le même domaine est une erreur de vérification à diagnostiquer. `is_duplicate` et le gate suivent des seuils et responsabilités distincts. Une règle de gate peut exploiter un score probabiliste uniquement sur configuration explicite.

## 5. Noyau de coût déterministe imbriqué et distillation

### Coût intrinsèque, amplification et mémoire

`sci-cost` construit un arbre de régions de boucles à partir des en-têtes dominants, des arêtes de retour et des informations d’induction. Chaque contexte d’appel transporte le nombre de visites par région, les substitutions formel → réel, les formes et tailles des entrées, la durée de vie des régions mémoire et les hypothèses. Les boucles irréductibles et les récursions sans récurrence justifiée gardent une borne inconnue. Calculer les résumés d’appels au point fixe sur les SCC avec élargissement borné.

- **Intrinsèque.** Pour une visite de l’opération ou du site d’appel, décrire CPU, volume alloué, taille retenue et mémoire supplémentaire instantanée par expressions paramétriques et intervalles étiquetés. Les paramètres incluent `N` et d’autres tailles indépendantes, dimensions, dtype, sélectivité, taille de tuple ou de ligne, état cache et profil d’implémentation. Distinguer estimations calibrées (temps CPU en secondes, octets) et classes asymptotiques (dont `O(1)`, `O(log N)`, `O(N)`, `O(N log N)`, `O(N²)`, multivarié ou `UNKNOWN`).
- **Amplifié.** Pour des tailles stables, multiplier le CPU intrinsèque par le produit des nombres de visites des boucles dominantes et par la multiplicité interprocédurale. Pour des bornes dépendantes des indices, conserver des sommes imbriquées, par exemple `Σ_i Σ_{j<i} C(i,j)`. Pour des branches exclusives, prendre un maximum pour le pire cas, ou une espérance uniquement si les poids de branches sont justifiés. Additionner les volumes alloués cumulés et suivre séparément le maximum mémoire vivante le long des chemins. Le pic peut croître avec le nesting si les allocations persistent entre itérations, sont mises en cache ou s’échappent. Une allocation temporaire libérée à chaque visite compte dans le volume cumulé et contribue au pic par sa taille vivante à la visite correspondante. Propager ce calcul à travers la pile d’appels en ajoutant mémoire vivante de l’appelant et pic supplémentaire du callee, avec déduplication des régions partagées. Une concurrence explicite réclame son propre contrat de recouvrement.
- **Catalogue versionné.** Indexer les contrats par cible résolue, versions, mode d’exécution et prédicats d’entrée. Couvrir d’abord stdlib (`x in list`, `re.compile`, sérialisation JSON, opérations de copie), puis `NumPy` (formes, dtype, strides, BLAS), `Polars` (plan paresseux ou eager), `Pandas` (copies, concaténations et index), ORM (allers-retours/N+1, matérialisation, pushdown) et JSON externe (taille encodée/objets). Distinguer CPU local, temps d’attente I/O et coût externe. Les contrats composent coût, effets, allocations, incertitude et conditions de validité. Pour des cibles mixtes, composer des enveloppes conservatrices. Une cible opaque sans borne exploitable est propagée dans les dimensions qu’elle affecte.

Les diagnostics citent le site intrinsèque et le chemin d’amplification. Une recherche `x in list` répétée `N` fois sur une liste de taille `M` donne un pire cas dépendant de `N × M` sous un contrat de comparaison adéquat. Un `re.compile` en boucle peut amortir une compilation réelle selon le cache et le motif. Une copie de tableau chaque itération peut produire un volume cumulé élevé, même si le pic est constant en nombre d’itérations. Tester l’échappement, les alias, la matérialisation par l’API appelée et les gardes de chemin avant d’émettre chaque signal.

### Écart d’optimalité

L’`optimality_gap` mesure le gain par rapport à une transformation candidate équivalente et applicable dans un domaine précis. Pour une dimension à coût comparable, stocker le rapport `avant/après`, le domaine, la métrique, la famille de transformation, l’intervalle d’incertitude et le type de justification. Publier séparément le rapport CPU et mémoire crête, avec les compromis observés. Si un coût de référence vaut zéro ou si le candidat ou la mesure sont indisponibles, rendre le rapport `UNKNOWN`. Un résultat `aucun_gain_établi` est distinct d’un écart mesuré. Les résultats dynamiques caractérisent le domaine matériel/logiciel mesuré, et les prédictions du student sont identifiées comme telles.

Les transformations candidates comprennent le déplacement d’une compilation invariante sous preuve d’invariance et de préservation de ses exceptions, une table de hachage sous contrats de hash, d’égalité et de stabilité, l’accumulation suivie d’un `join` de chaînes ou d’un `concat` de DataFrames unique, la fusion d’opérations et le report d’une matérialisation. Vérifier les sorties, mutations, vues, dtype, ordre et sémantique numérique pertinents. `np.matmul` peut avoir un coût absolu élevé sous une implémentation justifiée et un domaine donné. Un diagnostic d’anti-pattern requiert une alternative applicable, par exemple la vectorisation démontrée d’une boucle scalaire, ou une meilleure classe asymptotique à observables égales. L’optimalité absolue requiert une borne indépendante sur toutes les alternatives admissibles.

### Teacher → student

1. **Teacher déterministe.** Exporter pour chaque fragment l’IR, les résumés intrinsèques, le contexte d’amplification, les expressions de coût pour chaque dimension, les hypothèses, les origines opaques et les indices de résolution. Le teacher émet des labels par dimension quand le domaine le permet, et des masques d’indisponibilité dans les autres cas.
2. **Calibration dynamique isolée.** Exécuter uniquement dans le pipeline hors ligne, sous isolation par processus/conteneur, réseau désactivé, montages non modifiables pour les entrées, quotas CPU/mémoire et durée. Épingler interpréteur, paquets, version de matériel/BLAS, nombre de threads et graines. Par cas, faire un warm-up et des répétitions sur une grille multi-`N` (et plusieurs dimensions lorsque nécessaire), en alternant original/candidat avec entrées identiques. Mesurer CPU, temps mural, allocations avec `memray` et RSS via métrique du processus ou du groupe. Collecter les mesures temporelles sans instrumentation allocateur et profiler la mémoire dans des exécutions distinctes. Ajuster les courbes en distinguant régimes, bruit et limites, avec tailles tenues à part, médiane et intervalles. Marquer explicitement données censurées par timeout ou plafond mémoire. [Memray](https://github.com/bloomberg/memray).
3. **Paires supervisées `(lourd, optimisé)`.** Sélectionner des refactorisations OSS licites et des candidats générés par LLM, puis n’étiqueter comme optimisés que les cas avec équivalence démontrée dans le domaine des mesures et accélération reproductible mesurée, avec seuil et intervalle de confiance versionnés. Rejouer les tests comme contrôle supplémentaire. Journaliser les hypothèses, les preuves, le profil de mesure, les tailles couvertes, le speedup CPU, le delta mémoire et la famille d’anti-pattern. Si le coût est lourd mais qu’aucune transformation validée n’est connue, utiliser les labels de charge disponibles et masquer le label d’écart. Conserver des négatifs contrôlés issus d’implémentations de référence et de transformations sans gain reproductible.
4. **Student ONNX.** Un encodeur léger de tokens/opcodes et de features IR reçoit le chunk, le chemin de nesting (profondeurs, bornes d’itération, paramètres d’appel, formes et durée de vie), le masque de disponibilité par modalité et le masque d’inconnues. Ajouter des têtes de classification distinctes pour temps et mémoire, une régression quantile des coûts amplifiés par dimension, une tête d’écart avec intervalles, et une classification multi-label des familles d’anti-patterns. Masquer les pertes sans label, y compris les mesures censurées si la perte ne les modélise pas. Séparer entraînement, calibration et test par dépôt, famille de refactorisation et générateur. Contrôler classement, erreur par régime, couverture empirique des intervalles et relation précision/abstention. Exporter le modèle, le featurizer versionné, les seuils et la calibration. Vérifier la parité Python/`ort` CPU sur les entrées normales et masquées avant promotion.
5. **Inférence et abstention.** Privilégier un résultat démontré ou borné du noyau et publier la prédiction comme estimation lorsque sa calibration couvre le domaine. Pour chaque dimension, renvoyer `UNKNOWN` si un appel opaque non borné peut dominer le coût, si la couverture est trop faible ou si l’incertitude calibrée dépasse le seuil. Pour établir la dominance potentielle, vérifier si le chemin vers l’appel peut être pris et si sa fréquence ou son coût peut rivaliser avec les contributions bornées dans le domaine d’entrée. Une absence de borne empêche l’exclusion de ce cas. L’IR et les motifs d’abstention restent disponibles pour le diagnostic. Chaque réponse porte la base de coût et le profil, de sorte qu’un changement de versions, de contexte ou de machine invalide le cache concerné.

## Décisions associées

- [ADR-001 — Cœur Rust et chaîne ML hors ligne](adr/ADR-001-rust-core-python-ml.md)
- [ADR-002 — Licence permissive et composition des artefacts](adr/ADR-002-permissive-licensing.md)
- [ADR-003 — IR sémantique et connaissances partielles](adr/ADR-003-semantic-ir-partial-knowledge.md)
- [ADR-004 — Code-BLAST et modèle pairwise](adr/ADR-004-code-blast-and-pairwise.md)
- [ADR-005 — Noyau de coût imbriqué et distillation](adr/ADR-005-nested-cost-kernel-distillation.md)
