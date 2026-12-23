use crate::Knowledge;
use serde::ser::{Serialize, SerializeStruct, Serializer};

macro_rules! ir_struct {
    ($name:ident { $(@$internal:ident: $internal_ty:ty,)? $($field:ident: $ty:ty),+ $(,)? }) => {
        #[derive(Clone, Debug, Eq, PartialEq)]
        pub struct $name {
            $(pub $internal: $internal_ty,)?
            $(pub $field: $ty),+
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut record = serializer.serialize_struct(
                    stringify!($name), [$(stringify!($field)),+].len()
                )?;
                $(record.serialize_field(stringify!($field), &self.$field)?;)+
                record.end()
            }
        }
    };
}

macro_rules! ir_enum {
    ($name:ident { $($variant:ident => $wire:literal),+ }) => {
        #[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
        pub enum $name { $($variant),+ }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(match self { $(Self::$variant => $wire),+ })
            }
        }
    };
}

pub const SCHEMA_VERSION: u32 = 1;
pub const SCHEMA_VERSION_V2: u32 = 2;

pub type Id = u32;

pub type FileId = Id;

pub type FnId = Id;

pub type InstId = Id;

pub type BlockId = Id;

pub type ValueId = Id;

pub type ExprId = Id;

pub type ConstraintId = Id;

pub type AssumptionId = Id;

pub type DepId = Id;

pub type SymbolId = String;

ir_enum! { Language { Python => "python", TypeScript => "typescript", C => "c", Cpp => "cpp", Rust => "rust", JavaScript => "javascript", Go => "go" } }

ir_struct! { Span {
        file: FileId,
        start: u64,
        end: u64,
    }
}

ir_struct! { SourceFile {
        id: FileId,
        path: String,
        digest: String,
    }
}

ir_struct! { ModuleIr {
        schema_version: u32,
        language: Language,
        files: Vec<SourceFile>,
        functions: Vec<FunctionIr>,
    }
}

ir_struct! { FunctionIr {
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
}

ir_struct! { Block {
        id: BlockId,
        insts: Vec<Instruction>,
    }
}

ir_struct! { Instruction {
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
}

ir_struct! { PhiInput {
        cfg_edge: Id,
        value: ValueId,
    }
}

ir_enum! { FlowKind { Normal => "normal", True => "true", False => "false", Exception => "exception", Finally => "finally", Resume => "resume", Return => "return", Raise => "raise", Yield => "yield" } }

ir_struct! { CfgEdge {
        id: Id,
        from: BlockId,
        to: Option<BlockId>,
        kind: FlowKind,
        guard: Option<ConstraintId>,
    }
}

ir_struct! { DfgEdge {
        value: ValueId,
        user: InstId,
        operand: u32,
        via: Option<Id>,
    }
}

ir_enum! { Dependence { Data => "data", Control => "control", Memory => "memory", Effect => "effect", Exception => "exception" } }

ir_struct! { PdgEdge {
        from: InstId,
        to: InstId,
        kind: Dependence,
    }
}

ir_struct! { Value {
        id: ValueId,
        declared_types: Option<TypeSet>,
        types: Knowledge<TypeSet>,
        range: Knowledge<ValueRange>,
        expr: Knowledge<ExprId>,
    }
}

ir_struct! { TypeSet {
        atoms: Vec<String>,
        open: bool,
    }
}

ir_struct! { ValueRange {
        repr: String,
        lower: Option<String>,
        upper: Option<String>,
        finite: bool,
        may_nan: bool,
        may_neg_inf: bool,
        may_pos_inf: bool,
        may_neg_zero: bool,
    }
}

ir_struct! { SymbolicExpr {
        id: ExprId,
        op: String,
        args: Vec<ExprId>,
        value: Option<ValueId>,
        literal: Option<String>,
        symbol: Option<SymbolId>,
    }
}

ir_struct! { Constraint {
        id: ConstraintId,
        predicate: ExprId,
    }
}

ir_enum! { AliasKind { Must => "must", May => "may", Disjoint => "disjoint" } }

ir_struct! { Alias {
        left: ValueId,
        right: ValueId,
        fact: Knowledge<AliasKind>,
    }
}

ir_struct! { Mutation {
        target: ValueId,
        before: ValueId,
        after: ValueId,
        guard: Option<ConstraintId>,
    }
}

ir_struct! { EffectMask {
        must: u32,
        may: u32,
    }
}

ir_struct! { Allocation {
        object: ValueId,
        size_bytes: Knowledge<ExprId>,
        escapes: Knowledge<bool>,
    }
}

ir_enum! { AssumptionKind { Type => "type", Range => "range", Dispatch => "dispatch", NoAlias => "no_alias", Purity => "purity", Environment => "environment", Bound => "bound" } }

ir_struct! { Assumption {
        id: AssumptionId,
        kind: AssumptionKind,
        predicate: ConstraintId,
        span: Span,
    }
}

ir_enum! { OriginKind { DynamicCall => "dynamic_call", ExternalModule => "external_module", DynamicAttribute => "dynamic_attribute", Eval => "eval", PartialParse => "partial_parse", Join => "join", Widening => "widening" } }

ir_struct! { UnknownOrigin {
        @reason: String,
        id: SymbolId,
        kind: OriginKind,
        span: Span,
        inst: Option<InstId>,
        operands: Vec<ValueId>,
        results: Vec<ValueId>,
        dependencies: Vec<DepId>,
        effects: EffectMask,
        causes: Vec<SymbolId>,
    }
}

ir_struct! { CallTarget {
        symbol: String,
        function: Option<FnId>,
        external_dep: Option<DepId>,
    }
}

ir_struct! { CallSite {
        inst: InstId,
        targets: Knowledge<Vec<CallTarget>>,
    }
}

ir_struct! { ExternalDep {
        id: DepId,
        key: String,
        digest: Option<String>,
    }
}

impl Span {
    pub fn contains(&self, other: &Self) -> bool {
        self.file == other.file && self.start <= other.start && other.end <= self.end
    }

    pub fn intersects(&self, other: &Self) -> bool {
        self.file == other.file
            && ((self.start < other.end && other.start < self.end)
                || (self.start == self.end && other.start <= self.start && self.start <= other.end)
                || (other.start == other.end
                    && self.start <= other.start
                    && other.start <= self.end))
    }
}

impl TypeSet {
    pub fn closed(atoms: impl IntoIterator<Item = impl Into<String>>) -> Self {
        let mut atoms: Vec<_> = atoms.into_iter().map(Into::into).collect();
        atoms.sort_unstable();
        atoms.dedup();
        Self { atoms, open: false }
    }

    pub fn any() -> Self {
        Self {
            atoms: vec![],
            open: true,
        }
    }
}

impl Default for EffectMask {
    fn default() -> Self {
        Self::NONE
    }
}

impl EffectMask {
    pub const READ: u32 = 1 << 0;
    pub const WRITE: u32 = 1 << 1;
    pub const IO: u32 = 1 << 2;
    pub const ALLOC: u32 = 1 << 3;
    pub const RAISE: u32 = 1 << 4;
    pub const SUSPEND: u32 = 1 << 5;
    pub const NONDETERMINISTIC: u32 = 1 << 6;
    pub const EXTERNAL_CALL: u32 = 1 << 7;
    pub const DYNAMIC: u32 = 1 << 8;
    pub const DIVERGE: u32 = 1 << 9;
    pub const ALL: u32 = (1 << 10) - 1;
    pub const NONE: Self = Self::certain(0);
    pub const OPAQUE: Self = Self::possible(Self::ALL);

    pub const fn certain(bits: u32) -> Self {
        Self {
            must: bits,
            may: bits,
        }
    }

    pub const fn possible(bits: u32) -> Self {
        Self { must: 0, may: bits }
    }

    pub const fn join(&self, other: &Self) -> Self {
        Self {
            must: self.must & other.must,
            may: self.may | other.may,
        }
    }

    pub const fn then(&self, other: &Self) -> Self {
        Self {
            must: self.must | other.must,
            may: self.may | other.may,
        }
    }

    pub const fn is_valid(&self) -> bool {
        self.must & !self.may == 0 && self.may & !Self::ALL == 0
    }
}

impl ModuleIr {
    pub fn validate(&self) -> Result<(), Vec<crate::ValidationError>> {
        crate::validate(self)
    }

    pub fn to_canonical_json(&self) -> Result<String, serde_json::Error> {
        crate::to_canonical_json(self)
    }
}
