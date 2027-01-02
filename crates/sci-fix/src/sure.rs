//! How likely a correction is right and merged as it is: rules on what it does,
//! none learned from a reviewer. What a rule says is a share out of 100 that is
//! checked against reviewers (bench/v5/repair).
use sci_uast::Lang;

pub(crate) struct Facts {
    pub lang: Option<Lang>,
    /// Values the function it adds receives; none when it adds no function.
    pub takes: Option<usize>,
    /// No name that the code says for sure.
    pub unnamed: bool,
    pub doubt: bool,
    /// Files it changes.
    pub files: usize,
    pub placed: bool,
    /// Lines of code it removes.
    pub fewer: i64,
}

/// Corrections that passed the tests of their project, of 100: bench/v4/repair,
/// thirty projects never seen before. Half where nothing was measured.
fn right(lang: Option<Lang>) -> f64 {
    match lang {
        Some(Lang::Python) => 0.94,
        Some(Lang::TypeScript | Lang::JavaScript | Lang::Go | Lang::CSharp) => 0.97,
        Some(Lang::Ruby | Lang::Php) => 0.90,
        Some(Lang::Rust | Lang::C) => 0.80,
        Some(Lang::Cpp) => 0.57,
        _ => 0.50,
    }
}

pub(crate) fn sure(f: &Facts) -> u8 {
    let name = if f.unnamed { 0.4 } else if f.takes.is_some() { 0.93 } else { 0.99 };
    let shape = match f.takes.unwrap_or(0) { 0..=3 => 1.0, 4 => 0.9, _ => 0.75 };
    let place = if f.files < 2 { 1.0 } else if f.placed { 0.95 } else { 0.8 };
    let worth = match f.fewer { i64::MIN..=0 => 0.8, 1..=2 => 0.93, _ => 1.0 };
    let doubt = if f.doubt { 0.5 } else { 1.0 };
    (right(f.lang) * name * shape * place * worth * doubt * 100.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_doubt_costs() {
        let known = || Facts { lang: Some(Lang::Go), takes: None, unnamed: false, doubt: false, files: 1, placed: true, fewer: 5 };
        let best = sure(&known());
        assert!(best > 90);
        for worse in [
            Facts { takes: Some(5), ..known() },
            Facts { takes: Some(1), unnamed: true, ..known() },
            Facts { doubt: true, ..known() },
            Facts { files: 2, placed: false, ..known() },
            Facts { fewer: 0, ..known() },
            Facts { lang: Some(Lang::Java), ..known() },
        ] {
            assert!(sure(&worse) < best);
        }
    }
}
