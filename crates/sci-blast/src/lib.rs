//! Deterministic local clone search on semantic IR. Scores rank candidates
//! and helper previews describe SSA substitutions under the IR effect model.

mod align;
pub mod bio;
mod factor;
mod helper;
pub mod repeats;
mod seeds;
mod significance;
mod stream;
pub mod verified_helper;

pub use align::{substitution_v1, Alignment, Run, Step, GAP_EXTEND, GAP_OPEN, X_DROP};
pub use bio::{
    bio_search, bio_search_skeleton, BioConfig, BioHitPair, BioMatch, BioSearchOptions,
    BioSearchResult, Hit,
};
pub use factor::{Boundary, Exit, ExitKind, Factorizability, Ineligibility};
pub use helper::{Argument, Binding, HelperPreview, Parameter, Term};
pub use repeats::{
    concat_streams_with_sentinels, expand_repeat_pairs, maximal_repeats, suffix_array, Repeat,
    RepeatPairs,
};
pub use seeds::SearchStats;
pub use significance::{
    agreement, weighted_dice, Noise, Profile, Significance, LITERAL_WEIGHT, MIN_COPY_AGREEMENT,
    MIN_SIGNIFICANT_OPERATIONS, MIN_SYMBOL_AGREEMENT, SYMBOL_WEIGHT,
};
pub use stream::{
    ordered_instructions, FunctionStream, OpcodeFamily, OperandClass, Operation, BLOCK_END,
    BLOCK_START, NEIGHBOR_LIMIT,
};
pub use verified_helper::{
    count_logic_lines_and_branches, is_excluded_path, synthesize_verified_helper,
    FactorizableCandidate, FactorizablePolicy, VerifiedHelper,
};

use align::{Budget, Pair, Rect};
use sci_ir::{EffectMask, FileId, FnId, FunctionIr, ModuleIr, Span, ValueId};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use stream::{overlaps, project_span, View};

pub const BLAST_VERSION: u32 = 1;
pub const DEFAULT_CELL_BUDGET: usize = 2_000_000;
pub const DEFAULT_MASKS: [&str; 3] = ["11111", "1101011", "1011101"];
pub const DEFAULT_WINNOWING_WINDOW: usize = 4;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Config {
    pub v2: Option<ProfileV2>,
    pub masks: Vec<String>,
    pub winnowing_window: usize,
    pub cell_budget: usize,
}

/// Opt-in lanes. The empty profile retains the measured baseline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct ProfileV2 {
    pub randstrobes: bool,
    pub open: bool,
    pub closed: bool,
    pub adaptive: bool,
    pub statements: bool,
    pub generalize: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            v2: None,
            masks: DEFAULT_MASKS.iter().map(|mask| (*mask).into()).collect(),
            winnowing_window: DEFAULT_WINNOWING_WINDOW,
            cell_budget: DEFAULT_CELL_BUDGET,
        }
    }
}

impl Config {
    pub fn versioned_key(&self) -> [u8; 32] {
        let mut canonical = self.clone();
        canonical.masks.sort_unstable();
        canonical.masks.dedup();
        if let Some(profile) = self.v2 {
            return stream::key(&(
                "blast-config/2",
                profile,
                canonical.masks,
                canonical.winnowing_window,
                canonical.cell_budget,
            ));
        }
        stream::key(&(
            "blast-config",
            canonical.masks,
            canonical.winnowing_window,
            canonical.cell_budget,
        ))
    }

    fn validate(&self) -> Result<(), Error> {
        if self.winnowing_window == 0
            || self.cell_budget > DEFAULT_CELL_BUDGET
            || self.masks.iter().any(|mask| {
                mask.is_empty()
                    || mask.len() > 64
                    || !mask.bytes().all(|bit| matches!(bit, b'0' | b'1'))
                    || !mask.contains('1')
            })
        {
            return Err(Error::InvalidConfig);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidConfig,
    InvalidIr(Vec<sci_ir::ValidationError>),
    SourceMismatch(FileId),
    InvalidSpan,
}

impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{self:?}")
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CloneClass {
    N1Exact,
    N1AlphaRenamed,
    N2N3Structural,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub function: FnId,
    pub span: Span,
    pub ordinals: Range<usize>,
    pub segments: Vec<Span>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub left: Location,
    pub right: Location,
    pub class: CloneClass,
    pub alignment: Option<Alignment>,
    pub wl_pairs: Vec<(usize, usize)>,
    pub factorization: Factorizability,
    /// Size, vocabulary and boilerplate diagnosis of the aligned fragments.
    /// Repository scans only report candidates that are `reportable()`.
    pub significance: Significance,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchResult {
    pub version: u32,
    pub config_key: [u8; 32],
    pub candidates: Vec<Candidate>,
    pub stats: SearchStats,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChunkComparison {
    pub version: u32,
    pub requested_left: Span,
    pub requested_right: Span,
    pub partial_left: bool,
    pub partial_right: bool,
    pub aligned_coverage: (f64, f64),
    pub alignment: Option<Alignment>,
    pub aligned_left: Option<Location>,
    pub aligned_right: Option<Location>,
    pub class: Option<CloneClass>,
    pub factorization: Option<Factorizability>,
    /// Diagnosis of the aligned (or else requested) fragments. Explicit
    /// comparisons are never filtered on it.
    pub significance: Option<Significance>,
    pub stats: SearchStats,
}

/// Index one validated module. Supplying snapshot sources enables lexical N1
/// and normalized function fingerprints. Ordinals and spans always refer to
/// the original IR.
pub struct BlastIndex<'a> {
    views: Vec<View<'a>>,
    fingerprints: Vec<Option<sci_norm::SearchFingerprints>>,
    seeds: seeds::Index,
    trees: BTreeMap<FileId, sci_frontend_py::Tree>,
    sources: BTreeMap<FileId, &'a str>,
    config: Config,
}

impl<'a> BlastIndex<'a> {
    pub fn new(module: &'a ModuleIr, config: Config) -> Result<Self, Error> {
        Self::with_sources(module, config, BTreeMap::new())
    }

    pub fn with_sources(
        module: &'a ModuleIr,
        config: Config,
        sources: BTreeMap<FileId, &'a str>,
    ) -> Result<Self, Error> {
        config.validate()?;
        module.validate().map_err(Error::InvalidIr)?;
        for (&id, source) in &sources {
            if module
                .files
                .iter()
                .find(|file| file.id == id)
                .is_none_or(|file| file.digest != blake3::hash(source.as_bytes()).to_hex().as_str())
            {
                return Err(Error::SourceMismatch(id));
            }
        }
        let mut views: Vec<_> = module.functions.iter().map(View::new).collect();
        views.sort_by_key(|view| (view.ir.span.file, view.ir.id, view.ir.span.start));
        let mut fingerprints = Vec::new();
        let mut normalizers = BTreeMap::new();
        for view in &views {
            let fingerprint = if let Some(source) = sources.get(&view.ir.span.file) {
                if source_slice(source, &view.ir.span).is_none()
                    || view
                        .stream
                        .operations
                        .iter()
                        .any(|op| source_slice(source, &op.span).is_none())
                {
                    return Err(Error::SourceMismatch(view.ir.span.file));
                }
                (view.ir.id != 0)
                    .then(|| {
                        normalizers
                            .entry(view.ir.span.file)
                            .or_insert_with(|| sci_norm::ModuleNormalizer::new(module, source).ok())
                            .as_ref()
                            .and_then(|normalizer| normalizer.fingerprints(view.ir.id).ok())
                    })
                    .flatten()
            } else {
                None
            };
            fingerprints.push(fingerprint);
        }
        let seeds = seeds::Index::new(&views, &config);
        let mut trees = BTreeMap::new();
        if config.v2.is_some_and(|p| p.statements) {
            let mut parser = sci_frontend_py::PythonFrontend::new();
            for (&file, &source) in &sources {
                trees.insert(file, parser.parse("fragment.py", source).tree().clone());
            }
        }
        Ok(Self {
            trees,
            views,
            fingerprints,
            seeds,
            sources,
            config,
        })
    }

    pub fn streams(&self) -> impl ExactSizeIterator<Item = &FunctionStream> {
        self.views.iter().map(|view| &view.stream)
    }

    pub fn search(&self) -> SearchResult {
        let mut stats = SearchStats {
            wl_neighbor_overflows: self
                .views
                .iter()
                .map(|view| view.stream.wl_neighbor_overflow.len())
                .sum(),
            ..self.seeds.stats.clone()
        };
        let mut budget = Budget::new(self.config.cell_budget);
        let mut hits = BTreeMap::new();
        let (chains, votes) = seeds::candidates(&self.views, &self.seeds, &self.config, &mut stats);
        let mut identities: Vec<_> = self
            .identities()
            .into_iter()
            .map(|(pair, class)| (class, pair))
            .collect();
        identities.sort_unstable();
        let wl_slots = votes.len().min(4);
        let sequence_end = seeds::MAX_EXTENSIONS - wl_slots;
        let mut extensions = 0;
        for (class, (left, right)) in identities {
            if extensions == sequence_end || budget.truncated {
                stats.extensions_truncated = true;
                break;
            }
            let pair = self.pair(left, right);
            let ranges = Rect {
                left: 0..pair.left.insts.len(),
                right: 0..pair.right.insts.len(),
            };
            let alignment = pair.compare(&ranges, &mut budget);
            extensions += 1;
            if let Some(candidate) = self.candidate(&pair, ranges, alignment, &[], Some(class)) {
                insert(&mut hits, candidate);
            }
        }
        stats.extensions_truncated |= chains.len() > seeds::MAX_CHAINS;
        for chain in chains.into_iter().take(seeds::MAX_CHAINS) {
            if extensions >= sequence_end || budget.truncated {
                stats.extensions_truncated = true;
                break;
            }
            let pair = self.pair(chain.left, chain.right);
            if hits.values().any(|hit| {
                hit.left.function == pair.left.ir.id
                    && hit.right.function == pair.right.ir.id
                    && hit.alignment.as_ref().is_some_and(|alignment| {
                        chain.anchors.iter().all(|&(i, j, width)| {
                            alignment.left.start <= i
                                && i + width <= alignment.left.end
                                && alignment.right.start <= j
                                && j + width <= alignment.right.end
                        })
                    })
            }) {
                continue;
            }
            let adaptive = self.config.v2.is_some_and(|p| p.adaptive);
            let mut pending = chain.anchors;
            while !pending.is_empty() && extensions < sequence_end && !budget.truncated {
                extensions += 1;
                let Some(alignment) = pair.seeded(&pending, adaptive, &mut budget) else {
                    if !adaptive {
                        break;
                    }
                    pending.remove(pending.len() / 2);
                    continue;
                };
                pending.retain(|anchor| !alignment.covers_anchor(std::slice::from_ref(anchor)));
                let ranges = Rect {
                    left: alignment.left.clone(),
                    right: alignment.right.clone(),
                };
                if let Some(candidate) = self.candidate(&pair, ranges, Some(alignment), &[], None) {
                    insert(&mut hits, candidate);
                }
                if !adaptive {
                    break;
                }
            }
        }
        for vote in votes {
            if extensions == seeds::MAX_EXTENSIONS || budget.truncated {
                stats.extensions_truncated = true;
                break;
            }
            let pair = self.pair(vote.left, vote.right);
            if !verified_vote(&pair, &vote.pairs) {
                continue;
            }
            let ranges = Rect {
                left: vote.pairs[0].0..vote.pairs.last().expect("nonempty vote").0 + 1,
                right: vote.pairs.iter().map(|p| p.1).min().expect("nonempty vote")
                    ..vote.pairs.iter().map(|p| p.1).max().expect("nonempty vote") + 1,
            };
            extensions += 1;
            let alignment = pair.compare(&ranges, &mut budget).filter(|alignment| {
                alignment.left == ranges.left && alignment.right == ranges.right
            });
            if let Some(candidate) = self.candidate(&pair, ranges, alignment, &vote.pairs, None) {
                insert(&mut hits, candidate);
            }
        }
        let mut candidates: Vec<_> = hits.into_values().collect();
        candidates.sort_by_key(|hit| {
            (
                hit.class,
                Reverse(hit.alignment.as_ref().map_or(0, |a| a.score)),
                Reverse(hit.wl_pairs.len()),
                hit.left.function,
                hit.right.function,
                candidate_key(hit),
            )
        });
        stats.cells = budget.used;
        stats.truncated = budget.truncated;
        SearchResult {
            version: if self.config.v2.is_some() {
                2
            } else {
                BLAST_VERSION
            },
            config_key: self.config.versioned_key(),
            candidates,
            stats,
        }
    }

    fn pair(&self, left: usize, right: usize) -> Pair<'_, 'a> {
        Pair {
            left: &self.views[left],
            right: &self.views[right],
            intra: left == right,
        }
    }

    fn identities(&self) -> BTreeMap<(usize, usize), CloneClass> {
        let mut groups = BTreeMap::<_, Vec<usize>>::new();
        for (index, fingerprint) in self.fingerprints.iter().enumerate() {
            if let Some(fingerprints) = fingerprint {
                for (level, fingerprint) in [
                    &fingerprints.lexical_pre_alpha,
                    &fingerprints.alpha,
                    &fingerprints.structural,
                    &fingerprints.normalized,
                ]
                .into_iter()
                .enumerate()
                {
                    groups.entry((level, fingerprint)).or_default().push(index);
                }
            }
        }
        let mut pairs = BTreeMap::new();
        for ((level, _), group) in groups {
            let class = match level {
                0 => CloneClass::N1Exact,
                1 => CloneClass::N1AlphaRenamed,
                _ => CloneClass::N2N3Structural,
            };
            for &left in group.iter().take(128) {
                for &right in group.iter().skip_while(|&&id| id <= left).take(128) {
                    pairs.entry((left, right)).or_insert(class);
                }
            }
        }
        pairs
    }

    fn extraction_boundary(&self, view: &View<'_>, span: &Span) -> bool {
        let nested_scope = self.views.iter().any(|other| {
            other.ir.id != view.ir.id
                && view.ir.span.contains(&other.ir.span)
                && overlaps(span, &other.ir.span)
        });
        !nested_scope
            && self.sources.get(&span.file).is_none_or(|text| {
                let start = span.start as usize;
                let end = span.end as usize;
                let prefix = text[..start]
                    .rsplit_once('\n')
                    .map_or(&text[..start], |(_, line)| line);
                let suffix = text[end..]
                    .split_once('\n')
                    .map_or(&text[end..], |(line, _)| line);
                let suffix = suffix.trim_start();
                // The IR has no CST statement spans. Source-backed extraction
                // requires clean line boundaries around the projected operations.
                prefix.trim().is_empty() && (suffix.is_empty() || suffix.starts_with('#'))
            })
    }

    fn candidate(
        &self,
        pair: &Pair<'_, '_>,
        ranges: Rect,
        alignment: Option<Alignment>,
        wl_pairs: &[(usize, usize)],
        class: Option<CloneClass>,
    ) -> Option<Candidate> {
        let mut left = location(pair.left, ranges.left.clone())?;
        let mut right = location(pair.right, ranges.right.clone())?;
        let mut ranges = ranges;
        for (view, loc, range) in [
            (pair.left, &mut left, &mut ranges.left),
            (pair.right, &mut right, &mut ranges.right),
        ] {
            if let Some(tree) = self.trees.get(&loc.span.file) {
                let statement = |pos: usize| {
                    let mut node = tree
                        .root_node()
                        .named_descendant_for_byte_range(pos, pos + 1)?;
                    loop {
                        let parent = node.parent()?;
                        if matches!(parent.kind(), "block" | "module") {
                            return (!node.has_error()).then_some(node);
                        }
                        node = parent;
                    }
                };
                let first = statement(loc.span.start as usize)?;
                let last = statement(loc.span.end as usize - 1)?;
                if first.parent() != last.parent() {
                    return None;
                }
                let mut span = loc.span.clone();
                span.start = first.start_byte() as _;
                span.end = last.end_byte() as _;
                if !view.ir.span.contains(&span) {
                    return None;
                }
                *range = selection(view, &span);
                *loc = location(view, range.clone())?;
                loc.span = span;
            }
        }
        if pair.intra && (left.span.start, left.span.end) >= (right.span.start, right.span.end) {
            return None;
        }
        let significance = Significance::between(
            &pair.left.profile(ranges.left.clone()),
            &pair.right.profile(ranges.right.clone()),
        );
        let (mut left_valid, left_cut) = boundary(pair.left, &left.span, &ranges.left);
        let (mut right_valid, right_cut) = boundary(pair.right, &right.span, &ranges.right);
        if left_cut || right_cut {
            return None;
        }
        left_valid &= self.extraction_boundary(pair.left, &left.span);
        right_valid &= self.extraction_boundary(pair.right, &right.span);
        let source = |span: &Span| {
            self.sources
                .get(&span.file)
                .and_then(|source| source_slice(source, span))
        };
        let class = if source(&left.span)
            .zip(source(&right.span))
            .is_some_and(|(a, b)| a == b)
        {
            CloneClass::N1Exact
        } else {
            class.unwrap_or_else(|| ir_class(pair, ranges.left.clone(), ranges.right.clone()))
        };
        let factorization = factor::evaluate(
            pair,
            factor::Fragment {
                range: ranges.left,
                span: &left.span,
                safe_boundary: left_valid,
            },
            factor::Fragment {
                range: ranges.right,
                span: &right.span,
                safe_boundary: right_valid,
            },
            alignment.as_ref(),
            wl_pairs,
            true,
            self.config.v2.is_some_and(|p| p.generalize),
        );
        Some(Candidate {
            left,
            right,
            class,
            alignment,
            wl_pairs: wl_pairs.to_vec(),
            factorization,
            significance,
        })
    }
}

/// Compare two explicit spans within validated function IRs. Pass the same
/// function reference on both sides to identify overlap in a common snapshot.
pub fn compare_chunks(
    left_ir: &FunctionIr,
    left_span: &Span,
    right_ir: &FunctionIr,
    right_span: &Span,
) -> Result<ChunkComparison, Error> {
    compare_chunks_with_config(left_ir, left_span, right_ir, right_span, &Config::default())
}

pub fn compare_chunks_with_config(
    left_ir: &FunctionIr,
    left_span: &Span,
    right_ir: &FunctionIr,
    right_span: &Span,
    config: &Config,
) -> Result<ChunkComparison, Error> {
    config.validate()?;
    for (ir, span) in [(left_ir, left_span), (right_ir, right_span)] {
        if span.start >= span.end || !ir.span.contains(span) {
            return Err(Error::InvalidSpan);
        }
    }
    let left = View::new(left_ir);
    let right = View::new(right_ir);
    // Explicit comparison allows identity even for overlapping input spans.
    let pair = Pair {
        left: &left,
        right: &right,
        intra: false,
    };
    let a = selection(&left, left_span);
    let b = selection(&right, right_span);
    let (a_valid, a_cut) = boundary(&left, left_span, &a);
    let (b_valid, b_cut) = boundary(&right, right_span, &b);
    let mut budget = Budget::new(config.cell_budget);
    let order = |function: &FunctionIr, span: &Span| (span.file, span.start, span.end, function.id);
    let ord = order(left_ir, left_span)
        .cmp(&order(right_ir, right_span))
        .then_with(|| {
            if std::ptr::eq(left_ir, right_ir) {
                std::cmp::Ordering::Equal
            } else {
                stream::key(left_ir).cmp(&stream::key(right_ir))
            }
        });
    let alignment = if ord.is_gt() {
        let reversed = Pair {
            left: &right,
            right: &left,
            intra: false,
        };
        reversed
            .compare(
                &Rect {
                    left: b.clone(),
                    right: a.clone(),
                },
                &mut budget,
            )
            .map(Alignment::transpose)
    } else {
        pair.compare(
            &Rect {
                left: a.clone(),
                right: b.clone(),
            },
            &mut budget,
        )
    };
    let aligned_left = alignment.as_ref().and_then(|alignment| {
        let loc = location(&left, alignment.left.clone())?;
        (left_span.contains(&loc.span) && !boundary(&left, &loc.span, &loc.ordinals).1)
            .then_some(loc)
    });
    let aligned_right = alignment.as_ref().and_then(|alignment| {
        let loc = location(&right, alignment.right.clone())?;
        (right_span.contains(&loc.span) && !boundary(&right, &loc.span, &loc.ordinals).1)
            .then_some(loc)
    });
    let class = alignment.as_ref().map(|_| {
        if std::ptr::eq(left_ir, right_ir) && left_span == right_span {
            CloneClass::N1Exact
        } else {
            ir_class(&pair, a.clone(), b.clone())
        }
    });
    let coverage = |loc: Option<&Location>, span: &Span| {
        loc.map_or(0.0, |loc| {
            (loc.span.end - loc.span.start) as f64 / (span.end - span.start) as f64
        })
    };
    let significance = (!a.is_empty() && !b.is_empty()).then(|| {
        let (left_range, right_range) = alignment.as_ref().map_or_else(
            || (a.clone(), b.clone()),
            |alignment| (alignment.left.clone(), alignment.right.clone()),
        );
        Significance::between(&left.profile(left_range), &right.profile(right_range))
    });
    let factorization = (!a.is_empty() && !b.is_empty()).then(|| {
        factor::evaluate(
            &pair,
            factor::Fragment {
                range: a,
                span: left_span,
                safe_boundary: a_valid,
            },
            factor::Fragment {
                range: b,
                span: right_span,
                safe_boundary: b_valid,
            },
            alignment.as_ref(),
            &[],
            std::ptr::eq(left_ir, right_ir),
            config.v2.is_some_and(|p| p.generalize),
        )
    });
    Ok(ChunkComparison {
        version: if config.v2.is_some() {
            2
        } else {
            BLAST_VERSION
        },
        requested_left: left_span.clone(),
        requested_right: right_span.clone(),
        partial_left: a_cut || !a_valid,
        partial_right: b_cut || !b_valid,
        aligned_coverage: (
            coverage(aligned_left.as_ref(), left_span),
            coverage(aligned_right.as_ref(), right_span),
        ),
        alignment,
        aligned_left,
        aligned_right,
        class,
        factorization,
        significance,
        stats: SearchStats {
            cells: budget.used,
            truncated: budget.truncated,
            wl_neighbor_overflows: left.stream.wl_neighbor_overflow.len()
                + if std::ptr::eq(left_ir, right_ir) {
                    0
                } else {
                    right.stream.wl_neighbor_overflow.len()
                },
            ..SearchStats::default()
        },
    })
}

fn source_slice<'a>(source: &'a str, span: &Span) -> Option<&'a str> {
    source.get(usize::try_from(span.start).ok()?..usize::try_from(span.end).ok()?)
}

fn selection(view: &View<'_>, span: &Span) -> Range<usize> {
    let mut hits = view
        .stream
        .operations
        .iter()
        .enumerate()
        .filter(|(_, op)| op.real_span().is_some_and(|op| span.contains(op)));
    hits.next().map_or(0..0, |(first, _)| {
        first..hits.next_back().map_or(first + 1, |(last, _)| last + 1)
    })
}

fn boundary(view: &View<'_>, span: &Span, ordinals: &Range<usize>) -> (bool, bool) {
    let mut valid = !ordinals.is_empty();
    let mut cut = false;
    for (index, op) in view.stream.operations.iter().enumerate() {
        let Some(op_span) = op.real_span() else {
            continue;
        };
        let contained = span.contains(op_span);
        cut |= !contained && overlaps(span, op_span);
        valid &= contained == ordinals.contains(&index);
    }
    (valid && !cut, cut)
}

fn location(view: &View<'_>, range: Range<usize>) -> Option<Location> {
    let span = project_span(&view.stream.operations, range.clone())?;
    let mut spans: Vec<_> = view.stream.operations[range.clone()]
        .iter()
        .filter_map(Operation::real_span)
        .cloned()
        .collect();
    spans.sort_by_key(|span| (span.start, span.end));
    let mut segments: Vec<Span> = Vec::new();
    for span in spans {
        match segments.last_mut() {
            Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
            _ => segments.push(span),
        }
    }
    Some(Location {
        function: view.ir.id,
        span,
        ordinals: range,
        segments,
    })
}

fn ir_class(pair: &Pair<'_, '_>, left: Range<usize>, right: Range<usize>) -> CloneClass {
    match (
        alpha_signature(pair.left, left),
        alpha_signature(pair.right, right),
    ) {
        (Some(a), Some(b)) if a == b => CloneClass::N1AlphaRenamed,
        _ => CloneClass::N2N3Structural,
    }
}

type AlphaRow<'a> = (&'a str, Vec<usize>, usize, usize, Option<&'a str>, i32, u8);

fn alpha_signature<'a>(view: &View<'a>, range: Range<usize>) -> Option<Vec<AlphaRow<'a>>> {
    let depth = view.stream.operations.get(range.start)?.depth;
    let mut values = BTreeMap::<ValueId, usize>::new();
    if range.start == 0 {
        values.extend(
            view.ir
                .params
                .iter()
                .enumerate()
                .map(|(index, id)| (*id, index)),
        );
    }
    let mut names = BTreeMap::<&str, usize>::new();
    let mut signature = Vec::new();
    for i in range {
        let inst = view.insts[i];
        if inst.effects != EffectMask::NONE
            || !inst.phi_inputs.is_empty()
            || inst.opcode != "py.pass"
                && matches!(
                    view.stream.operations[i].family,
                    OpcodeFamily::Other
                        | OpcodeFamily::Call
                        | OpcodeFamily::Load
                        | OpcodeFamily::Store
                )
        {
            return None;
        }
        let args = inst
            .args
            .iter()
            .map(|&id| {
                let next = values.len();
                *values.entry(id).or_insert(next)
            })
            .collect();
        for &id in &inst.results {
            let next = values.len();
            if values.insert(id, next).is_some() {
                return None;
            }
        }
        let op = &view.stream.operations[i];
        // Local binding names may be renamed bijectively. Record their reuse
        // pattern independently of the SSA value that each assignment creates.
        let (literal, binding_rank) = if inst.opcode == "py.bind_local" {
            let name = view.literal(*inst.results.first()?)?.literal.as_deref()?;
            let next = names.len() + 1;
            (None, *names.entry(name).or_insert(next))
        } else if matches!(inst.opcode.as_str(), "py.literal" | "const" | "py.name") {
            (view.literal(*inst.results.first()?)?.literal.as_deref(), 0)
        } else {
            (None, 0)
        };
        signature.push((
            inst.opcode.as_str(),
            args,
            binding_rank,
            inst.results.len(),
            literal,
            i32::from(op.depth) - i32::from(depth),
            op.boundaries,
        ));
    }
    Some(signature)
}

fn verified_vote(pair: &Pair<'_, '_>, points: &[(usize, usize)]) -> bool {
    let mapping: BTreeMap<_, _> = points
        .iter()
        .map(|&(i, j)| (pair.left.insts[i].id, pair.right.insts[j].id))
        .collect();
    let target: BTreeSet<_> = mapping.values().copied().collect();
    let left: BTreeSet<_> = pair
        .left
        .ir
        .pdg
        .iter()
        .filter_map(|edge| {
            Some((
                *mapping.get(&edge.from)?,
                *mapping.get(&edge.to)?,
                edge.kind,
            ))
        })
        .collect();
    let right: BTreeSet<_> = pair
        .right
        .ir
        .pdg
        .iter()
        .filter(|edge| target.contains(&edge.from) && target.contains(&edge.to))
        .map(|edge| (edge.from, edge.to, edge.kind))
        .collect();
    !left.is_empty() && left == right
}

type CandidateKey = ((FileId, u64, u64), (FileId, u64, u64));

fn candidate_key(hit: &Candidate) -> CandidateKey {
    let key = |loc: &Location| (loc.span.file, loc.span.start, loc.span.end);
    let (left, right) = (key(&hit.left), key(&hit.right));
    (left.min(right), left.max(right))
}

fn insert(hits: &mut BTreeMap<CandidateKey, Candidate>, candidate: Candidate) {
    let rank = |hit: &Candidate| {
        (
            hit.class,
            Reverse(hit.alignment.as_ref().map_or(0, |a| a.score)),
        )
    };
    let key = candidate_key(&candidate);
    if let Some(saved) = hits.get_mut(&key) {
        let mut candidate = candidate;
        if saved.wl_pairs.len() > candidate.wl_pairs.len() {
            candidate.wl_pairs.clone_from(&saved.wl_pairs);
        } else {
            saved.wl_pairs.clone_from(&candidate.wl_pairs);
        }
        if rank(&candidate) < rank(saved) {
            *saved = candidate;
        }
    } else {
        hits.insert(key, candidate);
    }
}
