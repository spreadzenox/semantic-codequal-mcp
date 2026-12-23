use crate::{Error, Result};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

macro_rules! tools {
    ($($variant:ident => $name:literal : $description:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Tool { $($variant),+ }

        impl Tool {
            pub const ALL: [Self; 16] = [$(Self::$variant),+];
            pub fn name(self) -> &'static str { match self { $(Self::$variant => $name),+ } }
            pub fn description(self) -> &'static str { match self { $(Self::$variant => $description),+ } }
            pub fn parse(name: &str) -> Option<Self> {
                Self::ALL.into_iter().find(|tool| tool.name() == name)
            }
        }
    };
}

tools! {
    CompareChunks => "compare_chunks": "Compare two UTF-8 byte ranges and inspect clone and proof evidence.",
    ScanRepo => "scan_repo": "Inventory refactoring and resource hotspots, optionally against a base.",
    IndexRepository => "index_repository": "Build the index of a snapshot (head: a revision, or WORKTREE for the files as they are now). Needed once per repository; every other tool then answers in milliseconds and reuses it after edits and commits.",
    UpdateIndex => "update_index": "Update the index from an indexed base revision to a head revision, reading only what changed.",
    CheckDiff => "check_diff": "Check a change (base: a revision such as HEAD; head: a revision, or WORKTREE for uncommitted edits): duplicates it adds, proved or probable, and costly code it adds, under the policy of the base revision.",
    FindFactorizableDuplicates => "find_factorizable_duplicates": "Find Python pairs with two verified helper replacements.",
    FindDuplicates => "find_duplicates": "Find duplicate ranges within or across functions.",
    FindExistingImplementation => "find_existing_implementation": "Before writing a function, search the repository for code that already does the job, from a draft in memory (query.source in Python, TypeScript, JavaScript, Go or Rust) or from an existing function.",
    CompareFunctions => "compare_functions": "Compare the signatures, effects, and control flow of two functions.",
    ProveEquivalence => "prove_equivalence": "Replay deterministic normalization certificates where applicable.",
    InspectSemanticIr => "inspect_semantic_ir": "Inspect instructions, semantic facts, and dependencies for a source target.",
    GetDuplicationMetrics => "get_duplication_metrics": "Count unique duplicated and eligible executable tokens.",
    EstimateResourceCost => "estimate_resource_cost": "Estimate static CPU and peak extra memory bounds.",
    CompareResourceCost => "compare_resource_cost": "Compare static CPU and peak extra memory bounds.",
    GetGateReport => "get_gate_report": "Read a completed gate report by its content identifier.",
    GetAnalysisCoverage => "get_analysis_coverage": "Measure parser and semantic coverage of the selected snapshot."
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chunk {
    pub path: String,
    pub start_byte: u64,
    pub end_byte: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FunctionRef {
    pub function_id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Target {
    Chunk(Chunk),
    Function(FunctionRef),
}

/// Draft languages accepted by `find_existing_implementation`; `tsx` and
/// `jsx` select the JSX dialects of the TypeScript/JavaScript frontend.
pub const SNIPPET_LANGUAGES: [&str; 7] = [
    "python",
    "typescript",
    "tsx",
    "javascript",
    "jsx",
    "go",
    "rust",
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snippet {
    pub source: String,
    pub language: String,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Query {
    Target(Target),
    Snippet(Snippet),
}

/// Restricts an analysis to repository paths and/or one target. Each entry of
/// `paths` is either an exact repository-relative file or directory
/// (`src/app.py`, `src`) or a glob (`src/**/*.py`, `tests/test_*.py`). Globs use
/// the `.sci-gate.toml` syntax: `*` and `?` never cross `/`, `**` spans
/// directories. Entries are validated like paths: no absolute path, no `.`,
/// `..` or `.git` component and no backslash.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scope {
    #[serde(deserialize_with = "present")]
    pub paths: Option<Vec<String>>,
    #[serde(deserialize_with = "present")]
    pub target: Option<Target>,
    #[serde(skip)]
    globs: Option<globset::GlobSet>,
}

/// Whether `pattern` uses glob syntax rather than naming a path.
pub(crate) fn is_glob(pattern: &str) -> bool {
    pattern.contains(['*', '?', '[', ']', '{', '}'])
}

impl Scope {
    /// Whether the repository-relative `path` is selected by `paths`.
    pub fn selects(&self, path: &str) -> bool {
        let Some(paths) = &self.paths else {
            return true;
        };
        paths
            .iter()
            .any(|entry| !is_glob(entry) && crate::snapshot::under(path, entry))
            || self
                .globs
                .as_ref()
                .is_some_and(|globs| globs.is_match(path))
    }

    fn compile(&mut self) -> Result<()> {
        let patterns: Vec<_> = self
            .paths
            .iter()
            .flatten()
            .filter(|entry| is_glob(entry))
            .collect();
        if patterns.is_empty() {
            return Ok(());
        }
        let mut builder = globset::GlobSetBuilder::new();
        for pattern in patterns {
            builder.add(
                globset::GlobBuilder::new(pattern)
                    .literal_separator(true)
                    .backslash_escape(false)
                    .build()
                    .map_err(|error| Error::invalid(format!("invalid scope glob: {error}")))?,
            );
        }
        self.globs = Some(
            builder
                .build()
                .map_err(|error| Error::invalid(format!("invalid scope glob: {error}")))?,
        );
        Ok(())
    }
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    de: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(de).map(Some)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SizeBound {
    pub min: u64,
    pub max: u64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Args {
    pub repo: String,
    pub snapshot_id: Option<String>,
    pub timeout_ms: Option<u64>,
    pub left_snapshot_id: Option<String>,
    pub right_snapshot_id: Option<String>,
    pub base: Option<String>,
    pub head: Option<String>,
    pub scope: Scope,
    pub left: Option<Target>,
    pub right: Option<Target>,
    pub query: Option<Query>,
    pub target: Option<Target>,
    pub limit: Option<usize>,
    pub intra_function_only: bool,
    pub min_logic_lines: Option<usize>,
    pub min_branches: Option<usize>,
    pub include_exact_clones: bool,
    pub normalization: Option<String>,
    pub domain: Vec<String>,
    pub cost_v3: bool,
    pub size_bounds: BTreeMap<String, SizeBound>,
    pub report_id: Option<String>,
    /// Analysis depth: 0 deterministic, 1 adds the structural models, 2 adds
    /// the code encoder. See [`Tool::accepts_depth`].
    pub depth: Option<u8>,
    /// Set by [`crate::Engine::index`] only, never by a request: the person
    /// at the terminal asked for the index and waits for it, so the call gets
    /// the widest budget whatever the policy gives an agent.
    #[serde(skip)]
    pub patient: bool,
}

/// What the MCP server tells an agent when it connects: when to call which
/// tool, and how to read an answer.
pub const INSTRUCTIONS: &str = "sci answers two questions about this repository, on this machine: does this code already exist here, and what will it cost to run. Every tool takes \"repo\": \".\".\n\
- Before writing a new function, call find_existing_implementation with \"query\": {\"source\": \
\"<your draft>\", \"language\": \"python\"} (or typescript, javascript, go, rust). If a function \
it lists already does the job, call that function instead of writing yours.\n\
- After editing, and before you finish, call check_diff with \"base\": \"HEAD\" and \"head\": \
\"WORKTREE\". Read verdict, locations and recommendation; if it names an existing function your \
change repeats, open it and reuse it when it fits.\n\
- An answer is either proved (proof_level, locations) or probable (data.ml: a calibrated \
probability). A probability is a lead to check by opening the code, never a proof. When the \
models cannot tell, they abstain and say why instead of guessing.\n\
- If an answer has verdict UNKNOWN and a recommendation, do what the recommendation says (most \
often: call index_repository once with \"head\": \"WORKTREE\"), then repeat your call.\n\
- depth sets the effort of a call: 0 deterministic only, 1 adds small models, 2 adds a code \
encoder that finds the same job written differently. Leave it out to use the configured depth.";

/// Deepest analysis level a request may ask for.
pub const MAX_DEPTH: u8 = 2;

/// Shown to the agent with every tool that accepts `depth`.
pub const DEPTH_DESCRIPTION: &str = "Analysis depth, a time-for-quality dial. \
0: deterministic analysis only (proofs, exact and renamed clones, static cost bounds). \
1: adds the structural models (calibrated duplicate probability for rewritten code, cost \
classes, the likeliest costly line), a few milliseconds per function. \
2: adds the code encoder (finds reimplementations that share no structure); the first run \
encodes each new function on the CPU (about a second each, cached afterwards) and the time \
budget is extended, so use it when you can wait. Learned results are probabilities, never \
proofs, and never change a gate verdict. Leave it out to use the depth this server was \
configured with (1 when the models are installed and nothing else is set); pass a value \
only to go faster or deeper than that for one call.";

fn object(required: &[&str], properties: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let properties: Map<_, _> = properties
        .into_iter()
        .map(|(key, value)| (key.into(), value))
        .collect();
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

impl Tool {
    /// Repository-wide batch work (a cold index, a full duplicate search or
    /// inventory) runs under `index_timeout_ms`; every other tool keeps the
    /// strict interactive budgets.
    pub fn repository_scale(self) -> bool {
        matches!(
            self,
            Tool::IndexRepository
                | Tool::FindDuplicates
                | Tool::FindFactorizableDuplicates
                | Tool::GetDuplicationMetrics
                | Tool::ScanRepo
        )
    }

    /// Tools whose answer a learned model can enrich.
    pub fn accepts_depth(self) -> bool {
        matches!(
            self,
            Tool::CompareChunks
                | Tool::ScanRepo
                | Tool::CheckDiff
                | Tool::FindDuplicates
                | Tool::FindExistingImplementation
                | Tool::EstimateResourceCost
                | Tool::IndexRepository
                | Tool::UpdateIndex
        )
    }

    pub fn input_schema(self) -> Value {
        use Tool::*;
        let text = json!({"type":"string","minLength":1});
        let integer = json!({"type":"integer","minimum":0});
        let chunk = object(
            &["path", "start_byte", "end_byte"],
            [
                ("path", text.clone()),
                ("start_byte", integer.clone()),
                ("end_byte", integer.clone()),
            ],
        );
        let function = object(&["function_id"], [("function_id", text.clone())]);
        let target = json!({"oneOf":[chunk,function]});
        let scope = || {
            object(
                &[],
                [
                    ("paths", json!({"type":"array","items":text})),
                    ("target", target.clone()),
                ],
            )
        };
        let bounds = || {
            json!({"type":"object","additionalProperties":object(&["min","max"], [
                ("min",integer.clone()),("max",integer.clone()),
            ])})
        };
        let mut properties = vec![
            ("repo", text.clone()),
            ("snapshot_id", text.clone()),
            ("timeout_ms", json!({"type":"integer","minimum":1})),
        ];
        let mut required = vec!["repo"];
        if matches!(
            self,
            CompareChunks | CompareFunctions | ProveEquivalence | CompareResourceCost
        ) {
            let item = match self {
                CompareChunks => chunk,
                CompareFunctions => function,
                _ => target.clone(),
            };
            properties.extend([
                ("left", item.clone()),
                ("right", item),
                ("left_snapshot_id", text.clone()),
                ("right_snapshot_id", text.clone()),
            ]);
            required.extend(["left", "right"]);
        }
        if matches!(
            self,
            ScanRepo
                | IndexRepository
                | FindDuplicates
                | FindFactorizableDuplicates
                | FindExistingImplementation
                | GetDuplicationMetrics
                | GetAnalysisCoverage
        ) {
            properties.push(("scope", scope()));
        }
        if matches!(
            self,
            ScanRepo | UpdateIndex | CheckDiff | GetDuplicationMetrics
        ) {
            properties.push(("base", text.clone()));
        }
        if matches!(
            self,
            ScanRepo | IndexRepository | UpdateIndex | CheckDiff | GetDuplicationMetrics
        ) {
            properties.push(("head", text.clone()));
        }
        match self {
            UpdateIndex | CheckDiff => required.extend(["base", "head"]),
            IndexRepository => required.push("head"),
            FindDuplicates => properties.push(("intra_function_only", json!({"type":"boolean"}))),
            FindFactorizableDuplicates => properties.extend([
                ("min_logic_lines", json!({"type":"integer","minimum":3})),
                ("min_branches", json!({"type":"integer","minimum":0})),
                ("include_exact_clones", json!({"type":"boolean"})),
            ]),
            FindExistingImplementation => {
                let snippet = object(
                    &["source", "language"],
                    [
                        ("source", text.clone()),
                        ("language", json!({"enum":SNIPPET_LANGUAGES})),
                    ],
                );
                properties.push(("query", json!({"oneOf":[target,snippet]})));
                required.push("query");
            }
            ProveEquivalence => properties.push(("domain", json!({"type":"array","items":text}))),
            InspectSemanticIr | EstimateResourceCost => {
                properties.push(("target", target));
                required.push("target");
                if self == InspectSemanticIr {
                    properties.push(("normalization", json!({"enum":["N1","N2","N3"]})));
                }
            }
            GetGateReport => {
                properties.push(("report_id", text));
                required.push("report_id");
            }
            _ => {}
        }
        if matches!(
            self,
            FindDuplicates
                | FindFactorizableDuplicates
                | FindExistingImplementation
                | ScanRepo
                | EstimateResourceCost
        ) {
            properties.push(("limit", json!({"type":"integer","minimum":1,"maximum":100})));
        }
        if matches!(self, EstimateResourceCost | CompareResourceCost) {
            properties.push(("size_bounds", bounds()));
            properties.push(("cost_v3", json!({"type":"boolean"})));
        }
        if self.accepts_depth() {
            properties.push((
                "depth",
                json!({"type":"integer","minimum":0,"maximum":MAX_DEPTH,"description":DEPTH_DESCRIPTION}),
            ));
        }
        object(&required, properties)
    }

    pub fn output_schema(self) -> Value {
        let mut schema: Value =
            serde_json::from_str(include_str!("envelope.json")).expect("checked schema");
        schema["properties"]["tool"] = json!({"const":self.name()});
        let keys: &[&str] = match self {
            Self::CompareChunks => &["clone_kind", "aligned_locations", "semantic_status"],
            Self::ScanRepo => &["historical_debt", "diff_regressions", "unclassified"],
            Self::IndexRepository => &["indexed_functions", "skipped_files", "complete"],
            Self::UpdateIndex => &[
                "changed_paths",
                "invalidated_paths",
                "reindexed_functions",
                "complete",
            ],
            Self::CheckDiff => &["report_id", "gates", "historical_debt", "unclassified"],
            Self::FindDuplicates | Self::FindFactorizableDuplicates => &["findings", "truncated"],
            Self::FindExistingImplementation => &["truncated"],
            Self::CompareFunctions => &[
                "signature_changes",
                "effects_delta",
                "control_flow_delta",
                "relation",
            ],
            Self::ProveEquivalence => &["relation", "proof_artifact", "backend"],
            Self::InspectSemanticIr => &["ir_version", "nodes", "edges", "unresolved"],
            Self::GetDuplicationMetrics => &["totals", "historical", "diff", "unclassified_tokens"],
            Self::EstimateResourceCost => &["cpu", "ram_peak_extra", "hotspots"],
            Self::CompareResourceCost => &["left", "right", "cpu_delta", "ram_delta"],
            Self::GetGateReport => &[
                "base",
                "head",
                "policy_digest",
                "gates",
                "historical_debt",
                "unclassified",
                "exemptions_applied",
            ],
            Self::GetAnalysisCoverage => &[
                "eligible_files",
                "parsed_files",
                "unsupported_files",
                "function_count",
                "resolution",
            ],
        };
        let properties: Map<_, _> = keys
            .iter()
            .map(|key| {
                let schema = match *key {
                    "complete" | "truncated" => json!({"type":"boolean"}),
                    "indexed_functions"
                    | "reindexed_functions"
                    | "unclassified_tokens"
                    | "eligible_files"
                    | "parsed_files"
                    | "function_count" => json!({"type":"integer","minimum":0}),
                    "resolution" | "totals" | "cpu" | "ram_peak_extra" | "left" | "right" => {
                        json!({"type":"object"})
                    }
                    "historical" | "diff" => json!({"type":["object","null"]}),
                    "clone_kind" | "proof_artifact" | "backend" => {
                        json!({"type":["string","null"]})
                    }
                    "semantic_status" | "report_id" | "relation" | "ir_version" | "cpu_delta"
                    | "ram_delta" | "base" | "head" | "policy_digest" => json!({"type":"string"}),
                    _ => json!({"type":"array"}),
                };
                ((*key).into(), schema)
            })
            .collect();
        schema["properties"]["data"]["properties"] = Value::Object(properties);
        if self == Self::FindFactorizableDuplicates {
            let counts =
                json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer"}});
            let strings = json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"string","minLength":1}});
            schema["properties"]["data"]["properties"]["findings"]["items"] = json!({
                "type":"object",
                "required":["left","right","logic_lines","branches","boundaries","helper","proof_level","witnesses","fingerprint"],
                "properties":{
                    "left":{"$ref":"#/$defs/location"},"right":{"$ref":"#/$defs/location"},
                    "logic_lines":counts,"branches":counts,
                    "boundaries":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"object"}},
                    "helper":{"type":"object","required":["source","calls"],"properties":{"source":{"type":"string"},"calls":strings}},
                    "proof_level":{"const":"P4_DEMONSTRATED"},"witnesses":strings,"fingerprint":{"type":"string"}
                }
            });
            schema["properties"]["data"]["properties"]["actionable_clones"] =
                json!({"type":"array","items":{"type":"object"}});
        }
        if matches!(self, Self::EstimateResourceCost | Self::CompareResourceCost) {
            schema["properties"]["data"]["properties"]["cost_v3"] = json!({"type":"object"});
        }
        schema["allOf"]
            .as_array_mut()
            .expect("checked schema")
            .push(json!({
                "if":{"properties":{"verdict":{"enum":["PASS","WARN","FAIL"]}}},
                "then":{"properties":{"data":{"required":keys}}}
            }));
        schema
    }

    pub(crate) fn decode(self, value: Value) -> Result<Args> {
        let schema = self.input_schema();
        let properties = schema["properties"].as_object().unwrap();
        let fields = value
            .as_object()
            .ok_or_else(|| Error::invalid("expected a JSON object"))?;
        for (name, value) in fields {
            if !properties.contains_key(name) || value.is_null() || value.as_str() == Some("") {
                return Err(Error::invalid(format!("invalid parameter {name}")));
            }
        }
        for name in schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
        {
            if !fields.contains_key(name) {
                return Err(Error::invalid(format!("missing parameter {name}")));
            }
        }
        let mut args: Args = serde_json::from_value(value)?;
        if args.timeout_ms == Some(0)
            || args.limit.is_some_and(|k| !(1..=100).contains(&k))
            || args.depth.is_some_and(|depth| depth > MAX_DEPTH)
            || args.min_logic_lines.is_some_and(|l| l < 3)
            || args.left_snapshot_id.is_some() != args.right_snapshot_id.is_some()
            || args.left_snapshot_id.is_some() && args.snapshot_id.is_some()
            || matches!(self, Self::ScanRepo | Self::GetDuplicationMetrics)
                && args.base.is_some() != args.head.is_some()
            || args.base.as_deref() == Some("WORKTREE")
            || args
                .normalization
                .as_deref()
                .is_some_and(|level| !matches!(level, "N1" | "N2" | "N3"))
            || args
                .size_bounds
                .iter()
                .any(|(name, bound)| name.is_empty() || bound.min > bound.max)
            || args.domain.iter().any(String::is_empty)
            || matches!(&args.query, Some(Query::Snippet(s)) if !SNIPPET_LANGUAGES.contains(&s.language.as_str()) || s.source.is_empty())
        {
            return Err(Error::invalid(
                "invalid parameter value or incompatible parameter combination",
            ));
        }
        for target in args.left.iter().chain(&args.right) {
            if matches!(
                (self, target),
                (Self::CompareChunks, Target::Function(_))
                    | (Self::CompareFunctions, Target::Chunk(_))
            ) {
                return Err(Error::invalid("target has the wrong type for this tool"));
            }
        }
        for target in args
            .left
            .iter()
            .chain(&args.right)
            .chain(&args.target)
            .chain(&args.scope.target)
            .chain(args.query.iter().filter_map(|query| match query {
                Query::Target(target) => Some(target),
                _ => None,
            }))
        {
            match target {
                Target::Chunk(chunk) => {
                    crate::snapshot::validate_path(&chunk.path)?;
                    if chunk.start_byte >= chunk.end_byte {
                        return Err(Error::invalid("expected a nonempty byte span"));
                    }
                }
                Target::Function(reference) if reference.function_id.is_empty() => {
                    return Err(Error::invalid("empty function ID"))
                }
                _ => {}
            }
        }
        for path in args.scope.paths.iter().flatten() {
            crate::snapshot::validate_path(path)?;
        }
        args.scope.compile()?;
        Ok(args)
    }
}
