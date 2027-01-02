//! The common library: which name means which operation, per language. The
//! operations themselves are in `ops.rs`, written once.
use crate::world::kind::*;
use sci_uast::Lang::{self, *};

macro_rules! operations {
    ($($name:ident),+ $(,)?) => {
        /// An operation. A method takes its receiver as first argument.
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum F { $($name),+ }
    };
}

operations! {
    // one language each
    NewErr, IntDivF, KSort, StrPos, InArray, HasRev, Forever, Reject, Downto, Upto, MethodCaller,
    // types, callable as conversions
    // an empty text made with room for more: what it is given is a size
    NewStr, TStr, TInt, TFloat, TBool, TList, TTuple, TSet, TDict, TBytes, TObject, TType, TNumber,
    // any
    Len, IsEmpty, Contains, Repr, IsInstance, GetAttr, HasAttr, SetAttr, Callable, Same,
    Identity, Hash, IsNull, NotNull, OrElse, Partial, ItemGetter, AttrGetter, Cast, Unwrap,
    // numbers
    Abs, Round, Floor, Ceil, Trunc, Sqrt, DivMod, Pow, Chr, Ord, Times, Clamp, Even, Odd, Fraction,
    GcdF, IsNaN, ParseInt,
    OpAdd, OpSub, OpMul, OpEq, OpNe, OpLt, OpLe, OpGt, OpGe, OpNot,
    // strings
    Upper, Lower, Strip, LStrip, RStrip, Split, SplitRev, RSplit, SplitLines, Join, JoinRev, StartsWith,
    EndsWith, Find, RFind, StrIndex, Replace, ReplaceFirst, Repeat, Format, IsDigit, IsAlpha,
    IsAlnum, IsSpace, IsUpper, IsLower, IsIdent, Title, Capitalize, CharAt, CharCode, CodePoint, Substring,
    SubstrLen, PadStart, PadEnd, Center, ZFill, Partition, RPartition, RemovePrefix, RemoveSuffix,
    Count, Encode, Chars, SwapCase, Printf, QueryEscape, PathEscape,
    // lists and iterators
    Push, PushFront, PushNew, Extend, Insert, Pop, PopFront, Remove, RemoveAt, Clear, Index,
    IndexOf, Sort, Sorted, Reverse, Reversed, First, Last, Map, MapRev, Filter, FilterRev, Each,
    Reduce, ReduceRev, FoldInit, Any, All, FindWhere, FindIndexWhere, FlatMap, Concat, Sum, Min, Max, Uniq, Zip, ZipLongest,
    Take, Drop, Compact, Flatten, SliceOf, Enumerate, Range, Iter, Next, Chain, ChainOf, Cnt,
    ISlice, TakeWhile, DropWhile, Accumulate, GroupBy, RepeatV, Cycle, Pairwise, Product,
    Collect, Fill, SortBy, MinBy, MaxBy, NoneOf, GroupByMap,
    // maps and sets
    Get, SetKey, Has, HasValue, Keys, Values, Items, Delete, PopKey, SetDefault, Update, FromKeys, Merge,
    Counter, DefaultDict, MostCommon, PopItem,
    Add, Discard, Union, Intersection, Difference, SymDiff, IsSubset, IsSuperset, IsDisjoint,
    // regular expressions
    ReCompile, ReMatch, ReFull, ReSearch, ReFindIter, ReFindAll, ReSub, ReSplit, ReEscape,
    MGroup, MGroups, MStart, MEnd, MSpan, MGroupDict,
}

/// Values that only exist while a program runs.
pub const REGEX: u16 = 1 << 10;
pub const MATCH: u16 = 1 << 11;
pub const ITER: u16 = 1 << 12;

/// Method `name` on a value of kind `on` (one bit of `world::kind`).
pub fn method(lang: Lang, on: u16, name: &str) -> Option<F> {
    use F::*;
    let js = matches!(lang, JavaScript | TypeScript);
    if lang == Swift {
        return crate::interp::swift::method(on, name);
    }
    if on & (LIST | TUPLE | ITER) != 0 {
        // Names that mean something else in one language.
        match (lang, name) {
            (JavaScript | TypeScript, "splice" | "at" | "entries") => return None,
            (JavaScript | TypeScript, "sort") => return Some(Sort),
            (JavaScript | TypeScript, "find") => return Some(FindWhere),
            (JavaScript | TypeScript, "indexOf") => return Some(IndexOf),
            (JavaScript | TypeScript, "shift") => return Some(PopFront),
            (JavaScript | TypeScript | Ruby, "unshift" | "prepend") => return Some(PushFront),
            (JavaScript | TypeScript | Ruby | CSharp, "concat" | "Concat") => return Some(Concat),
            (JavaScript | TypeScript, "slice") => return Some(SliceOf),
            (JavaScript | TypeScript, "reduce") => return Some(Reduce),
            (Ruby, "shift") => return Some(PopFront),
            (Ruby, "reverse" | "rotate") if name == "reverse" => return Some(Reversed),
            (Ruby, "sort") => return Some(Sorted),
            (Ruby, "find" | "detect") => return Some(FindWhere),
            (Ruby, "index" | "find_index") => return Some(IndexOf),
            (Ruby, "sum") => return Some(Sum),
            (Ruby, "reject") => return Some(Reject),
            (Ruby, "delete_at") => return Some(RemoveAt),
            (Rust, "find") => return Some(FindWhere),
            (Rust, "position") => return Some(FindIndexWhere),
            (Rust, "fold") => return Some(FoldInit),
            (CSharp, "Reverse") => return Some(Reversed),
            _ => {}
        }
        if let Some(f) = match name {
            "append" | "push" | "push_back" | "Add" | "emplace_back" => Some(Push),
            "appendleft" | "push_front" => Some(PushFront),
            "extend" | "AddRange" => Some(Extend),
            "insert" | "Insert" => Some(Insert),
            "pop" | "pop_back" => Some(Pop),
            "popleft" => Some(PopFront),
            "remove" if lang == Python => Some(Remove),
            "remove" | "RemoveAt" => Some(RemoveAt),
            "clear" | "Clear" => Some(Clear),
            "index" | "IndexOf" => Some(if lang == Python { Index } else { IndexOf }),
            "count" if lang == Python => Some(Count),
            "sort" | "sort_unstable" | "Sort" | "sort!" => Some(Sort),
            "sort_by_key" | "sort_unstable_by_key" => Some(SortBy),
            "sort_by" | "OrderBy" if lang != Rust => Some(SortBy),
            "reverse" => Some(Reverse),
            "copy" | "clone" | "to_vec" | "dup" | "ToList" | "ToArray" | "to_a" | "collect"
            | "to_owned" | "toArray" => Some(Collect),
            "iter" | "iter_mut" | "into_iter" | "values" | "each_entry" | "AsEnumerable" | "copied"
            | "cloned" | "lazy" | "as_slice" | "by_ref" => Some(Iter),
            "first" | "First" | "FirstOrDefault" | "front" => Some(First),
            "last" | "Last" | "LastOrDefault" | "back" => Some(Last),
            "map" | "Select" | "collect_concat" => Some(Map),
            "filter" | "Where" | "select" => Some(Filter),
            "forEach" | "each" | "for_each" | "ForEach" => Some(Each),
            // Rows of a database, read by lots.
            "find_each" if lang == Ruby => Some(Each),
            "inject" | "Aggregate" | "reduce" => Some(Reduce),
            "some" | "any" | "any?" | "Any" => Some(Any),
            "every" | "all" | "all?" | "All" => Some(All),
            "none?" => Some(NoneOf),
            "findIndex" | "FindIndex" => Some(FindIndexWhere),
            "flatMap" | "flat_map" | "SelectMany" => Some(FlatMap),
            "sum" | "Sum" => Some(Sum),
            "min" | "Min" => Some(Min),
            "max" | "Max" => Some(Max),
            "min_by" | "min_by_key" | "MinBy" => Some(MinBy),
            "max_by" | "max_by_key" | "MaxBy" => Some(MaxBy),
            "uniq" | "Distinct" => Some(Uniq),
            "zip" | "Zip" => Some(Zip),
            "take" | "Take" => Some(Take),
            "skip" | "Skip" | "drop" => Some(Drop),
            "compact" => Some(Compact),
            "flat" | "flatten" => Some(Flatten),
            "enumerate" | "each_with_index" | "with_index" => Some(Enumerate),
            "includes" | "contains" | "include?" | "Contains" | "member?" => Some(Contains),
            "join" => Some(JoinRev),
            "rev" => Some(Reversed),
            "chain" => Some(Chain),
            "group_by" | "GroupBy" if lang != CSharp => Some(GroupByMap),
            "take_while" | "TakeWhile" => Some(TakeWhile),
            "skip_while" | "SkipWhile" | "drop_while" => Some(DropWhile),
            "next" | "__next__" => Some(Next),
            "__iter__" => Some(Iter),
            "fill" => Some(Fill),
            "tally" => Some(Counter),
            "Count" | "count" => Some(Count),
            _ => None,
        } {
            return Some(f);
        }
    }
    if on & STR != 0 {
        match (lang, name) {
            (JavaScript | TypeScript, "replace") => return Some(ReplaceFirst),
            (JavaScript | TypeScript | CSharp, "concat") => return Some(Concat),
            (JavaScript | TypeScript | Ruby, "slice") => return Some(SliceOf),
            (Ruby, "sub") => return Some(ReplaceFirst),
            (Ruby, "count" | "index") => return if name == "index" { Some(Find) } else { None },
            (Rust, "chars" | "bytes") => return Some(Chars),
            _ => {}
        }
        if let Some(f) = match name {
            "upper" | "toUpperCase" | "to_uppercase" | "ToUpper" | "upcase" | "to_ascii_uppercase"
            | "ToUpperInvariant" => Some(Upper),
            "lower" | "toLowerCase" | "to_lowercase" | "ToLower" | "downcase" | "casefold"
            | "to_ascii_lowercase" | "ToLowerInvariant" => Some(Lower),
            "strip" | "trim" | "Trim" => Some(Strip),
            "lstrip" | "trimStart" | "trim_start" | "TrimStart" | "trimLeft" => Some(LStrip),
            "rstrip" | "trimEnd" | "trim_end" | "TrimEnd" | "trimRight" => Some(RStrip),
            "split" | "Split" => Some(Split),
            "rsplit" => Some(RSplit),
            "splitlines" | "lines" => Some(SplitLines),
            "join" => Some(Join),
            "startswith" | "startsWith" | "starts_with" | "StartsWith" | "start_with?" => Some(StartsWith),
            "endswith" | "endsWith" | "ends_with" | "EndsWith" | "end_with?" => Some(EndsWith),
            "find" | "indexOf" | "IndexOf" => Some(Find),
            "rfind" | "lastIndexOf" | "LastIndexOf" | "rindex" => Some(RFind),
            "index" => Some(StrIndex),
            "replace" | "replaceAll" | "Replace" | "gsub" => Some(Replace),
            "repeat" => Some(Repeat),
            "format" => Some(Format),
            "isdigit" | "isnumeric" | "isdecimal" => Some(IsDigit),
            "isalpha" => Some(IsAlpha),
            "isalnum" => Some(IsAlnum),
            "isspace" => Some(IsSpace),
            "isupper" => Some(IsUpper),
            "islower" => Some(IsLower),
            "isidentifier" => Some(IsIdent),
            "title" => Some(Title),
            "capitalize" => Some(Capitalize),
            "swapcase" => Some(SwapCase),
            "charAt" => Some(CharAt),
            "charCodeAt" => Some(CharCode),
            "codePointAt" => Some(CodePoint),
            "ord" => Some(Ord),
            "substring" => Some(Substring),
            "substr" | "Substring" => Some(SubstrLen),
            "padStart" | "rjust" | "PadLeft" => Some(PadStart),
            "padEnd" | "ljust" | "PadRight" => Some(PadEnd),
            "center" => Some(Center),
            "zfill" => Some(ZFill),
            "partition" => Some(Partition),
            "rpartition" => Some(RPartition),
            "removeprefix" | "delete_prefix" => Some(RemovePrefix),
            "removesuffix" | "delete_suffix" => Some(RemoveSuffix),
            "count" => Some(Count),
            "encode" => Some(Encode),
            "contains" | "includes" | "include?" | "Contains" | "__contains__" => Some(Contains),
            "to_string" | "to_owned" | "to_s" | "toString" | "ToString" | "clone" | "as_str" | "String"
            | "into" | "dup" | "c_str" | "to_str" | "valueOf" => Some(Identity),
            "to_i" => Some(ParseInt),
            "each_char" => Some(Chars),
            "chars" => Some(Chars),
            "reverse" => Some(Reversed),
            _ => None,
        } {
            return Some(f);
        }
    }
    if on & MAP != 0 {
        if let Some(f) = match name {
            "get" | "fetch" | "GetValueOrDefault" => Some(Get),
            "set" | "insert" | "Add" | "store" => Some(SetKey),
            "has" | "contains_key" | "ContainsKey" | "key?" | "has_key?" | "contains" | "include?"
            | "__contains__" => Some(Has),
            "value?" | "ContainsValue" => Some(HasValue),
            "keys" | "Keys" => Some(Keys),
            "values" | "Values" => Some(Values),
            "items" | "entries" | "iter" | "to_a" => Some(Items),
            "delete" | "remove" | "Remove" | "erase" => Some(Delete),
            "pop" => Some(PopKey),
            "popitem" => Some(PopItem),
            "setdefault" => Some(SetDefault),
            "update" | "extend" | "merge!" => Some(Update),
            "merge" => Some(Merge),
            "copy" | "clone" | "dup" => Some(Collect),
            "clear" | "Clear" => Some(Clear),
            "most_common" => Some(MostCommon),
            "each" | "forEach" => Some(Each),
            "map" => Some(Map),
            "any?" => Some(Any),
            "all?" => Some(All),
            _ => None,
        } {
            return Some(f);
        }
    }
    if on & SET != 0 {
        if let Some(f) = match name {
            "add" | "insert" | "Add" | "<<" => Some(Add),
            "remove" if lang == Python => Some(Remove),
            "discard" | "delete" | "remove" | "Remove" => Some(Discard),
            "has" | "contains" | "include?" | "Contains" | "member?" | "__contains__" => Some(Contains),
            "union" | "Union" => Some(Union),
            "intersection" => Some(Intersection),
            "difference" => Some(Difference),
            "symmetric_difference" => Some(SymDiff),
            "issubset" | "is_subset" | "subset?" => Some(IsSubset),
            "issuperset" | "is_superset" | "superset?" => Some(IsSuperset),
            "isdisjoint" | "is_disjoint" => Some(IsDisjoint),
            "update" | "extend" | "UnionWith" | "merge" => Some(Update),
            "copy" | "clone" | "dup" => Some(Collect),
            "clear" | "Clear" => Some(Clear),
            "iter" | "into_iter" | "values" => Some(Iter),
            "pop" => Some(PopItem),
            "forEach" | "each" => Some(Each),
            _ => None,
        } {
            return Some(f);
        }
    }
    if on & (NUM) != 0 {
        if let Some(f) = match name {
            "abs" => Some(Abs),
            "round" => Some(Round),
            "floor" => Some(Floor),
            "ceil" => Some(Ceil),
            "sqrt" => Some(Sqrt),
            "pow" => Some(Pow),
            "times" => Some(Times),
            "downto" => Some(Downto),
            "upto" => Some(Upto),
            "clamp" => Some(Clamp),
            "even?" => Some(Even),
            "odd?" => Some(Odd),
            "divmod" => Some(DivMod),
            "to_string" | "toString" | "to_s" | "ToString" => Some(TStr),
            "to_i" => Some(TInt),
            "to_f" => Some(TFloat),
            "chr" => Some(Chr),
            "min" if lang == Rust => Some(Min),
            "max" if lang == Rust => Some(Max),
            "clone" | "valueOf" | "to_owned" | "into" => Some(Identity),
            _ => None,
        } {
            return Some(f);
        }
    }
    if on & REGEX != 0 {
        return Some(match name {
            "match" => ReMatch,
            "fullmatch" => ReFull,
            "search" => ReSearch,
            "finditer" => ReFindIter,
            "findall" => ReFindAll,
            "sub" => ReSub,
            "split" => ReSplit,
            _ => return None,
        });
    }
    if on & MATCH != 0 {
        return Some(match name {
            "group" => MGroup,
            "groups" => MGroups,
            "start" => MStart,
            "end" => MEnd,
            "span" => MSpan,
            "groupdict" => MGroupDict,
            _ => return None,
        });
    }
    match (lang, name) {
        (_, "length" | "size" | "len" | "Length" | "Count" | "__len__") => Some(Len),
        (_, "empty" | "is_empty" | "empty?" | "isEmpty") => Some(IsEmpty),
        (_, "equal?") => Some(Same),
        (_, "==" | "eql?" | "equals" | "Equals") if !js => Some(OpEq),
        (_, "nil?" | "is_none") => Some(IsNull),
        (_, "is_some") => Some(NotNull),
        (_, "unwrap_or" | "value_or" | "unwrap_or_default") => Some(OrElse),
        (Rust, "unwrap" | "expect") => Some(Unwrap),
        (_, "freeze" | "itself" | "as_ref" | "as_mut" | "as_deref" | "borrow" | "begin_unchecked") => Some(Identity),
        (_, "is_a?" | "kind_of?" | "instance_of?") => Some(IsInstance),
        (Rust, "ok" | "iter" | "ok_or") => Some(Identity),
        _ => None,
    }
}

/// Names that say, alone, what the receiver is. `get`, `find` or `count` do not.
pub fn receiver(lang: Lang, name: &str) -> u16 {
    if lang == Swift {
        return crate::interp::swift::receiver(name);
    }
    if matches!(name, "extend" | "insert" | "sort" | "append" | "push" | "push_back" | "appendleft"
        | "popleft" | "forEach" | "each_with_index" | "unshift" | "flat_map" | "flatMap" | "iter")
    {
        return LIST;
    }
    if matches!(name, "items" | "keys" | "setdefault" | "contains_key" | "ContainsKey" | "key?" | "has_key?") {
        return MAP;
    }
    if matches!(name, "find" | "index" | "count" | "format" | "contains" | "includes" | "include?" | "Contains"
        | "replace" | "Replace" | "repeat" | "center" | "clone" | "into" | "to_s" | "toString" | "ToString" | "join" | "dup"
        | "indexOf" | "IndexOf" | "reverse" | "title" | "slice" | "to_string" | "to_owned" | "sub" | "concat" | "chars" | "lines"
        | "as_str" | "ord" | "String" | "valueOf" | "find_index" | "bytes" | "to_i" | "encode" | "partition" | "to_str" | "c_str")
    {
        return if name == "join" && lang == Python || name == "replace" { STR } else { 0 };
    }
    if method(lang, STR, name).is_some() && method(lang, 0, name).is_none() {
        return STR;
    }
    0
}

/// Free function or type `name`; `a.b` for a function of module `a`.
pub fn function(lang: Lang, name: &str) -> Option<F> {
    use F::*;
    if crate::jvm::is(lang) {
        return crate::jvm::function(lang, name);
    }
    Some(match lang {
        Java | Kotlin => return None,
        Python => match name {
            "str" => TStr,
            "int" => TInt,
            "float" => TFloat,
            "bool" => TBool,
            "list" => TList,
            "tuple" => TTuple,
            "set" | "frozenset" => TSet,
            "dict" | "collections.OrderedDict" => TDict,
            "bytes" => TBytes,
            "object" => TObject,
            "type" => TType,
            "len" | "operator.length_hint" => Len,
            "range" => Range,
            "enumerate" => Enumerate,
            "zip" => Zip,
            "sorted" => Sorted,
            "reversed" => Reversed,
            "min" => Min,
            "max" => Max,
            "sum" | "math.fsum" => Sum,
            "abs" | "math.fabs" => Abs,
            "any" => Any,
            "all" => All,
            "map" => MapRev,
            "filter" => FilterRev,
            "repr" | "ascii" => Repr,
            "isinstance" => IsInstance,
            "getattr" => GetAttr,
            "hasattr" => HasAttr,
            "setattr" => SetAttr,
            "callable" => Callable,
            "iter" => Iter,
            "next" => Next,
            "round" => Round,
            "divmod" => DivMod,
            "pow" | "math.pow" => Pow,
            "chr" => Chr,
            "ord" => Ord,
            "hash" => Hash,
            "typing.cast" | "cast" | "t.cast" => Cast,
            "math.floor" => Floor,
            "math.ceil" => Ceil,
            "math.trunc" => Trunc,
            "math.sqrt" => Sqrt,
            "math.gcd" => GcdF,
            "math.isnan" => IsNaN,
            "fractions.Fraction" => Fraction,
            "copy.copy" => Collect,
            "functools.reduce" => ReduceRev,
            "functools.partial" => Partial,
            "operator.itemgetter" => ItemGetter,
            "operator.attrgetter" => AttrGetter,
            "operator.add" => OpAdd,
            "operator.sub" => OpSub,
            "operator.mul" => OpMul,
            "operator.eq" => OpEq,
            "operator.ne" => OpNe,
            "operator.lt" => OpLt,
            "operator.le" => OpLe,
            "operator.gt" => OpGt,
            "operator.ge" => OpGe,
            "operator.not_" => OpNot,
            "itertools.count" => Cnt,
            "itertools.chain" => Chain,
            "itertools.chain.from_iterable" => ChainOf,
            "itertools.islice" => ISlice,
            "itertools.takewhile" => F::TakeWhile,
            "itertools.dropwhile" => F::DropWhile,
            "itertools.accumulate" => Accumulate,
            "itertools.groupby" => GroupBy,
            "itertools.zip_longest" => ZipLongest,
            "itertools.repeat" => RepeatV,
            "itertools.cycle" => Cycle,
            "itertools.pairwise" => Pairwise,
            "itertools.product" => Product,
            "collections.deque" => TList,
            "collections.Counter" => Counter,
            "collections.defaultdict" => DefaultDict,
            "dict.fromkeys" => FromKeys,
            "re.compile" => ReCompile,
            "re.match" => ReMatch,
            "re.fullmatch" => ReFull,
            "re.search" => ReSearch,
            "re.finditer" => ReFindIter,
            "re.findall" => ReFindAll,
            "re.sub" => ReSub,
            "re.split" => ReSplit,
            "re.escape" => ReEscape,
            _ => return None,
        },
        JavaScript | TypeScript => match name {
            "String" => TStr,
            "Number" | "parseFloat" | "Number.parseFloat" => TNumber,
            "Boolean" => TBool,
            "Array.from" | "Object.assign.copy" | "structuredClone" => Collect,
            "Array" => TList,
            "Array.isArray" => TList,
            "Set" => TSet,
            "Map" => TDict,
            "parseInt" | "Number.parseInt" => ParseInt,
            "isNaN" | "Number.isNaN" => IsNaN,
            "Math.abs" => Abs,
            "Math.floor" => Floor,
            "Math.ceil" => Ceil,
            "Math.trunc" => Trunc,
            "Math.sqrt" => Sqrt,
            "Math.pow" => Pow,
            "Math.min" => Min,
            "Math.max" => Max,
            "Object.keys" => Keys,
            "Object.values" => Values,
            "Object.entries" => Items,
            _ => return None,
        },
        Go => match name {
            "len" => Len,
            "append" => PushNew,
            "min" => Min,
            "max" => Max,
            "string" => TStr,
            "int" | "int64" | "int32" => TInt,
            "float64" => TFloat,
            "delete" => Delete,
            "strings.Join" => JoinRev,
            "strings.Split" => Split,
            "strings.ToUpper" => Upper,
            "strings.ToLower" => Lower,
            "strings.TrimSpace" => Strip,
            "strings.Contains" => Contains,
            "strings.HasPrefix" => StartsWith,
            "strings.HasSuffix" => EndsWith,
            "strings.Index" => Find,
            "strings.LastIndex" => RFind,
            "strings.ReplaceAll" => Replace,
            "strings.Repeat" => Repeat,
            "strings.TrimPrefix" => RemovePrefix,
            "strings.TrimSuffix" => RemoveSuffix,
            "url.QueryEscape" => QueryEscape,
            "url.PathEscape" => PathEscape,
            "strconv.Itoa" => TStr,
            "math.Abs" => Abs,
            "math.Floor" => Floor,
            "math.Ceil" => Ceil,
            "math.Sqrt" => Sqrt,
            "math.Max" => Max,
            "math.Min" => Min,
            "sort.Ints" | "sort.Strings" | "slices.Sort" => Sort,
            "slices.Contains" => Contains,
            "slices.Index" => IndexOf,
            "slices.Reverse" => Reverse,
            "fmt.Sprintf" => Printf,
            "errors.New" | "fmt.Errorf" => NewErr,
            _ => return None,
        },
        Php => match name {
            "count" | "sizeof" | "strlen" | "mb_strlen" => Len,
            "implode" | "join" => Join,
            "explode" => SplitRev,
            "strtoupper" | "mb_strtoupper" => Upper,
            "strtolower" | "mb_strtolower" => Lower,
            "trim" => Strip,
            "ltrim" => LStrip,
            "rtrim" => RStrip,
            "ucfirst" => Capitalize,
            "str_repeat" => Repeat,
            "str_contains" => Contains,
            "str_starts_with" => StartsWith,
            "str_ends_with" => EndsWith,
            "strrev" => Reversed,
            "array_push" => Push,
            "array_pop" => Pop,
            "array_shift" => PopFront,
            "array_unshift" => PushFront,
            "array_merge" => Concat,
            "array_keys" => Keys,
            "array_values" => Values,
            "array_sum" => Sum,
            "array_reverse" => Reversed,
            "array_unique" => Uniq,
            "array_map" => MapRev,
            "array_filter" => Filter,
            "array_reduce" => Reduce,
            "sort" => Sort,
            "abs" => Abs,
            "min" => Min,
            "max" => Max,
            "floor" => Floor,
            "ceil" => Ceil,
            "round" => Round,
            "sqrt" => Sqrt,
            "intdiv" => IntDivF,
            "ksort" => KSort,
            "strpos" | "mb_strpos" => StrPos,
            "in_array" => InArray,
            "array_key_exists" => HasRev,
            "substr" | "mb_substr" => SubstrLen,
            "strval" => TStr,
            "intval" => ParseInt,
            "is_null" => IsNull,
            "sprintf" => Printf,
            "ord" => Ord,
            "chr" => Chr,
            _ => return None,
        },
        Swift => return crate::interp::swift::function(name),
        Rust => match name {
            "Vec.new" | "Vec.with_capacity" | "VecDeque.new" | "vec" => TList,
            "String.new" => TStr,
            "String.with_capacity" => NewStr,
            "String.from" => Identity,
            "Err" => NewErr,
            "HashMap.new" | "BTreeMap.new" => TDict,
            "HashSet.new" | "BTreeSet.new" => TSet,
            "Some" | "Ok" | "Box.new" | "Rc.new" | "Arc.new" => Identity,
            "std.cmp.max" | "cmp.max" | "max" => Max,
            "std.cmp.min" | "cmp.min" | "min" => Min,
            _ => return None,
        },
        C | Cpp => match name {
            "strlen" => Len,
            "abs" | "fabs" | "std.abs" | "labs" => Abs,
            "floor" | "std.floor" => Floor,
            "ceil" | "std.ceil" => Ceil,
            "sqrt" | "std.sqrt" => Sqrt,
            "pow" | "std.pow" => Pow,
            "std.max" | "max" => Max,
            "std.min" | "min" => Min,
            "std.to_string" => TStr,
            "std.move" | "std.forward" => Identity,
            "std.string" => TStr,
            _ => return None,
        },
        CSharp => match name {
            "Math.Abs" => Abs,
            "Math.Max" => Max,
            "Math.Min" => Min,
            "Math.Floor" => Floor,
            "Math.Ceiling" => Ceil,
            "Math.Sqrt" => Sqrt,
            "Math.Pow" => Pow,
            "string.Join" | "String.Join" => Join,
            "string.IsNullOrEmpty" | "String.IsNullOrEmpty" => IsEmpty,
            "List" => TList,
            "HashSet" => TSet,
            "Dictionary" => TDict,
            "Convert.ToString" => TStr,
            "Convert.ToInt32" | "int.Parse" => TInt,
            _ => return None,
        },
        Ruby => match name {
            "Integer" => TInt,
            "Float" => TFloat,
            "String" => TStr,
            "Array" => TList,
            "Hash" => TDict,
            "Hash.new" => TDict,
            "Array.new" => TList,
            "Set.new" => TSet,
            "Math.sqrt" => Sqrt,
            "format" | "sprintf" => Printf,
            "loop" => Forever,
            "lambda" | "proc" | "Proc.new" => Identity,
            _ => return None,
        },
    })
}

/// Kind tested by `isinstance(x, T)` for a type of the library.
pub fn kind_of(f: F) -> Option<u16> {
    Some(match f {
        F::TStr | F::NewStr => STR,
        F::TInt => INT | BOOL,
        F::TFloat => FLOAT,
        F::TNumber => INT | FLOAT,
        F::TBool => BOOL,
        F::TList => LIST,
        F::TTuple => TUPLE,
        F::TSet => SET,
        F::TDict => MAP,
        F::TBytes => BYTES,
        F::TObject => u16::MAX,
        _ => return None,
    })
}
