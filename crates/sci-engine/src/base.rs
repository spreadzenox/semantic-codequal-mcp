//! The search as of some moment, on disk and ready to use: a process that
//! lives for one question must not build an index for it. What changed since
//! is laid over it, with the same answers to the last digit; it is made again
//! once that is a sixteenth of the project.
use crate::record::Function;
use crate::store::{self, Key, Part, Places, Seen};
use crate::{Engine, Functions, Listed, Outline, State};
use sci_find::packed::Packed;
use sci_find::terms::Terms;
use sci_find::{Index, Weights, GONE};
use sci_meaning::Meaning;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// Files changed that are never worth making it again.
const FEW: usize = 64;

pub struct Base {
    files: Vec<Held>,
    packed: Arc<Packed>,
    /// Of each document, one after the other.
    meanings: Vec<u8>,
    /// Number of the file of records it was made from.
    from: u64,
}

struct Held {
    path: String,
    key: Key,
    outline: Arc<Outline>,
}

#[derive(Serialize, Deserialize)]
struct Head {
    version: u32,
    files: Vec<(String, Key, Outline)>,
    /// Bytes of the meanings; the postings follow.
    meanings: usize,
}

impl Base {
    /// As saved, with where the records are.
    pub fn load(path: &Path) -> Option<(Self, Places)> {
        let bytes = store::load(path)?;
        let (places, rest): (Places, _) = postcard::take_from_bytes(&bytes).ok()?;
        let (head, rest): (Head, _) = postcard::take_from_bytes(rest).ok()?;
        let (meanings, packed) = rest.split_at_checked(head.meanings)?;
        let packed = Packed::decode(packed)?;
        let files = head.files.into_iter().map(|(path, key, outline)| Held { path, key, outline: outline.into() });
        let out = Self {
            files: files.collect(),
            packed: packed.into(),
            meanings: meanings.to_vec(),
            from: places.id,
        };
        let docs: usize = out.files.iter().map(|f| f.outline.functions.len()).sum();
        let whole = docs == out.packed.lengths.len() && docs * sci_meaning::BYTES == out.meanings.len();
        (head.version == crate::record::VERSION && whole).then_some((out, places))
    }

    fn save(&self, path: &Path, places: &Places) -> std::io::Result<()> {
        let head = Head {
            version: crate::record::VERSION,
            files: self.files.iter().map(|f| (f.path.clone(), f.key, (*f.outline).clone())).collect(),
            meanings: self.meanings.len(),
        };
        let mut bytes = postcard::to_stdvec(places).expect("plain data");
        bytes.extend(postcard::to_stdvec(&head).expect("plain data"));
        bytes.extend(&self.meanings);
        bytes.extend(self.packed.encode());
        store::save(path, &bytes)
    }
}

impl Listed {
    /// What a function says, read when first asked for.
    pub fn terms(&self, doc: sci_find::Doc) -> &Terms {
        static NOTHING: Terms = Terms::new();
        let (file, function) = self.docs[doc as usize];
        self.terms_in(file as usize).get(function as usize).unwrap_or(&NOTHING)
    }

    /// The same for every function of a file.
    pub fn terms_in(&self, file: usize) -> &[Terms] {
        self.terms[file].get_or_init(|| self.store.get(&self.seen[file].key, Part::Terms).unwrap_or_default())
    }

    /// What each document is about.
    pub fn meanings(&self) -> &[Meaning] {
        self.meanings.get_or_init(|| {
            let part = |bytes: &[u8]| Meaning(bytes.try_into().expect("a chunk of that size"));
            let mut out = vec![Meaning([0; sci_meaning::BYTES]); self.docs.len()];
            for (now, bytes) in self.now.iter().zip(self.base.meanings.chunks_exact(sci_meaning::BYTES)) {
                if *now != GONE {
                    out[*now as usize] = part(bytes);
                }
            }
            for (first, bytes) in &self.fresh {
                for (i, bytes) in bytes.chunks_exact(sci_meaning::BYTES).enumerate() {
                    if let Some(slot) = out.get_mut(*first as usize + i) {
                        *slot = part(bytes);
                    }
                }
            }
            out
        })
    }

    pub fn get(&self, doc: sci_find::Doc) -> (&str, &Outline, &Function) {
        let (i, j) = self.docs[doc as usize];
        let (path, file) = &self.files[i as usize];
        (path, file, &file.functions[j as usize])
    }

    /// Whether each document belongs to the tests.
    pub fn tested(&self) -> &[bool] {
        self.tested.get_or_init(|| {
            let files: Vec<bool> = self.files.iter().map(|f| sci_dup::is_test(&f.0)).collect();
            let one = |(i, j): &(u32, u32)| {
                let flags = self.files[*i as usize].1.functions[*j as usize].flags;
                files[*i as usize] || flags & crate::record::TESTED != 0
            };
            self.docs.iter().map(one).collect()
        })
    }
}

impl Engine {
    pub fn functions(&self, state: &State) -> Functions {
        let base = self.base().clone().filter(|b| b.from == self.store.id());
        if let Some(out) = base.and_then(|base| self.over(state, base, false)) {
            return out;
        }
        let base = Arc::new(self.make(state));
        if state.late.is_empty() {
            *self.base() = Some(base.clone());
        }
        self.over(state, base, true).expect("nothing changed since it was made")
    }

    /// The same when it takes no more than laying what changed over what is kept;
    /// `None` when all of it is to be made again.
    pub fn at_hand(&self, state: &State) -> Option<Functions> {
        let base = self.base().clone().filter(|b| b.from == self.store.id())?;
        self.over(state, base, false)
    }

    /// Whether the project was never read to the end: nothing is kept of it yet.
    pub fn first(&self) -> bool {
        self.base().is_none()
    }

    fn make(&self, state: &State) -> Base {
        let outlines = self.load::<Outline>(&state.files, Part::Functions);
        let terms = self.load::<Vec<Terms>>(&state.files, Part::Terms);
        let meanings = self.load::<Vec<u8>>(&state.files, Part::Meanings);
        let (mut files, mut docs, mut about) = (Vec::new(), Vec::new(), Vec::new());
        for (((seen, outline), terms), meanings) in state.files.iter().zip(outlines).zip(&terms).zip(meanings) {
            let (Some(outline), Some(terms), Some(meanings)) = (outline, terms, meanings) else { continue };
            if terms.len() == outline.functions.len() && meanings.len() == terms.len() * sci_meaning::BYTES {
                docs.extend(terms);
                about.extend(meanings);
                files.push(Held { path: seen.path.clone(), key: seen.key, outline: outline.into() });
            }
        }
        let packed = Packed::new(&docs, &Weights::default()).into();
        let out = Base { files, packed, meanings: about, from: self.store.id() };
        // A part of the project is never taken for all of it.
        if !state.late.is_empty() {
            return out;
        }
        if let Some(places) = self.store.places(state.files.iter().chain(&state.calls_only)) {
            // Not kept is only slower.
            let _ = out.save(&self.home.join("index.bin"), &places);
        }
        out
    }

    /// `base` with what changed since; `None` when that is too much, unless `any`.
    fn over(&self, state: &State, base: Arc<Base>, any: bool) -> Option<Functions> {
        let few = if any { usize::MAX } else { FEW + base.files.len() / 16 };
        // Both lists are in the order of the paths.
        let (mut kept, mut new, mut old) = (vec![None; state.files.len()], Vec::new(), Vec::new());
        let mut at = 0;
        for (i, seen) in state.files.iter().enumerate() {
            while base.files.get(at).is_some_and(|f| f.path < seen.path) {
                old.push(at);
                at += 1;
            }
            match base.files.get(at).filter(|f| f.path == seen.path) {
                Some(f) if f.key == seen.key => kept[i] = Some(at),
                Some(_) => {
                    old.push(at);
                    new.push(seen.clone());
                }
                None => new.push(seen.clone()),
            }
            at += usize::from(base.files.get(at).is_some_and(|f| f.path == seen.path));
        }
        old.extend(at..base.files.len());
        if new.len() + old.len() > few {
            return None;
        }
        // The lists still count what the old texts said.
        let gone: Vec<Vec<Terms>> =
            old.iter().map(|i| self.store.get(&base.files[*i].key, Part::Terms)).collect::<Option<_>>()?;
        let mut outlines = self.load::<Outline>(&new, Part::Functions).into_iter();
        let mut terms = self.load::<Vec<Terms>>(&new, Part::Terms).into_iter();
        let mut meanings = self.load::<Vec<u8>>(&new, Part::Meanings).into_iter();
        let starts: Vec<u32> = base
            .files
            .iter()
            .scan(0, |next, f| {
                let start = *next;
                *next += f.outline.functions.len() as u32;
                Some(start)
            })
            .collect();
        let mut now = vec![GONE; base.packed.lengths.len()];
        let (mut files, mut seen, mut docs, mut said, mut fresh) =
            (Vec::with_capacity(kept.len()), Vec::with_capacity(kept.len()), Vec::new(), Vec::new(), Vec::new());
        for (from, file) in kept.iter().zip(&state.files) {
            let first = docs.len() as u32;
            let cell = OnceLock::new();
            let outline = match from {
                Some(i) => {
                    let outline = base.files[*i].outline.clone();
                    let start = starts[*i] as usize;
                    (0..outline.functions.len()).for_each(|j| now[start + j] = first + j as u32);
                    outline
                }
                None => {
                    let parts = (outlines.next()?, terms.next()?, meanings.next()?);
                    let (Some(outline), Some(terms), Some(meanings)) = parts else { continue };
                    let _ = cell.set(terms);
                    fresh.push((first, meanings));
                    Arc::new(outline)
                }
            };
            let number = files.len() as u32;
            docs.extend((0..outline.functions.len()).map(|j| (number, j as u32)));
            files.push((file.path.clone(), outline));
            seen.push(file.clone());
            said.push(cell);
        }
        let first = |file: &u32| docs[*file as usize].0 as usize;
        let changed = fresh.iter().filter(|(doc, _)| (*doc as usize) < docs.len()).flat_map(|(doc, _)| {
            let list = said[first(doc)].get().into_iter().flatten();
            list.enumerate().map(move |(j, terms)| (*doc + j as u32, terms))
        });
        let index = Index::over(
            base.packed.clone(),
            now.clone(),
            gone.iter().flatten(),
            changed,
            docs.len(),
            Weights::default(),
        );
        let held = Listed {
            files,
            seen,
            terms: said,
            fresh,
            now,
            base,
            store: self.store.clone(),
            docs,
            meanings: OnceLock::new(),
            tested: OnceLock::new(),
        };
        Some(Functions { held: Arc::new(held), index })
    }

    /// One part of each file, in their order. What was damaged on disk is
    /// computed again; `None` when the file is no longer there either.
    pub(crate) fn load<T: serde::de::DeserializeOwned + Send>(&self, files: &[Seen], part: Part) -> Vec<Option<T>> {
        let one = |seen: &Seen| {
            self.store.get(&seen.key, part).or_else(|| {
                let entry = crate::files::entry(&self.root, seen.path.clone()).ok()?;
                let mut frames = Vec::new();
                let again = self.read(&entry, false, &mut frames)?;
                self.store.append(&frames);
                self.store.get(&again.key, part)
            })
        };
        crate::parallel(files, one)
    }
}
