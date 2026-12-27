//! What the standard library and the installed packages have, said next to what
//! the project has: a list of its own, which takes nothing from the other.
use crate::{App, Ready};
use sci_engine::helpers::Ask;
use sci_libs::installed::Places;
use sci_libs::rank::Found;
use sci_libs::Libraries;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long packages opened once are taken as they were.
const KEPT: Duration = Duration::from_secs(20);

impl App {
    /// The libraries of the project. Packages never seen on this machine are
    /// read for `patience` at most: those left are read the next times.
    pub fn libraries(&self, ready: &Ready, patience: Duration) -> Option<Arc<Libraries>> {
        let mut slot = self.libraries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, libs)) = slot.as_ref().filter(|s| s.0.elapsed() < KEPT) {
            return Some(libs.clone());
        }
        let cache = self.shelves.clone().unwrap_or_else(sci_libs::usual_cache);
        let libs = Libraries::of(&self.engine, &ready.state, &Places::usual(), &cache, patience).ok()?;
        let libs = Arc::new(libs);
        *slot = Some((Instant::now(), libs.clone()));
        Some(libs)
    }

    /// Library functions that may do what is asked, at `least` this likely.
    /// `here`: the text of the file it is for, whose imports are a sign.
    pub fn in_libraries(&self, ready: &Ready, ask: &Ask, here: &str, least: f32, limit: usize, patience: Duration) -> Vec<Found> {
        let lang = sci_langs::lang_of(ask.path, here);
        let Some(libs) = self.libraries(ready, patience) else { return Vec::new() };
        let mut found = libs.suggest(ask, lang, Some(&ready.functions), here, limit);
        found.retain(|f| f.chance >= least);
        found
    }
}

/// `- itertools.batched(iterable, n): Batch data into tuples of length n.`
pub fn said(f: &Found) -> String {
    let e = &f.entry;
    let short = |text: &str, most: usize| {
        let mut out: String = text.chars().take(most).collect();
        if out.len() < text.len() {
            out.push('…');
        }
        out
    };
    let about = e.about.split_once(". ").map_or(e.about.as_str(), |a| a.0);
    let mut out = format!("- `{}`", sci_libs::api::written(e));
    if let Some((name, version)) = &f.package {
        out.push_str(&format!(" ({name} {version})"));
    }
    if !e.signature.is_empty() {
        out.push_str(&format!(" `{}`", short(&e.signature, 120)));
    }
    if !about.is_empty() {
        out.push_str(&format!(": {}", short(about, 140)));
    }
    out
}
