//! What each file holds that another may hold too, for `sci-rules`. The code
//! was read with the rest; its data is read here, once, and kept beside.
use crate::files::{self, Entry};
use crate::store::{self, Part};
use crate::theirs::Theirs;
use crate::{parallel, safely, Engine, State};
use serde::{Deserialize, Serialize};
use sci_rules::{data, Facts, File};
use std::collections::HashMap;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Known {
    path: String,
    modified: u64,
    bytes: u64,
    facts: Facts,
}

impl Engine {
    /// Every file of the project but those of others, code and data, in the order of their paths.
    pub fn facts(&self, state: &State) -> Vec<File> {
        self.facts_with(state, &self.theirs(state))
    }

    pub(crate) fn facts_with(&self, state: &State, theirs: &Theirs) -> Vec<File> {
        let code = state.files.iter().filter(|f| data::format(&f.path).is_none()).cloned().collect::<Vec<_>>();
        let held = self.load::<Facts>(&code, Part::Rules);
        let mut out: Vec<File> = code.into_iter().zip(held).filter_map(|(f, facts)| Some(File { path: f.path, facts: facts? })).collect();
        out.extend(self.data().into_iter().map(|k| File { path: k.path, facts: k.facts }));
        // The folder of the repository is a name of the project too.
        if let Some(root) = self.root.file_name().and_then(|n| n.to_str()).map(str::to_owned) {
            out.iter_mut().for_each(|f| {
                if !f.facts.project.iter().any(|n| n == &root) {
                    f.facts.project.push(root.clone());
                }
            });
        }
        out.retain(|f| !theirs.holds(&f.path));
        out.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        out
    }

    fn data(&self) -> Vec<Known> {
        let memory = self.home.join("data.bin");
        let before = store::load(&memory).and_then(|b| postcard::from_bytes::<(u32, Vec<Known>)>(&b).ok());
        let before = before.filter(|b| b.0 == crate::record::VERSION).map_or_else(Vec::new, |b| b.1);
        let known: HashMap<&str, &Known> = before.iter().map(|k| (k.path.as_str(), k)).collect();
        let paths = files::others(&self.root, sci_rules::reads_data);
        let entries: Vec<Entry> = paths.into_iter().filter_map(|p| files::entry(&self.root, p).ok()).collect();
        let now = parallel(&entries, |e| {
            if let Some(k) = known.get(e.path.as_str()).filter(|k| k.modified == e.modified && k.bytes == e.bytes) {
                return (*k).clone();
            }
            let read = || {
                let source = files::text(&self.root.join(&e.path)).ok()?;
                if files::generated(&source) { None } else { sci_rules::facts(&e.path, &source) }
            };
            Known { path: e.path.clone(), modified: e.settled(), bytes: e.bytes, facts: safely(read).flatten().unwrap_or_default() }
        });
        if now != before {
            // Not written: read again next time.
            let _ = store::save(&memory, &postcard::to_stdvec(&(crate::record::VERSION, &now)).expect("plain data"));
        }
        now
    }
}
