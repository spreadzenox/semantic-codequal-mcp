//! What the standard library and the installed packages have, said next to what
//! the project has: a list of its own, which takes nothing from the other.
use crate::{App, Ready};
use sci_engine::helpers::Ask;
use sci_libs::installed::Places;
use sci_libs::rank::Found;
use sci_libs::Libraries;
use std::sync::{Arc, TryLockError};
use std::time::{Duration, Instant};

/// How long packages opened once are taken as they were.
const KEPT: Duration = Duration::from_secs(20);

impl App {
    /// The libraries of the project. Packages never seen on this machine are
    /// read for `patience` at most: those left are read the next times.
    pub fn libraries(&self, ready: &Ready, patience: Duration) -> Option<Arc<Libraries>> {
        let start = Instant::now();
        let mut slot = loop {
            match self.libraries.try_lock() {
                Ok(slot) => break slot,
                Err(TryLockError::Poisoned(e)) => break e.into_inner(),
                // Read by another thread, for longer than one may wait.
                Err(TryLockError::WouldBlock) if start.elapsed() >= patience => return None,
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
            }
        };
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

/// The first sentence of what a library function says of itself, as shown:
/// `@sample` and `@param` sections and `[x]` marks taken out.
pub fn shown_about(about: &str) -> String {
    let first = about.split_once(". ").map_or(about, |a| a.0);
    let at = ["@sample", "@param"].iter().filter_map(|tag| first.find(tag)).min();
    let first = at.map_or(first, |at| first[..at].trim_end());
    first.chars().filter(|c| *c != '[' && *c != ']').collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `- itertools.batched(iterable, n): Batch data into tuples of length n.`
pub fn said(f: &Found) -> String {
    let e = &f.entry;
    let short = |text: &str, most: usize| sci_uast::cut(text, most + 1);
    let about = shown_about(&e.about);
    let mut out = format!("- `{}`", sci_libs::api::written(e));
    if let Some((name, version)) = &f.package {
        out.push_str(&format!(" ({name} {version})"));
    }
    if !e.signature.is_empty() {
        out.push_str(&format!(" `{}`", short(&sci_libs::api::shown_signature(e), 120)));
    }
    if !about.is_empty() {
        out.push_str(&format!(": {}", short(&about, 140)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_about_is_the_first_sentence_without_marks() {
        assert_eq!(shown_about("Returns only elements matching the given [predicate]. @sample samples.Filtering.filter"), "Returns only elements matching the given predicate");
        assert_eq!(shown_about("Does a thing @param x the thing. More follows here."), "Does a thing");
        assert_eq!(shown_about("One sentence only"), "One sentence only");
        assert_eq!(shown_about(""), "");
    }
}
