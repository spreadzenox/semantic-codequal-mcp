//! What a function costs when its inputs grow. The inputs of the invented
//! world take a given size, and the machine counts, by class, the work that
//! hides inside the operations of the library.
use crate::interp::{Args, M};
use crate::library::F;
use crate::value::{Obj, Res, Stop, V};
use crate::{identity, setup, Budget, Side};
use sci_uast::{Lang, NodeId};
use serde::Serialize;

/// Work of one run, in units that each take their own time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Work {
    /// Expressions and statements evaluated.
    pub steps: u64,
    /// Elements compared or visited by a library operation.
    pub scanned: u64,
    /// Elements of a list copied or moved.
    pub copied: u64,
    /// Entries put in a new set or map.
    pub hashed: u64,
    /// Bytes of text copied.
    pub bytes: u64,
    /// Calls to functions nobody knows.
    pub asked: u64,
    /// Times the watched expression ran.
    pub visits: u64,
}

#[derive(Default)]
pub struct Meter {
    pub work: Work,
    watch: Option<(u8, NodeId)>,
}

impl M<'_> {
    /// How many of a hundred invented answers are null, or true. A long loop
    /// ends early if one turn in four fails: when measuring, whole worlds lean
    /// to one side.
    pub(crate) fn share(&self, salt: u64, usual: u64) -> u64 {
        if self.meter.is_none() {
            return usual;
        }
        [0, 50, 100][(self.world.roll_world(salt) % 3) as usize]
    }

    pub(crate) fn seen(&mut self, prog: u8, n: NodeId) {
        self.met.add(prog, n);
        if let Some(m) = &mut self.meter {
            m.work.steps += 1;
            if m.watch == Some((prog, n)) {
                m.work.visits += 1;
            }
        }
    }

    pub(crate) fn scanned(&mut self, n: usize) {
        if let Some(m) = &mut self.meter {
            m.work.scanned += n as u64;
        }
    }

    pub(crate) fn asked(&mut self) {
        if let Some(m) = &mut self.meter {
            m.work.asked += 1;
        }
    }

    pub(crate) fn built(&mut self, obj: &Obj) {
        let Some(m) = &mut self.meter else { return };
        match obj {
            Obj::List(v) | Obj::Tuple(v) => m.work.copied += v.len() as u64,
            Obj::Set(v) => m.work.hashed += v.len() as u64,
            Obj::Map(v, _) => m.work.hashed += v.len() as u64,
            _ => {}
        }
    }

    /// `{ ...o }` puts each entry of `o` in a new object.
    pub(crate) fn spread(&mut self, n: usize) {
        if let Some(m) = &mut self.meter {
            m.work.hashed += n as u64;
        }
    }

    pub(crate) fn joined(&mut self, bytes: usize) {
        if let Some(m) = &mut self.meter {
            // The others extend the text in place, or join it when it is read.
            if matches!(self.r.lang, Lang::Go | Lang::CSharp | Lang::Java | Lang::Kotlin | Lang::Swift | Lang::Ruby | Lang::Cpp) {
                m.work.bytes += bytes as u64;
            }
        }
    }

    /// `strlen` reads the text to its end.
    pub(crate) fn walked(&mut self, f: F, args: &Args, site: NodeId) {
        if f != F::Len || !matches!(self.r.lang, Lang::C | Lang::Cpp) {
            return;
        }
        let tree = self.progs[self.run.at.0 as usize].tree;
        let named = (site as usize) < tree.nodes.len() && tree.child(site, sci_uast::Role::Callee).is_some_and(|c| tree.name(c) == "strlen");
        if let (true, Some(Ok(V::Str(s))), Some(m)) = (named, args.pos.first().map(|v| self.look(v)), &mut self.meter) {
            m.work.bytes += s.len() as u64;
        }
    }

    /// The text was extended where it is.
    pub(crate) fn in_place(&mut self, before: Option<Work>) {
        if let (Some(m), Some(b)) = (&mut self.meter, before) {
            m.work.bytes = b.bytes;
        }
    }

    /// Work so far; `None` when nobody measures.
    pub(crate) fn before(&self) -> Option<Work> {
        self.meter.as_ref().map(|m| m.work)
    }

    /// Length of the list `f` works on, before it changes it.
    pub(crate) fn before_size(&mut self, f: F, args: &Args) -> Option<u64> {
        let on = self.look(args.pos.get((f == F::InArray) as usize)?).ok()?;
        match on {
            V::Ref(id) => match self.obj(id) {
                Obj::List(v) | Obj::Tuple(v) => Some(v.len() as u64),
                _ => None,
            },
            _ => None,
        }
    }

    /// Replaces what the interpreter did by what the library of the language does.
    pub(crate) fn charge(&mut self, before: Option<Work>, f: F, args: &Args, n: Option<u64>) {
        use F::*;
        let Some(before) = before else { return };
        let list = n.is_some();
        let n = n.unwrap_or(0);
        let at_start = |m: &Self, i: usize| matches!(args.pos.get(i), Some(V::Int(0))) || i == 0 && m.r.lang != Lang::Ruby;
        let head_moves = matches!(self.r.lang, Lang::Php | Lang::JavaScript | Lang::TypeScript);
        let (scanned, copied) = match f {
            Push | PushNew | Get | SetKey | Has | HasRev | Add | Discard | Len | IsEmpty | First | Last | Delete | PopKey | SetDefault => (0, 0),
            Pop if args.pos.len() == 1 || !at_start(self, 1) => (0, 0),
            Pop | RemoveAt => (0, n),
            Insert if at_start(self, 1) => (0, n),
            PopFront => (0, if head_moves { n } else { 0 }),
            PushFront => (0, if self.r.lang == Lang::Python { 0 } else { n }),
            IndexOf | Index | Remove | Count | InArray if list || f == InArray => (n, 0),
            Sort => (n * u64::from(64 - n.leading_zeros()), 0),
            _ => return,
        };
        if let Some(m) = &mut self.meter {
            let visits = m.work.visits;
            m.work = Work { scanned: before.scanned + scanned, copied: before.copied + copied, visits, ..before };
        }
    }
}

/// The work of two versions of a function in the same worlds, for each size.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Growth {
    pub sizes: Vec<usize>,
    pub first: Vec<Work>,
    pub second: Vec<Work>,
}

/// Runs `a`, and `b` when given, on inputs of each size. `watch` is a node of
/// `a`; a world where it is not reached says nothing.
pub fn grow(a: Side<'_>, b: Option<Side<'_>>, watch: NodeId, sizes: &[usize], budget: &Budget) -> Result<Growth, String> {
    let run = || {
        let given = identity(a, b.unwrap_or(a));
        let mut s = setup(a, b.unwrap_or(a), &given, None, false, budget);
        let mut why = String::from("never reached");
        let mut all: Vec<(bool, Growth)> = Vec::new();
        for world in 0..budget.worlds as u64 {
            if s.m.spent > budget.total {
                break;
            }
            let mut out = Growth { sizes: sizes.to_vec(), ..Growth::default() };
            let mut cut = None;
            // The largest first: it settles the types.
            for size in sizes.iter().rev() {
                match both(&mut s, world, *size, watch, b.is_some(), budget.total) {
                    Ok((x, y, raised)) => {
                        cut = cut.or(raised);
                        out.first.insert(0, x);
                        out.second.extend(y);
                    }
                    Err(e) => {
                        why = e;
                        break;
                    }
                }
            }
            out.second.reverse();
            if out.first.len() == sizes.len() && out.first.last().is_some_and(|w| w.visits > 1) {
                all.push((cut.is_some(), out));
            } else if let Some(r) = cut {
                why = format!("never reached, after {r}");
            }
            if all.iter().filter(|(cut, g)| !cut && grows(g)).count() >= 5 {
                break;
            }
        }
        // A run that raised says less than one that went to its end.
        if all.iter().any(|(cut, _)| !cut) {
            all.retain(|(cut, _)| !cut);
        }
        // Nor does one that left the loop at once.
        if all.iter().any(|(_, g)| grows(g)) {
            all.retain(|(_, g)| grows(g));
        }
        all.sort_by_key(|(_, g)| g.first.last().map_or(0, |w| w.visits));
        let middle = all.len() / 2;
        all.into_iter().nth(middle).map(|(_, g)| g).ok_or(why)
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|_| Err("internal error".into()))
}

/// The watched expression runs more often for more elements.
fn grows(g: &Growth) -> bool {
    matches!((g.first.first(), g.first.last()), (Some(a), Some(b)) if b.visits >= 2 * a.visits.max(1))
}

fn both(s: &mut crate::Setup<'_>, world: u64, size: usize, watch: NodeId, two: bool, total: u64) -> Result<(Work, Option<Work>, Option<String>), String> {
    'again: for _ in 0..200 {
        if s.m.spent > total {
            break;
        }
        s.m.world.next(world);
        s.m.world.forced = Some(size);
        let mut out = [None, None];
        let mut raised = None;
        for side in 0..1 + two as usize {
            s.m.run = Default::default();
            s.m.meter = Some(Box::new(Meter { work: Work::default(), watch: (side == 0).then_some((0, watch)) }));
            let values = s.given[side].iter().map(|(p, path, _)| (*p, path.map(V::Sym))).collect();
            let end: Res<V> = s.m.start(side as u8, values);
            match end {
                Ok(_) | Err(Stop::Jump(_)) => {}
                // It went as far as it could: what was done still counts.
                Err(Stop::Raise(r)) if !r.domain => raised = Some(r.ty.to_string()),
                Err(Stop::Raise(r)) => return Err(format!("raises {}", r.ty)),
                Err(Stop::Restart) => continue 'again,
                Err(Stop::Limit(w)) => return Err(format!("limit: {w}")),
                Err(Stop::Unsupported(w)) => return Err(w),
            }
            out[side] = s.m.meter.take().map(|m| m.work);
        }
        let [Some(a), b] = out else { return Err("nothing measured".into()) };
        return Ok((a, b, raised));
    }
    Err("too long to settle".into())
}
