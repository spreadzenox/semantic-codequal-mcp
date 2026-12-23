use crate::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FactCounts {
    pub applicable: u64,
    pub evaluated: u64,
    pub exact: u64,
    pub approx: u64,
    pub conditional: u64,
    pub unknown: u64,
    pub usable: u64,
}

impl FactCounts {
    fn record<T>(&mut self, fact: &Knowledge<T>) {
        self.applicable += 1;
        self.evaluated += 1;
        match fact {
            Knowledge::Exact(_) => self.exact += 1,
            Knowledge::Approx(_) => self.approx += 1,
            Knowledge::Conditional(..) => self.conditional += 1,
            Knowledge::Unknown(_) => self.unknown += 1,
        }
        self.usable += u64::from(fact.origin().is_none());
    }

    fn extend(&mut self, other: &Self) {
        self.applicable += other.applicable;
        self.evaluated += other.evaluated;
        self.exact += other.exact;
        self.approx += other.approx;
        self.conditional += other.conditional;
        self.unknown += other.unknown;
        self.usable += other.usable;
    }

    pub fn exact_rate(&self) -> Option<f64> {
        self.ratio(self.exact)
    }
    pub fn usable_rate(&self) -> Option<f64> {
        self.ratio(self.usable)
    }
    pub fn coverage(&self) -> Option<f64> {
        self.ratio(self.evaluated)
    }

    fn ratio(&self, count: u64) -> Option<f64> {
        (self.applicable != 0).then(|| count as f64 / self.applicable as f64)
    }
}

impl serde::Serialize for FactCounts {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("FactCounts", 10)?;
        state.serialize_field("applicable", &self.applicable)?;
        state.serialize_field("evaluated", &self.evaluated)?;
        state.serialize_field("exact", &self.exact)?;
        state.serialize_field("approx", &self.approx)?;
        state.serialize_field("conditional", &self.conditional)?;
        state.serialize_field("unknown", &self.unknown)?;
        state.serialize_field("usable", &self.usable)?;
        state.serialize_field("exact_rate", &self.exact_rate())?;
        state.serialize_field("usable_rate", &self.usable_rate())?;
        state.serialize_field("coverage", &self.coverage())?;
        state.end()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolutionMetrics {
    pub dispatch: FactCounts,
    pub types: FactCounts,
    pub ranges: FactCounts,
    pub aliases: FactCounts,
    pub effects: FactCounts,
    pub exceptions: FactCounts,
    pub syntax: FactCounts,
    pub monomorphic_calls: u64,
    pub known_target_sets: u64,
    pub opaque_calls: u64,
    pub opaque_effects: u64,
    pub partial_parse_regions: u64,
    pub partial_parse_bytes: u64,
    pub source_bytes: u64,
}

impl ResolutionMetrics {
    pub const VERSION: u32 = 1;

    pub fn for_function(function: &FunctionIr) -> Self {
        Self::collect(function, &function.span, None)
    }

    pub fn for_fragment(function: &FunctionIr, fragment: &Span) -> Self {
        Self::collect(function, fragment, None)
    }

    /// The backward slice of returns, escaping writes and other observed effects.
    pub fn for_observables(function: &FunctionIr) -> Self {
        let mut incoming = BTreeMap::<_, Vec<_>>::new();
        for edge in &function.pdg {
            incoming.entry(edge.to).or_default().push(edge.from);
        }
        let mut pending: Vec<_> = function
            .blocks
            .iter()
            .flat_map(|block| &block.insts)
            .filter(|inst| {
                inst.effects.may & !EffectMask::READ != 0
                    || matches!(inst.opcode.as_str(), "py.return" | "py.raise")
            })
            .map(|inst| inst.id)
            .collect();
        let mut slice = BTreeSet::new();
        while let Some(inst) = pending.pop() {
            if slice.insert(inst) {
                pending.extend(incoming.get(&inst).into_iter().flatten().copied());
            }
        }
        Self::collect(function, &function.span, Some(&slice))
    }

    pub fn for_module(module: &ModuleIr) -> Self {
        let mut result = Self::default();
        for function in &module.functions {
            result.extend(&Self::for_function(function));
        }
        result.source_bytes = unique_bytes(
            module
                .functions
                .iter()
                .map(|function| function.span.clone()),
        );
        result.partial_parse_bytes = unique_bytes(
            module
                .functions
                .iter()
                .flat_map(|function| &function.unknowns)
                .filter(|origin| origin.kind == OriginKind::PartialParse)
                .map(|origin| origin.span.clone()),
        );
        result
    }

    fn collect(function: &FunctionIr, fragment: &Span, slice: Option<&BTreeSet<InstId>>) -> Self {
        if !function.span.intersects(fragment) {
            return Self::default();
        }
        let mut result = Self {
            source_bytes: function
                .span
                .end
                .min(fragment.end)
                .saturating_sub(function.span.start.max(fragment.start)),
            ..Self::default()
        };
        let mut insts = BTreeSet::new();
        let mut values = BTreeSet::new();
        if slice.is_none() && fragment.contains(&function.span) {
            values.extend(&function.params);
        }
        let mut abstract_insts = BTreeSet::new();
        let mut recovered = BTreeSet::new();
        for origin in &function.unknowns {
            if origin.kind == OriginKind::PartialParse
                && fragment.intersects(&origin.span)
                && slice.is_none_or(|slice| origin.inst.is_some_and(|id| slice.contains(&id)))
            {
                abstract_insts.extend(origin.inst);
                recovered.insert((
                    origin.span.file,
                    origin.span.start.max(fragment.start),
                    origin.span.end.min(fragment.end),
                ));
            }
        }
        result.partial_parse_regions = recovered.len() as u64;
        result.partial_parse_bytes = unique_bytes(
            recovered
                .into_iter()
                .map(|(file, start, end)| Span { file, start, end }),
        );
        for inst in function.blocks.iter().flat_map(|block| &block.insts) {
            if !fragment.intersects(&inst.span)
                || slice.is_some_and(|slice| !slice.contains(&inst.id))
            {
                continue;
            }
            insts.insert(inst.id);
            values.extend(&inst.results);
            values.extend(&inst.args);
            values.extend(inst.phi_inputs.iter().map(|input| input.value));
            result.effects.applicable += 1;
            result.effects.evaluated += 1;
            if inst.effects.may == EffectMask::ALL {
                result.effects.unknown += 1;
                result.opaque_effects += 1;
            } else {
                if inst.effects.must == inst.effects.may {
                    result.effects.exact += 1;
                } else {
                    result.effects.approx += 1;
                }
                result.effects.usable += 1;
            }
            result.exceptions.record(&inst.raises);
            result.syntax.applicable += 1;
            result.syntax.evaluated += 1;
            if abstract_insts.contains(&inst.id) {
                result.syntax.unknown += 1;
            } else {
                result.syntax.exact += 1;
                result.syntax.usable += 1;
            }
        }
        for call in &function.calls {
            if !insts.contains(&call.inst) {
                continue;
            }
            result.dispatch.record(&call.targets);
            match call.targets.value() {
                Some(targets) if targets.len() == 1 => result.monomorphic_calls += 1,
                Some(_) => result.known_target_sets += 1,
                None => result.opaque_calls += 1,
            }
        }
        for value in &function.values {
            if !values.contains(&value.id) {
                continue;
            }
            result.types.record(&value.types);
            if value.types.value().is_none_or(|types| {
                types.open
                    || types.atoms.iter().any(|atom| {
                        matches!(
                            atom.as_str(),
                            "int"
                                | "float"
                                | "bool"
                                | "complex"
                                | "number"
                                | "builtins.int"
                                | "builtins.float"
                                | "builtins.bool"
                                | "builtins.complex"
                        )
                    })
            }) {
                result.ranges.record(&value.range);
            }
        }
        for alias in &function.aliases {
            if values.contains(&alias.left) && values.contains(&alias.right) {
                result.aliases.record(&alias.fact);
            }
        }
        result
    }

    fn extend(&mut self, other: &Self) {
        self.dispatch.extend(&other.dispatch);
        self.types.extend(&other.types);
        self.ranges.extend(&other.ranges);
        self.aliases.extend(&other.aliases);
        self.effects.extend(&other.effects);
        self.exceptions.extend(&other.exceptions);
        self.syntax.extend(&other.syntax);
        self.monomorphic_calls += other.monomorphic_calls;
        self.known_target_sets += other.known_target_sets;
        self.opaque_calls += other.opaque_calls;
        self.opaque_effects += other.opaque_effects;
        self.partial_parse_regions += other.partial_parse_regions;
    }
}

impl serde::Serialize for ResolutionMetrics {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("ResolutionMetrics", 15)?;
        state.serialize_field("version", &Self::VERSION)?;
        state.serialize_field("dispatch", &self.dispatch)?;
        state.serialize_field("types", &self.types)?;
        state.serialize_field("ranges", &self.ranges)?;
        state.serialize_field("aliases", &self.aliases)?;
        state.serialize_field("effects", &self.effects)?;
        state.serialize_field("exceptions", &self.exceptions)?;
        state.serialize_field("syntax", &self.syntax)?;
        state.serialize_field("monomorphic_calls", &self.monomorphic_calls)?;
        state.serialize_field("known_target_sets", &self.known_target_sets)?;
        state.serialize_field("opaque_calls", &self.opaque_calls)?;
        state.serialize_field("opaque_effects", &self.opaque_effects)?;
        state.serialize_field("partial_parse_regions", &self.partial_parse_regions)?;
        state.serialize_field("partial_parse_bytes", &self.partial_parse_bytes)?;
        state.serialize_field("source_bytes", &self.source_bytes)?;
        state.end()
    }
}

fn unique_bytes(spans: impl IntoIterator<Item = Span>) -> u64 {
    let mut spans: Vec<_> = spans.into_iter().collect();
    spans.sort_by_key(|span| (span.file, span.start, span.end));
    let mut previous = None::<(FileId, u64)>;
    let mut total = 0;
    for span in spans {
        let start = previous
            .filter(|(file, _)| *file == span.file)
            .map_or(span.start, |(_, end)| end.max(span.start));
        total += span.end.saturating_sub(start);
        previous = Some((span.file, start.max(span.end)));
    }
    total
}
