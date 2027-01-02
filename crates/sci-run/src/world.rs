//! The invented world: every unknown value is an access path, and what it holds
//! is a pure function of (world number, path, what is known of its type). Both
//! runs therefore read the same world without sharing anything mutable.
use crate::value::{Name, V};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub type PathId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum P {
    Param(u16),
    /// The receiver, in languages where it is not a parameter.
    This,
    Global(Name),
    /// Attribute; the last field counts the effects its root went through.
    Attr(PathId, Name, u32),
    /// Lookup by a key, known by its hash.
    Item(PathId, u64, u32),
    /// Element of a sequence.
    Elem(PathId, u32),
    /// Element of a tuple: each position has its own type.
    Field(PathId, u32),
    /// `i`-th key of a map.
    Key(PathId, u32),
    /// Answer of an unknown call: callee, arguments, state.
    Call(PathId, u64, u32),
    Exc(Name),
}

/// What a path may hold.
pub mod kind {
    pub const BOOL: u16 = 1;
    pub const INT: u16 = 1 << 1;
    pub const FLOAT: u16 = 1 << 2;
    pub const STR: u16 = 1 << 3;
    pub const BYTES: u16 = 1 << 4;
    pub const LIST: u16 = 1 << 5;
    pub const TUPLE: u16 = 1 << 6;
    pub const SET: u16 = 1 << 7;
    pub const MAP: u16 = 1 << 8;
    pub const OBJ: u16 = 1 << 9;
    pub const NUM: u16 = BOOL | INT | FLOAT;
    pub const SEQ: u16 = LIST | TUPLE | SET | MAP;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hint {
    pub kinds: u16,
    pub arity: u8,
    /// Compared with null, or declared optional.
    pub null: bool,
    /// Used as a condition.
    pub truth: bool,
    pub unsigned: bool,
    /// `kinds` was declared by an annotation: inference may not remove from it.
    pub declared: bool,
    /// Passed as `*args`: always a sequence.
    pub variadic: bool,
}

struct Path {
    node: P,
    hash: u64,
    shape: PathId,
    root: PathId,
}

pub fn mix(a: u64, b: u64) -> u64 {
    let mut z = (a ^ b.rotate_left(29)).wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(b);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

pub fn hash_str(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

#[derive(Default)]
pub struct Names {
    list: Vec<Rc<str>>,
    known: HashMap<Rc<str>, Name>,
}

impl Names {
    pub fn id(&mut self, s: &str) -> Name {
        if let Some(n) = self.known.get(s) {
            return *n;
        }
        let rc: Rc<str> = s.into();
        self.list.push(rc.clone());
        self.known.insert(rc, self.list.len() as Name - 1);
        self.list.len() as Name - 1
    }
    pub fn text(&self, n: Name) -> Rc<str> {
        self.list.get(n as usize).cloned().unwrap_or_else(|| "".into())
    }
}

/// Constants worth trying: written in the functions, or compared at run time.
#[derive(Default, Clone)]
pub struct Pool {
    pub ints: Vec<i128>,
    pub strs: Vec<Rc<str>>,
}

const POOL: usize = 64;
/// Out of twice as many worlds, so many follow from one another.
const GROUP: u64 = 4;

impl Pool {
    pub fn int(&mut self, i: i128) {
        if i.unsigned_abs() < 1 << 40 {
            self.ints.retain(|j| *j != i);
            self.ints.push(i);
            if self.ints.len() > POOL {
                self.ints.remove(0);
            }
        }
    }
    pub fn str(&mut self, s: &str) {
        if s.len() <= 64 {
            self.strs.retain(|t| &**t != s);
            self.strs.push(s.into());
            if self.strs.len() > POOL {
                self.strs.remove(0);
            }
        }
    }
}

/// Mostly the last values: what the previous world just looked for.
fn recent<T>(pool: &[T], pick: usize) -> &T {
    let back = if pick.is_multiple_of(4) { pick / 4 } else { pick / 4 % 5 };
    &pool[pool.len() - 1 - back % pool.len()]
}

#[derive(Default)]
pub struct World {
    seed: u64,
    number: u64,
    paths: Vec<Path>,
    known: HashMap<P, PathId>,
    hints: HashMap<PathId, Hint>,
    /// Values each shape was compared with, usable from the next world on.
    wanted: HashMap<PathId, Pool>,
    fresh: Vec<(PathId, V)>,
    /// Keys looked for in vain: container, position after its last item, item, key.
    missed: Vec<(PathId, usize, PathId, V)>,
    /// What this world changes to the one before, see `next`.
    fixed: HashMap<PathId, V>,
    grown: HashMap<PathId, usize>,
    pub mined: Pool,
    pub mined_next: Pool,
    /// Text of the hashed keys and arguments, to show a counterexample.
    texts: HashMap<u64, Rc<str>>,
    /// How long every collection of the outside is, when a size is measured.
    pub forced: Option<usize>,
    /// Exception types the functions handle: unknown calls may raise them.
    pub raised: Vec<Rc<str>>,
}

impl World {
    pub fn new(seed: u64) -> World {
        World { seed, ..World::default() }
    }

    pub fn path(&mut self, p: P, names: &Names) -> PathId {
        if let Some(id) = self.known.get(&p) {
            return *id;
        }
        let named = |n: Name| hash_str(&names.text(n));
        let up = |id: PathId| &self.paths[id as usize];
        let (hash, parent) = match p {
            P::Param(i) => (mix(1, i as u64), None),
            P::This => (mix(2, 0), None),
            P::Global(n) => (mix(3, named(n)), None),
            P::Attr(q, n, e) => (mix(mix(up(q).hash, 4 + e as u64 * 16), named(n)), Some(q)),
            P::Item(q, k, e) => (mix(mix(up(q).hash, 5 + e as u64 * 16), k), Some(q)),
            P::Elem(q, i) => (mix(mix(up(q).hash, 6), i as u64), Some(q)),
            P::Field(q, i) => (mix(mix(up(q).hash, 7), i as u64), Some(q)),
            P::Key(q, i) => (mix(mix(up(q).hash, 8), i as u64), Some(q)),
            P::Call(q, a, s) => (mix(mix(up(q).hash, 9 + s as u64 * 16), a), Some(q)),
            P::Exc(n) => (mix(10, named(n)), None),
        };
        // Elements of one list, answers of one function: one type for all.
        let above = parent.map(|q| up(q).shape);
        let shape = match (p, above) {
            (P::Attr(_, n, _), Some(s)) => Some(P::Attr(s, n, 0)),
            (P::Item(_, k, _), Some(s)) => Some(P::Item(s, k, 0)),
            (P::Elem(..), Some(s)) => Some(P::Elem(s, 0)),
            (P::Field(_, i), Some(s)) => Some(P::Field(s, i)),
            (P::Key(..), Some(s)) => Some(P::Key(s, 0)),
            (P::Call(..), Some(s)) => Some(P::Call(s, 0, 0)),
            _ => None,
        };
        let root = parent.map(|q| up(q).root);
        let shape = shape.filter(|s| *s != p).map(|s| self.path(s, names));
        let id = self.paths.len() as PathId;
        self.paths.push(Path { node: p, hash, shape: shape.unwrap_or(id), root: root.unwrap_or(id) });
        self.known.insert(p, id);
        id
    }

    pub fn node(&self, id: PathId) -> P {
        self.paths[id as usize].node
    }
    /// The path with neither the item nor the moment it was read.
    pub fn shape(&self, id: PathId) -> PathId {
        self.paths[id as usize].shape
    }
    pub fn hash(&self, id: PathId) -> u64 {
        self.paths[id as usize].hash
    }
    pub fn root(&self, id: PathId) -> PathId {
        self.paths[id as usize].root
    }
    pub fn hint(&self, id: PathId) -> Hint {
        self.hints.get(&self.paths[id as usize].shape).copied().unwrap_or_default()
    }
    /// `true` when this taught something new: the run must start again.
    pub fn learn(&mut self, id: PathId, change: impl FnOnce(&mut Hint)) -> bool {
        let hint = self.hints.entry(self.paths[id as usize].shape).or_default();
        let before = *hint;
        change(hint);
        *hint != before
    }

    /// Every guess about `id` led to a type error: it is an object nobody knows.
    /// False when it already was.
    pub fn give_up(&mut self, id: PathId) -> bool {
        let object = Hint { kinds: kind::OBJ, declared: true, ..Hint::default() };
        self.learn(id, |h| *h = Hint { null: h.null, ..object })
    }

    /// This world reads `id` as `v`, whatever the pool would pick.
    pub fn fix(&mut self, id: PathId, v: V) {
        self.fixed.insert(id, v);
    }
    /// `id` was compared with `v`: worth trying in a later world.
    pub fn want(&mut self, id: PathId, v: &V) {
        if self.fresh.len() < 4096 && matches!(v, V::Int(_) | V::Str(_)) {
            self.fresh.push((id, v.clone()));
        }
    }
    /// `v` was looked for in the container `id`, of keys or of elements.
    pub fn miss(&mut self, id: PathId, keys: bool, v: &V, names: &Names) {
        if self.missed.len() < 256 && matches!(v, V::Int(_) | V::Str(_)) {
            let n = self.length(id);
            let item = self.path(if keys { P::Key(id, n as u32) } else { P::Elem(id, n as u32) }, names);
            self.want(item, v);
            self.missed.push((id, n, item, v.clone()));
        }
    }

    /// Move to world `number`. Half of them are free. The others come in
    /// groups: each keeps the one before and makes one comparison that failed
    /// there succeed, which is how two values that must agree ever do.
    pub fn next(&mut self, number: u64) {
        let free = number % (2 * GROUP) < GROUP;
        self.number = if free { number } else { number - number % GROUP };
        if free || number.is_multiple_of(GROUP) {
            self.fixed.clear();
            self.grown.clear();
        } else {
            self.advance(number);
        }
        self.missed.clear();
        for (id, v) in std::mem::take(&mut self.fresh) {
            let pool = self.wanted.entry(self.paths[id as usize].shape).or_default();
            match v {
                V::Int(i) => pool.int(i),
                V::Str(s) => pool.str(&s),
                _ => {}
            }
        }
        let next = std::mem::take(&mut self.mined_next);
        next.ints.iter().for_each(|i| self.mined.int(*i));
        next.strs.iter().for_each(|s| self.mined.str(s));
    }

    fn advance(&mut self, number: u64) {
        let open = |w: &World, id: PathId, v: &V| match v {
            V::Int(i) => w.int(id, false) != *i,
            V::Str(s) => w.string(id) != *s,
            _ => false,
        };
        let mut seen = HashSet::new();
        let mut options: Vec<(Option<(PathId, usize)>, PathId, V)> = Vec::new();
        for (container, n, item, v) in &self.missed {
            let there = |i: u32| {
                let p = if matches!(self.node(*item), P::Key(..)) { P::Key(*container, i) } else { P::Elem(*container, i) };
                self.known.get(&p).is_some_and(|q| !open(self, *q, v))
            };
            if (0..*n as u32).any(there) {
                continue;
            }
            if seen.insert((*item, format!("{v:?}"))) {
                options.push((Some((*container, *n)), *item, v.clone()));
            }
        }
        for (id, v) in &self.fresh {
            if seen.insert((*id, format!("{v:?}"))) && open(self, *id, v) {
                options.push((None, *id, v.clone()));
            }
        }
        if options.is_empty() {
            return;
        }
        let r = mix(mix(self.seed, number), 0x0ddb);
        let (grow, id, v) = options.swap_remove((r >> 8) as usize % options.len());
        if let Some((container, n)) = grow {
            self.grown.insert(container, n + 1);
        }
        let v = match v {
            V::Int(i) if grow.is_none() => V::Int(i + [0, 0, 1, -1][(r >> 40) as usize % 4]),
            v => v,
        };
        self.fixed.insert(id, v);
    }

    pub fn text(&mut self, hash: u64, text: &str) {
        self.texts.entry(hash).or_insert_with(|| sci_uast::cut(text, 61).into());
    }

    /// Random bits of `id` in this world. Neighbouring worlds share more than
    /// half of their values: what one world learned by comparing (`"a_2"` is
    /// looked up when the name is `"a"`) is useful in the next.
    pub fn roll(&self, id: PathId, salt: u64) -> u64 {
        let own = mix(self.hash(id), self.seed);
        let mut era = self.number;
        while era > 0 && !era.is_multiple_of(8) && mix(own, era) % 100 >= 45 {
            era -= 1;
        }
        mix(mix(own, era ^ 0x5bd1_e995), salt)
    }
    /// The same, for a decision about a whole world.
    pub fn roll_world(&self, salt: u64) -> u64 {
        mix(mix(self.seed, self.number), salt)
    }

    /// A collection or a number whose size is being measured.
    pub fn is_large(&self, id: PathId) -> bool {
        self.forced.is_some() && !self.inner(id)
    }

    /// Part of an element: `row.cells` does not grow with the rows.
    fn inner(&self, mut id: PathId) -> bool {
        loop {
            id = match self.node(id) {
                P::Elem(..) | P::Key(..) | P::Item(..) => return true,
                P::Attr(q, ..) | P::Field(q, _) | P::Call(q, ..) => q,
                _ => return false,
            };
        }
    }

    pub fn int(&self, id: PathId, unsigned: bool) -> i128 {
        if let Some(n) = self.forced {
            // Elements all differ, so that a search reads the whole list.
            return if self.inner(id) { (self.hash(id) % 1_000_003) as i128 } else { n as i128 };
        }
        if let Some(V::Int(i)) = self.fixed.get(&id) {
            return if unsigned { (*i).max(0) } else { *i };
        }
        let r = self.roll(id, 11);
        let (kind, pick) = (r % 100, (r >> 8) as usize);
        let near = |i: i128| i + [0, 0, 1, -1][(r >> 40) as usize % 4];
        let pool = self.wanted.get(&self.paths[id as usize].shape).filter(|p| !p.ints.is_empty());
        let out = match pool {
            Some(p) if kind < 40 => near(*recent(&p.ints, pick)),
            _ if kind < 58 && !self.mined.ints.is_empty() => {
                near(self.mined.ints[pick % self.mined.ints.len()])
            }
            _ if kind < 90 => [0, 1, 2, 3, 4, 5, -1, -2][pick % 8],
            // Where a type of the machine, a unit or a format ends.
            _ if kind < 95 => {
                const EDGES: [i128; 16] = [
                    99, 127, 128, 255, 256, 999, 1_000, 1_024, 32_768, 65_535, 65_536, 1_000_000, (1 << 31) - 1, 1 << 31, 1 << 32, (1 << 53) + 1,
                ];
                let edge = EDGES[pick % EDGES.len()];
                if (r >> 40).is_multiple_of(4) { -edge } else { edge }
            }
            _ => (pick % 200) as i128 - 60,
        };
        if unsigned { out.max(0) } else { out }
    }

    pub fn string(&self, id: PathId) -> Rc<str> {
        if let Some(n) = self.forced {
            let h = self.hash(id);
            if self.inner(id) {
                return format!("k{:x}", h % 1_000_003).into();
            }
            let sep = self.mined.strs.iter().find(|s| s.len() <= 2 && !s.is_empty() && !s.chars().any(char::is_alphanumeric));
            let sep = sep.map_or(" ", |s| s);
            return (0..n as u64).map(|i| format!("w{:x}", mix(h, i) % 1_000_003)).collect::<Vec<_>>().join(sep).into();
        }
        if let Some(V::Str(s)) = self.fixed.get(&id) {
            return s.clone();
        }
        let r = self.roll(id, 12);
        let (kind, pick) = (r % 100, (r >> 8) as usize);
        let pool = self.wanted.get(&self.paths[id as usize].shape).filter(|p| !p.strs.is_empty());
        match pool {
            Some(p) if kind < 45 => {
                let s = recent(&p.strs, pick);
                // What is compared after a clean-up of the input.
                return match (r >> 40) % 24 {
                    0 => s.to_uppercase().into(),
                    1 => format!(" {s}").into(),
                    2 => format!("{s}\n").into(),
                    _ => s.clone(),
                };
            }
            _ if kind < 58 && !self.mined.strs.is_empty() => {
                let s = &self.mined.strs[pick % self.mined.strs.len()];
                return match (r >> 40) % 6 {
                    0 => s.to_lowercase().into(),
                    1 => s.to_uppercase().into(),
                    2 => format!(" {s}").into(),
                    _ => s.clone(),
                };
            }
            _ => {}
        }
        // A few fragments per world, so that independent strings meet.
        const BITS: [&str; 20] =
            ["a", "b", " ", "A", "1", "ab", "\n", "_", ".", "é", "0", "a b", "-", "x", ",", "世", "ß", "İ", "٣", "😀"];
        let fragment = |i: u64| -> Rc<str> {
            let f = self.roll_world(100 + i);
            let own: Vec<&Rc<str>> =
                self.mined.strs.iter().filter(|s| !s.is_empty() && s.len() <= 12).collect();
            if f.is_multiple_of(2) && !own.is_empty() {
                own[(f >> 8) as usize % own.len()].clone()
            } else {
                BITS[(f >> 8) as usize % BITS.len()].into()
            }
        };
        let mut out = String::new();
        for i in 0..[0, 1, 1, 2, 2, 3, 4, 6][(r >> 32) as usize % 8] {
            out.push_str(&fragment(mix(r, i) % 3));
        }
        out.into()
    }

    pub fn length(&self, id: PathId) -> usize {
        if let Some(n) = self.forced {
            return if self.inner(id) { 3 } else { n };
        }
        if let Some(n) = self.grown.get(&id) {
            return *n;
        }
        let r = self.roll(id, 13);
        let small: Vec<i128> =
            self.mined.ints.iter().copied().filter(|i| (0..=8).contains(i)).collect();
        if r % 100 < 20 && !small.is_empty() {
            return small[(r >> 8) as usize % small.len()] as usize;
        }
        [0, 1, 1, 2, 2, 3, 3, 4][(r >> 16) as usize % 8]
    }

    /// A readable access path: `users[0].name`, `load(path)`.
    pub fn show(&self, id: PathId, names: &Names, params: &[String]) -> String {
        self.shown(id, names, params, 0)
    }

    fn shown(&self, id: PathId, names: &Names, params: &[String], depth: u32) -> String {
        // `x = x.next` in a loop makes paths of any length.
        if depth > 12 {
            return "…".into();
        }
        let key = |k: u64| self.texts.get(&k).map_or("?".into(), |t| t.to_string());
        let up = |q: PathId| self.shown(q, names, params, depth + 1);
        match self.node(id) {
            P::Param(i) => params.get(i as usize).cloned().unwrap_or_else(|| format!("arg{i}")),
            P::This => "this".into(),
            P::Global(n) => names.text(n).to_string(),
            P::Attr(q, n, _) => format!("{}.{}", up(q), names.text(n)),
            P::Item(q, k, _) => format!("{}[{}]", up(q), key(k)),
            P::Elem(q, i) | P::Field(q, i) => format!("{}[{i}]", up(q)),
            P::Key(q, i) => format!("{}.key{i}", up(q)),
            P::Call(q, a, _) => format!("{}({})", up(q), key(a)),
            P::Exc(n) => names.text(n).to_string(),
        }
    }
}
