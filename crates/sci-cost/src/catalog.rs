//! Versioned parametric summaries and explicit preconditions.

use crate::symbolic::{CostBound, CostUnit, OptimalityGap, SymbolicCost};

pub const COST_CATALOG_VERSION: &str = "sci-cost-catalog/1.1.0";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CatalogDomain {
    Stdlib,
    Numpy,
    Pandas,
    Polars,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum PreconditionKind {
    ResolvedTarget,
    Types,
    ShapeDims,
    MutabilityAliasing,
    LoopInvariance,
    DenseVectorized,
    HashableEquality,
    StableContainer,
    Purity,
    NoSharedMutation,
    IndexOrderDtype,
    BackendModel,
    LazyEagerPlan,
    PreserveOrder,
    NoObservableAlias,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Precondition {
    pub kind: PreconditionKind,
    pub detail: String,
}

impl Precondition {
    pub fn new(kind: PreconditionKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CostSummary {
    pub cpu: SymbolicCost,
    pub cumulative_alloc_bytes: SymbolicCost,
    pub peak_extra_bytes: SymbolicCost,
    pub input_bytes: Option<SymbolicCost>,
    pub output_bytes: Option<SymbolicCost>,
}

impl CostSummary {
    pub fn new(
        cpu: SymbolicCost,
        cumulative_alloc_bytes: SymbolicCost,
        peak_extra_bytes: SymbolicCost,
    ) -> Self {
        Self {
            cpu,
            cumulative_alloc_bytes,
            peak_extra_bytes,
            input_bytes: None,
            output_bytes: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AlternativeContract {
    pub name: String,
    pub summary: CostSummary,
    pub description: String,
    pub preconditions: Vec<Precondition>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogEntry {
    pub id: String,
    pub target: String,
    pub aliases: Vec<String>,
    pub domain: CatalogDomain,
    pub contract_version: String,
    pub summary: CostSummary,
    pub preconditions: Vec<Precondition>,
    pub alternative: Option<AlternativeContract>,
    pub optimality_gap: OptimalityGap,
    pub note: String,
}

impl CatalogEntry {
    pub fn is_optimal_in_class(&self) -> bool {
        self.alternative.is_none() && self.optimality_gap.is_no_proven_gain()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SummaryCatalog {
    version: String,
    entries: Vec<CatalogEntry>,
}

impl Default for SummaryCatalog {
    fn default() -> Self {
        Self::new()
    }
}

fn var(name: &str) -> SymbolicCost {
    SymbolicCost::Variable(name.to_owned())
}

fn cst(value: u64) -> SymbolicCost {
    SymbolicCost::Constant(value)
}

fn mul(parts: Vec<SymbolicCost>) -> SymbolicCost {
    SymbolicCost::mul(parts)
}

fn add(parts: Vec<SymbolicCost>) -> SymbolicCost {
    SymbolicCost::add(parts)
}

fn resolved_target() -> Precondition {
    Precondition::new(
        PreconditionKind::ResolvedTarget,
        "target is resolved to a known stdlib, NumPy, Pandas or Polars operation",
    )
}

fn stable_container() -> Precondition {
    Precondition::new(
        PreconditionKind::StableContainer,
        "container shape and contents stay stable during the operation",
    )
}

fn hashable() -> Precondition {
    Precondition::new(
        PreconditionKind::HashableEquality,
        "elements support total hash and equality with Python semantics",
    )
}

fn shape_known() -> Precondition {
    Precondition::new(
        PreconditionKind::ShapeDims,
        "dense matrix dimensions and dtype are known or parametric",
    )
}

impl SummaryCatalog {
    pub fn new() -> Self {
        let entries = build_entries();
        Self {
            version: COST_CATALOG_VERSION.to_owned(),
            entries,
        }
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn entries(&self) -> &[CatalogEntry] {
        &self.entries
    }

    pub fn lookup(&self, target: &str) -> Option<&CatalogEntry> {
        self.entries.iter().find(|entry| {
            entry.target == target || entry.aliases.iter().any(|alias| alias == target)
        })
    }

    pub fn lookup_method(
        &self,
        method: &str,
        module: Option<&str>,
        receiver_type: Option<&str>,
    ) -> Option<&CatalogEntry> {
        let normalized_module = module.map(normalize_module);
        let normalized_type = receiver_type.map(|value| value.to_ascii_lowercase());
        if let Some(kind) = normalized_type.as_deref() {
            if let Some(entry) = self.lookup(&format!("{kind}.{method}")) {
                return Some(entry);
            }
        }
        match method {
            "iterrows" => self.lookup("pandas.DataFrame.iterrows"),
            "apply"
                if normalized_module.as_deref() == Some("pandas") || receiver_type.is_some() =>
            {
                self.lookup("pandas.DataFrame.apply")
            }
            "concat" if normalized_module.as_deref() == Some("pandas") => {
                self.lookup("pandas.concat")
            }
            "copy"
                if normalized_module.as_deref() == Some("pandas") || normalized_type.is_some() =>
            {
                self.lookup("pandas.DataFrame.copy")
            }
            "collect" => self.lookup("polars.LazyFrame.collect"),
            "lazy" => self.lookup("polars.LazyFrame.lazy"),
            "scan_csv" | "scan_parquet" | "read_csv"
                if normalized_module.as_deref() == Some("polars") =>
            {
                self.lookup("polars.scan")
            }
            "sort"
                if normalized_module.as_deref() != Some("polars")
                    && normalized_type.as_deref() != Some("lazyframe") =>
            {
                None
            }
            "agg" | "filter" | "select" | "with_columns" | "group_by" | "sort" => {
                self.lookup("polars.plan")
            }
            "matmul" if normalized_module.as_deref() == Some("numpy") => {
                self.lookup("numpy.matmul")
            }
            "sum" if normalized_module.as_deref() == Some("numpy") => self.lookup("numpy.sum"),
            "mean" if normalized_module.as_deref() == Some("numpy") => self.lookup("numpy.mean"),
            "compile" if normalized_module.as_deref() == Some("re") => self.lookup("re.compile"),
            "search" | "match" | "fullmatch" | "findall" | "finditer" | "sub"
                if normalized_module.as_deref() == Some("re")
                    || normalized_type.as_deref() == Some("regex") =>
            {
                self.lookup("re.Pattern.search")
            }
            "loads" if normalized_module.as_deref() == Some("json") => self.lookup("json.loads"),
            "dumps" if normalized_module.as_deref() == Some("json") => self.lookup("json.dumps"),
            "join" | "append" => None,
            _ => self.lookup(method),
        }
    }
}

fn normalize_module(module: &str) -> String {
    let lowered = module.to_ascii_lowercase();
    match lowered.as_str() {
        "np" => "numpy".into(),
        "pd" => "pandas".into(),
        "pl" => "polars".into(),
        _ => lowered,
    }
}

#[allow(clippy::vec_init_then_push)]
fn build_entries() -> Vec<CatalogEntry> {
    let mut entries = Vec::new();

    // Parametric upper bounds under the same machine-word model as len
    // and sorted. N counts elements or characters, including output for
    // conversions. No bare method aliases: a remote client can also have get.
    let mut group = |targets: &str, cpu: SymbolicCost, space: SymbolicCost, note: &str| {
        for target in targets.split_whitespace() {
            entries.push(CatalogEntry {
                id: format!("stdlib.{target}"),
                target: target.into(),
                aliases: Vec::new(),
                domain: CatalogDomain::Stdlib,
                contract_version: "1".into(),
                summary: CostSummary::new(cpu.clone(), space.clone(), space.clone()),
                preconditions: vec![
                    resolved_target(),
                    Precondition::new(
                        PreconditionKind::Types,
                        "standard concrete types, bounded scalar operands and arity; no user callbacks",
                    ),
                    Precondition::new(
                        PreconditionKind::Purity,
                        "constant-time element operations, expected constant-time hashing and equality",
                    ),
                ],
                alternative: None,
                optimality_gap: OptimalityGap::no_proven_gain(note),
                note: note.into(),
            });
        }
    };
    let n = add(vec![cst(1), var("N")]);
    let log = add(vec![cst(1), SymbolicCost::log(n.clone())]);
    let storage = add(vec![cst(16), mul(vec![cst(8), var("N")])]);
    group(
        "builtins.str builtins.abs builtins.bool builtins.chr builtins.divmod builtins.enumerate
        builtins.isinstance builtins.ord builtins.reversed builtins.round builtins.slice
        builtins.type builtins.zip builtins.iter builtins.filter builtins.map
        dict.get dict.items dict.keys dict.values dict.pop set.add set.pop
        collections.deque.popleft math.sqrt math.sin math.cos math.tan math.log
        math.log2 math.log10 math.exp math.floor math.ceil math.fabs math.isfinite
        math.isnan math.isinf math.trunc math.hypot math.copysign math.pow",
        cst(1),
        cst(16),
        "Bounded scalar or iterator construction, or amortized container operation",
    );
    group(
        "builtins.sum builtins.all builtins.any builtins.max builtins.min builtins.hash
        list.pop list.insert str.startswith str.endswith",
        n.clone(),
        cst(16),
        "At most one linear traversal or shift",
    );
    group(
        "builtins.repr builtins.bytes builtins.float collections.deque
        list.extend str.lower str.upper str.strip str.split",
        n.clone(),
        storage.clone(),
        "Linear scan or materialization of flat inputs with a fixed separator",
    );
    group(
        "str.encode",
        n.clone(),
        add(vec![cst(16), mul(vec![cst(4), var("N")])]),
        "Default strict UTF-8 encoding of N code points produces at most 4N payload bytes",
    );
    // product snapshots its finite inputs and keeps an index per tuple
    // position. The lazy constructor does not enumerate the Cartesian product.
    let state = add(vec![var("pool_elements"), var("product_arity")]);
    group(
        "itertools.product",
        add(vec![cst(1), state.clone()]),
        add(vec![cst(64), mul(vec![cst(24), state])]),
        "Finite pools with constant-cost iteration. Arity includes repeat. Consumers pay for emitted tuples",
    );
    group(
        "builtins.int",
        mul(vec![n.clone(), n.clone()]),
        storage.clone(),
        "Conservative quadratic bound for positional digit conversion",
    );
    group(
        "list.sort",
        mul(vec![n, log.clone()]),
        storage,
        "Comparison sort with linear scratch storage",
    );
    group(
        "bisect.bisect_left bisect.bisect_right heapq.heappush heapq.heappop",
        log,
        cst(16),
        "Logarithmic search or heap adjustment with amortized list growth",
    );
    group(
        "builtins.pow",
        add(vec![cst(1), SymbolicCost::log(var("exponent"))]),
        cst(16),
        "Repeated squaring with bounded intermediate arithmetic",
    );

    // ---- Stdlib ----
    entries.push(CatalogEntry {
        id: "stdlib.len".into(),
        target: "builtins.len".into(),
        aliases: vec!["len".into()],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary::new(cst(1), cst(0), cst(0)),
        preconditions: vec![resolved_target()],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain("len is O(1) on built-in containers"),
        note: "Exact size lookup on built-in sized containers.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.range".into(),
        target: "builtins.range".into(),
        aliases: vec!["range".into()],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary::new(cst(1), cst(0), cst(0)),
        preconditions: vec![resolved_target()],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain("range construction is O(1)"),
        note: "Loop trip count is governed by the enclosing loop bound.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.sorted".into(),
        target: "builtins.sorted".into(),
        aliases: vec!["sorted".into()],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary {
            cpu: mul(vec![var("N"), SymbolicCost::log(var("N"))]),
            cumulative_alloc_bytes: add(vec![cst(16), mul(vec![cst(8), var("N")])]),
            peak_extra_bytes: add(vec![cst(16), mul(vec![cst(8), var("N")])]),
            input_bytes: Some(mul(vec![cst(8), var("N")])),
            output_bytes: Some(add(vec![cst(16), mul(vec![cst(8), var("N")])])),
        },
        preconditions: vec![
            resolved_target(),
            Precondition::new(
                PreconditionKind::Purity,
                "key function is pure, total and deterministic",
            ),
        ],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain(
            "comparison sorting is O(N log N); no lower alternative is established",
        ),
        note: "Dense comparison sort with key callable; copies into a new list.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.list_membership".into(),
        target: "list.__contains__".into(),
        aliases: vec![
            "tuple.__contains__".into(),
            "builtins.list.__contains__".into(),
            "builtins.tuple.__contains__".into(),
        ],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary::new(var("M"), cst(0), cst(0)),
        preconditions: vec![
            resolved_target(),
            Precondition::new(
                PreconditionKind::Types,
                "receiver is a list or tuple",
            ),
            stable_container(),
            Precondition::new(
                PreconditionKind::Purity,
                "element equality is total and has unit comparison cost",
            ),
        ],
        alternative: Some(AlternativeContract {
            name: "set/set membership".into(),
            summary: CostSummary::new(add(vec![var("N"), var("M")]), add(vec![cst(16), mul(vec![cst(8), var("M")])]), add(vec![cst(16), mul(vec![cst(8), var("M")])])),
            description: "Build a set once in O(M), then perform expected O(1) membership checks in the loop".into(),
            preconditions: vec![
                hashable(),
                stable_container(),
                Precondition::new(
                    PreconditionKind::NoSharedMutation,
                    "the replacement set does not change shared mutation or insertion order",
                ),
            ],
        }),
        optimality_gap: OptimalityGap::no_proven_gain(
            "single membership test is linear; gap appears when amplified by a loop",
        ),
        note: "Worst-case linear scan over list/tuple elements; use set for repeated nested membership.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.set_membership".into(),
        target: "set.__contains__".into(),
        aliases: vec!["dict.__contains__".into(), "frozenset.__contains__".into()],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary::new(cst(1), cst(0), cst(0)),
        preconditions: vec![
            resolved_target(),
            Precondition::new(
                PreconditionKind::Types,
                "receiver is a set, frozenset or dict",
            ),
            hashable(),
            stable_container(),
        ],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain(
            "expected O(1) hash-table lookup is optimal in the Python model",
        ),
        note: "Expected O(1) membership under stable hash container and total equality.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.re_compile".into(),
        target: "re.compile".into(),
        aliases: vec!["re.compile".into()],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary::new(cst(100), add(vec![cst(64), cst(64)]), add(vec![cst(64), cst(64)])),
        preconditions: vec![
            resolved_target(),
            Precondition::new(PreconditionKind::Types, "pattern is str or bytes, flags are int"),
            Precondition::new(
                PreconditionKind::LoopInvariance,
                "pattern and flags are invariant across loop iterations",
            ),
        ],
        alternative: Some(AlternativeContract {
            name: "hoisted re.compile".into(),
            summary: CostSummary::new(cst(1), cst(0), cst(0)),
            description: "Compile once before the loop and reuse the compiled pattern; each use avoids repeated compilation".into(),
            preconditions: vec![Precondition::new(
                PreconditionKind::LoopInvariance,
                "compiled pattern can be shared safely across iterations",
            )],
        }),
        optimality_gap: OptimalityGap::no_proven_gain(
            "one compilation outside a hot loop is already optimal; repeated compilation is diagnosed by loop context",
        ),
        note: "High fixed compilation cost (model constant 100 units) with internal regex cache caveat.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.re_pattern_search".into(),
        target: "re.Pattern.search".into(),
        aliases: vec![
            "re.search".into(),
            "re.match".into(),
            "re.fullmatch".into(),
            "re.findall".into(),
            "re.finditer".into(),
            "re.sub".into(),
        ],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary::new(var("N"), cst(0), cst(0)),
        preconditions: vec![
            resolved_target(),
            Precondition::new(
                PreconditionKind::Types,
                "receiver is a compiled pattern and input is str/bytes",
            ),
            Precondition::new(
                PreconditionKind::Purity,
                "regex engine matching is pure and deterministic",
            ),
        ],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain(
            "reusing a compiled pattern for a single linear scan is optimal in class",
        ),
        note: "Linear scan of input text of length N against an already compiled pattern.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.str_iadd".into(),
        target: "str.__iadd__".into(),
        aliases: vec![
            "bytes.__iadd__".into(),
            "str.__add__".into(),
            "bytes.__add__".into(),
        ],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary::new(var("L"), mul(vec![cst(2), var("L")]), var("L")),
        preconditions: vec![
            resolved_target(),
            Precondition::new(
                PreconditionKind::Types,
                "accumulator and operand are str or bytes",
            ),
            Precondition::new(
                PreconditionKind::NoSharedMutation,
                "accumulator is local and not aliased by observable references",
            ),
        ],
        alternative: Some(AlternativeContract {
            name: "accumulate parts and join".into(),
            summary: CostSummary {
                cpu: var("N"),
                cumulative_alloc_bytes: mul(vec![cst(8), var("N")]),
                peak_extra_bytes: mul(vec![cst(8), var("N")]),
                input_bytes: None,
                output_bytes: Some(mul(vec![cst(8), var("N")])),
            },
            description: "Append pieces to a list and call ''.join(parts) once, preserving order"
                .into(),
            preconditions: vec![
                Precondition::new(
                    PreconditionKind::PreserveOrder,
                    "pieces are emitted in the same observable order",
                ),
                Precondition::new(
                    PreconditionKind::NoSharedMutation,
                    "intermediate string identity is not observable",
                ),
            ],
        }),
        optimality_gap: OptimalityGap::no_proven_gain(
            "incremental concatenation is costly only when amplified by a loop",
        ),
        note: "Strings are immutable; repeated += copies the accumulated prefix.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.str_join".into(),
        target: "str.join".into(),
        aliases: vec!["bytes.join".into()],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary {
            cpu: var("T"),
            cumulative_alloc_bytes: var("T"),
            peak_extra_bytes: var("T"),
            input_bytes: Some(var("T")),
            output_bytes: Some(var("T")),
        },
        preconditions: vec![
            resolved_target(),
            Precondition::new(
                PreconditionKind::Types,
                "receiver is str/bytes and parts are str/bytes",
            ),
        ],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain("join performs a single linear allocation"),
        note: "Linear in total output length T; preferred over repeated concatenation.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.json_loads".into(),
        target: "json.loads".into(),
        aliases: vec!["json.load".into()],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary::new(
            var("N"),
            mul(vec![cst(2), var("N")]),
            mul(vec![cst(2), var("N")]),
        ),
        preconditions: vec![
            resolved_target(),
            Precondition::new(PreconditionKind::Types, "input is str/bytes/bytearray"),
        ],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain("JSON decoding is linear in encoded size"),
        note: "Linear scan and object allocation proportional to encoded input size N.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.json_dumps".into(),
        target: "json.dumps".into(),
        aliases: vec!["json.dump".into()],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary::new(var("N"), var("N"), var("N")),
        preconditions: vec![resolved_target()],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain("JSON encoding is linear in object size"),
        note: "Linear serialization producing an output string of size proportional to N.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.list_copy".into(),
        target: "builtins.list".into(),
        aliases: vec!["builtins.tuple".into(), "builtins.set".into(), "builtins.dict".into()],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary {
            cpu: add(vec![cst(1), var("M")]),
            cumulative_alloc_bytes: add(vec![cst(16), mul(vec![cst(8), var("M")])]),
            peak_extra_bytes: add(vec![cst(16), mul(vec![cst(8), var("M")])]),
            input_bytes: Some(mul(vec![cst(8), var("M")])),
            output_bytes: Some(add(vec![cst(16), mul(vec![cst(8), var("M")])])),
        },
        preconditions: vec![
            resolved_target(),
            Precondition::new(PreconditionKind::Types, "argument is a finite iterable or container"),
            stable_container(),
        ],
        alternative: Some(AlternativeContract {
            name: "reuse container or use a view".into(),
            summary: CostSummary::new(cst(1), cst(0), cst(0)),
            description: "Avoid copying invariant input each iteration; reuse the original or iterate directly".into(),
            preconditions: vec![Precondition::new(
                PreconditionKind::NoObservableAlias,
                "copy identity/mutation isolation is not observable",
            )],
        }),
        optimality_gap: OptimalityGap::no_proven_gain(
            "single materialization is linear; gap appears when repeated inside a loop",
        ),
        note: "Materializing list/tuple/set/dict copies M elements.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.list_slice_copy".into(),
        target: "list.__getitem__".into(),
        aliases: vec!["tuple.__getitem__".into(), "slice.copy".into()],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary::new(
            var("M"),
            add(vec![cst(16), mul(vec![cst(8), var("M")])]),
            add(vec![cst(16), mul(vec![cst(8), var("M")])]),
        ),
        preconditions: vec![
            resolved_target(),
            Precondition::new(
                PreconditionKind::Types,
                "receiver is list/tuple sliced with a range",
            ),
        ],
        alternative: Some(AlternativeContract {
            name: "reuse original or view".into(),
            summary: CostSummary::new(cst(1), cst(0), cst(0)),
            description: "Avoid copying on each loop iteration when a read-only view is equivalent"
                .into(),
            preconditions: vec![Precondition::new(
                PreconditionKind::NoObservableAlias,
                "result is not mutated independently of the source",
            )],
        }),
        optimality_gap: OptimalityGap::no_proven_gain(
            "single slice copy is linear; loop copies are diagnosed",
        ),
        note: "Slicing a list/tuple copies the referenced element array.".into(),
    });
    entries.push(CatalogEntry {
        id: "stdlib.list_append".into(),
        target: "list.append".into(),
        aliases: vec![],
        domain: CatalogDomain::Stdlib,
        contract_version: "1".into(),
        summary: CostSummary::new(cst(1), cst(0), cst(0)),
        preconditions: vec![
            resolved_target(),
            Precondition::new(PreconditionKind::Types, "receiver is a list"),
            Precondition::new(
                PreconditionKind::Types,
                "element is not mutated after insertion without ownership",
            ),
        ],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain("amortized O(1) append is optimal"),
        note: "Amortized O(1); retained element memory is accounted at the append site.".into(),
    });

    // ---- NumPy ----
    entries.push(CatalogEntry {
        id: "numpy.matmul".into(),
        target: "numpy.matmul".into(),
        aliases: vec!["operator.matmul".into(), "numpy.ndarray.__matmul__".into(), "@".into()],
        domain: CatalogDomain::Numpy,
        contract_version: "1".into(),
        summary: CostSummary {
            cpu: mul(vec![cst(2), var("M"), var("N"), var("K")]),
            cumulative_alloc_bytes: mul(vec![cst(8), var("M"), var("N")]),
            peak_extra_bytes: mul(vec![cst(8), var("M"), var("N")]),
            input_bytes: Some(add(vec![mul(vec![cst(8), var("M"), var("K")]), mul(vec![cst(8), var("K"), var("N")])])),
            output_bytes: Some(mul(vec![cst(8), var("M"), var("N")])),
        },
        preconditions: vec![
            resolved_target(),
            shape_known(),
            Precondition::new(PreconditionKind::Types, "dense homogeneous dtype accepted by the BLAS backend"),
            Precondition::new(PreconditionKind::DenseVectorized, "operands are dense and contiguous or handled by BLAS strides"),
            Precondition::new(PreconditionKind::BackendModel, "BLAS backend availability and threading are declared"),
        ],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain(
            "dense matmul is optimal in its class under the dense BLAS contract; absolute cost is high but no equivalent lower-cost alternative is established",
        ),
        note: "Dense (M,K)x(K,N) matmul: m*n*k multiplications and mn(k-1) additions, output mn elements.".into(),
    });
    entries.push(CatalogEntry {
        id: "numpy.sum".into(),
        target: "numpy.sum".into(),
        aliases: vec!["numpy.mean".into()],
        domain: CatalogDomain::Numpy,
        contract_version: "1".into(),
        summary: CostSummary::new(var("M"), cst(8), cst(8)),
        preconditions: vec![
            resolved_target(),
            Precondition::new(
                PreconditionKind::DenseVectorized,
                "input is a dense contiguous array or valid strided view",
            ),
            Precondition::new(
                PreconditionKind::Types,
                "dtype is numeric and reduction order semantics are accepted",
            ),
        ],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain(
            "vectorized reduction is optimal in its class under the dense contract",
        ),
        note:
            "Vectorized reduction over M elements with scalar/axis output; O(M) loop-free kernel."
                .into(),
    });

    // ---- Pandas ----
    entries.push(CatalogEntry {
        id: "pandas.iterrows".into(),
        target: "pandas.DataFrame.iterrows".into(),
        aliases: vec!["DataFrame.iterrows".into(), "iterrows".into()],
        domain: CatalogDomain::Pandas,
        contract_version: "1".into(),
        summary: CostSummary::new(mul(vec![cst(100), var("M")]), add(vec![cst(16), var("M")]), add(vec![cst(16), var("M")])),
        preconditions: vec![
            resolved_target(),
            Precondition::new(PreconditionKind::Types, "receiver is a pandas DataFrame"),
            Precondition::new(PreconditionKind::ShapeDims, "row count M is known or parametric"),
        ],
        alternative: Some(AlternativeContract {
            name: "vectorized column operations".into(),
            summary: CostSummary::new(var("M"), cst(16), cst(16)),
            description: "Replace row-wise iterrows loop with vectorized DataFrame/Series operations".into(),
            preconditions: vec![
                Precondition::new(PreconditionKind::Purity, "row body is pure with respect to row order"),
                Precondition::new(PreconditionKind::Types, "dtypes support the vectorized kernel"),
                Precondition::new(PreconditionKind::NoSharedMutation, "row body does not mutate shared state per row"),
            ],
        }),
        optimality_gap: OptimalityGap::no_proven_gain(
            "row-wise iteration is expensive only when used as an inner loop over rows; loop context establishes the gap",
        ),
        note: "Row-wise Python iteration has a high per-row constant (model 100 units/row).".into(),
    });
    entries.push(CatalogEntry {
        id: "pandas.apply_axis1".into(),
        target: "pandas.DataFrame.apply".into(),
        aliases: vec!["apply".into()],
        domain: CatalogDomain::Pandas,
        contract_version: "1".into(),
        summary: CostSummary::new(
            mul(vec![cst(50), var("M")]),
            add(vec![cst(16), var("M")]),
            add(vec![cst(16), var("M")]),
        ),
        preconditions: vec![
            resolved_target(),
            Precondition::new(
                PreconditionKind::Types,
                "receiver is a pandas DataFrame and axis=1 is set",
            ),
            Precondition::new(
                PreconditionKind::Purity,
                "applied function is pure and vectorizable",
            ),
        ],
        alternative: Some(AlternativeContract {
            name: "vectorized Series/DataFrame expression".into(),
            summary: CostSummary::new(var("M"), cst(16), cst(16)),
            description: "Use column-wise vectorized operations instead of row-wise apply(axis=1)"
                .into(),
            preconditions: vec![
                Precondition::new(
                    PreconditionKind::Purity,
                    "callable has no per-row side effects",
                ),
                Precondition::new(
                    PreconditionKind::Types,
                    "dtypes support the vectorized expression",
                ),
            ],
        }),
        optimality_gap: OptimalityGap::no_proven_gain(
            "row-wise apply is expensive when repeated in a loop or over rows; gap is contextual",
        ),
        note: "Row-wise apply traverses Python objects per row (model 50 units/row).".into(),
    });
    entries.push(CatalogEntry {
        id: "pandas.concat".into(),
        target: "pandas.concat".into(),
        aliases: vec!["pd.concat".into()],
        domain: CatalogDomain::Pandas,
        contract_version: "1".into(),
        summary: CostSummary::new(mul(vec![cst(2), var("M")]), mul(vec![cst(2), var("M")]), mul(vec![cst(2), var("M")])),
        preconditions: vec![
            resolved_target(),
            Precondition::new(PreconditionKind::Types, "inputs are pandas DataFrames/Series"),
            Precondition::new(PreconditionKind::IndexOrderDtype, "index, column order and dtypes are preserved"),
        ],
        alternative: Some(AlternativeContract {
            name: "collect frames and concat once".into(),
            summary: CostSummary {
                cpu: var("N"),
                cumulative_alloc_bytes: mul(vec![cst(8), var("M"), var("N")]),
                peak_extra_bytes: mul(vec![cst(8), var("M"), var("N")]),
                input_bytes: Some(mul(vec![cst(8), var("M"), var("N")])),
                output_bytes: Some(mul(vec![cst(8), var("M"), var("N")])),
            },
            description: "Append frames to a list and call pd.concat once after the loop".into(),
            preconditions: vec![
                Precondition::new(PreconditionKind::IndexOrderDtype, "list accumulation preserves the same final index/order/dtypes"),
                Precondition::new(PreconditionKind::NoSharedMutation, "intermediate concatenated frames are not observed or mutated"),
            ],
        }),
        optimality_gap: OptimalityGap::no_proven_gain("single concat is linear; repeated concat in a loop is diagnosed"),
        note: "Each concat copies its inputs; repeated concat in a loop copies MN(N+1)/2 bytes cumulatively.".into(),
    });
    entries.push(CatalogEntry {
        id: "pandas.copy".into(),
        target: "pandas.DataFrame.copy".into(),
        aliases: vec!["DataFrame.copy".into()],
        domain: CatalogDomain::Pandas,
        contract_version: "1".into(),
        summary: CostSummary::new(
            add(vec![cst(1), var("M")]),
            mul(vec![cst(8), var("M")]),
            mul(vec![cst(8), var("M")]),
        ),
        preconditions: vec![
            resolved_target(),
            Precondition::new(
                PreconditionKind::Types,
                "receiver is a pandas DataFrame/Series",
            ),
            Precondition::new(
                PreconditionKind::MutabilityAliasing,
                "deep copy semantics match call-site need",
            ),
        ],
        alternative: Some(AlternativeContract {
            name: "reuse or view".into(),
            summary: CostSummary::new(cst(1), cst(0), cst(0)),
            description:
                "Avoid defensive copy on each iteration when a view/reused frame is equivalent"
                    .into(),
            preconditions: vec![Precondition::new(
                PreconditionKind::NoObservableAlias,
                "independent mutation of the copy is not required",
            )],
        }),
        optimality_gap: OptimalityGap::no_proven_gain(
            "single copy is linear; loop copies are diagnosed",
        ),
        note: "Implicit/defensive DataFrame copy proportional to M bytes.".into(),
    });

    // ---- Polars ----
    entries.push(CatalogEntry {
        id: "polars.collect".into(),
        target: "polars.LazyFrame.collect".into(),
        aliases: vec!["LazyFrame.collect".into()],
        domain: CatalogDomain::Polars,
        contract_version: "1".into(),
        summary: CostSummary::new(var("M"), mul(vec![cst(8), var("M")]), mul(vec![cst(8), var("M")])),
        preconditions: vec![
            resolved_target(),
            Precondition::new(PreconditionKind::LazyEagerPlan, "receiver is a resolved LazyFrame plan"),
            Precondition::new(PreconditionKind::ShapeDims, "result cardinality M is known or parametric"),
        ],
        alternative: Some(AlternativeContract {
            name: "keep lazy and collect once".into(),
            summary: CostSummary::new(var("M"), mul(vec![cst(8), var("M")]), mul(vec![cst(8), var("M")])),
            description: "Build/reuse the lazy plan and execute collect once outside the loop or batch".into(),
            preconditions: vec![Precondition::new(
                PreconditionKind::LazyEagerPlan,
                "deferred plan semantics and side-effect order are equivalent",
            )],
        }),
        optimality_gap: OptimalityGap::no_proven_gain(
            "a single collect outside a loop is optimal; repeated collect inside a loop is diagnosed",
        ),
        note: "Materializes a LazyFrame into eager memory; repeated collection in a loop repeats the full plan execution.".into(),
    });
    entries.push(CatalogEntry {
        id: "polars.lazy".into(),
        target: "polars.LazyFrame.lazy".into(),
        aliases: vec!["DataFrame.lazy".into(), "lazy".into()],
        domain: CatalogDomain::Polars,
        contract_version: "1".into(),
        summary: CostSummary::new(cst(1), cst(64), cst(64)),
        preconditions: vec![resolved_target()],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain(
            "lazy plan construction is O(1) and defers execution",
        ),
        note: "Constructs a deferred plan without scanning data.".into(),
    });
    entries.push(CatalogEntry {
        id: "polars.plan".into(),
        target: "polars.plan".into(),
        aliases: vec![
            "agg".into(),
            "filter".into(),
            "select".into(),
            "with_columns".into(),
            "group_by".into(),
            "sort".into(),
        ],
        domain: CatalogDomain::Polars,
        contract_version: "1".into(),
        summary: CostSummary::new(cst(1), cst(64), cst(64)),
        preconditions: vec![
            resolved_target(),
            Precondition::new(
                PreconditionKind::LazyEagerPlan,
                "plan operator can stay lazy until collect",
            ),
        ],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain("lazy plan operator construction is O(1)"),
        note: "Deferred relational operator; no data materialized until collect.".into(),
    });
    entries.push(CatalogEntry {
        id: "polars.scan".into(),
        target: "polars.scan".into(),
        aliases: vec!["scan_csv".into(), "scan_parquet".into(), "read_csv".into()],
        domain: CatalogDomain::Polars,
        contract_version: "1".into(),
        summary: CostSummary::new(cst(1), cst(64), cst(64)),
        preconditions: vec![resolved_target()],
        alternative: None,
        optimality_gap: OptimalityGap::no_proven_gain("lazy scan defers I/O and materialization"),
        note: "Lazy source scan with pushed-down projection/filter.".into(),
    });

    entries
}

/// Expose standard cost bounds for catalog contracts in tests and callers.
pub fn entry_bounds(entry: &CatalogEntry) -> (CostBound, CostBound, CostBound) {
    (
        CostBound::bounded(CostUnit::Operations, entry.summary.cpu.clone()),
        CostBound::bounded(
            CostUnit::Bytes,
            entry.summary.cumulative_alloc_bytes.clone(),
        ),
        CostBound::bounded(CostUnit::Bytes, entry.summary.peak_extra_bytes.clone()),
    )
}
