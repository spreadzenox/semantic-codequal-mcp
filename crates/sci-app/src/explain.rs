//! One sentence of evidence and one of advice for a pair of functions.
use sci_dup::record::What;
use sci_dup::Diff;
use sci_run::Verdict;

const SHOWN: usize = 4;

/// What executing both showed.
fn ran(verdict: Option<&Verdict>) -> Vec<String> {
    let mut out = Vec::new();
    match verdict {
        Some(Verdict::Equal { worlds, assuming, .. }) => {
            out.push(format!("same results in {worlds} generated situations{}", granted(assuming)));
        }
        Some(Verdict::Mergeable { parameters, worlds, assuming, .. }) => out.push(format!(
            "same results in {worlds} generated situations once {} {} a parameter{}",
            list(parameters.iter().map(|p| match (p.option, p.left.as_str(), p.right.as_str()) {
                (true, one, "nothing") | (true, "nothing", one) => format!("doing {} or not", short(one)),
                // Two values under one name.
                (_, one, other) if short(one) == short(other) => format!("the value of `{}`", short(one)),
                _ => format!("{} / {}", short(&p.left), short(&p.right)),
            })),
            if parameters.len() == 1 { "is" } else { "are each" },
            granted(assuming),
        )),
        // Nothing a reader could check, or a parameter that only one of them takes.
        Some(Verdict::Different { input, left, right }) if opaque(left) || opaque(right) || input.contains("arg10") => {}
        // What differs cannot be shown: nothing to say.
        Some(Verdict::Different { left, right, .. }) if short(left) == short(right) => {}
        Some(Verdict::Different { input, left, right }) if !input.is_empty() => out.push(format!(
            "not interchangeable: with {}, one {} and the other {}",
            short(input),
            short(left),
            short(right)
        )),
        Some(Verdict::Different { left, right, .. }) => {
            out.push(format!("not interchangeable: one {} and the other {}", short(left), short(right)));
        }
        _ => {}
    }
    out
}

/// What was taken for granted, always said.
fn granted(assuming: &[String]) -> String {
    if assuming.is_empty() { String::new() } else { format!(", if {}", assuming.join(" and if ")) }
}

/// Why these two are worth looking at together.
pub fn evidence(d: &Diff, verdict: Option<&Verdict>) -> String {
    // One text, and other results: something around them differs, which is not said of the code.
    let around = d.same() && matches!(verdict, Some(Verdict::Different { .. }));
    let mut out = if around { Vec::new() } else { ran(verdict) };
    let outside: Vec<_> = d
        .swaps
        .iter()
        .filter(|s| s.what != Some(What::Local))
        .map(|s| format!("{} / {}", short(&s.a), short(&s.b)))
        .collect();
    let apart = d.only_a.len() + d.only_b.len() + d.changed.len();
    if apart == 0 && outside.is_empty() && d.rest {
        out.push("alike, not the same code".into());
    } else if apart == 0 && outside.is_empty() {
        out.push("same code, other local names at most".into());
    } else if apart == 0 && !d.rest && matches!(verdict, Some(Verdict::Mergeable { .. })) {
        // What differs was just said: it is what must become a parameter.
        out.push("same statements".into());
    } else if apart == 0 {
        let same = if d.rest { "" } else { "same statements; " };
        out.push(format!("{same}they differ by {}{}", list(outside.into_iter()), if d.rest { ", among others" } else { "" }));
    } else {
        out.push(format!("{apart} statement{}", if apart == 1 { " differs" } else { "s differ" }));
    }
    out.join("; ")
}

/// Values the interpreter made up tell a reader nothing.
fn opaque(value: &str) -> bool {
    let made_up = |rest: &str| rest.bytes().take_while(u8::is_ascii_hexdigit).count() >= 12;
    value.contains('⟨') || value.split('@').skip(1).any(made_up)
}

fn list(items: impl ExactSizeIterator<Item = String>) -> String {
    let more = items.len().saturating_sub(SHOWN);
    let mut out = items.take(SHOWN).collect::<Vec<_>>().join(", ");
    if more > 0 {
        out.push_str(&format!(" and {more} more"));
    }
    out
}

fn short(text: &str) -> String {
    // A tree, for what has no short text.
    if let Some(kind) = text.contains(":(").then(|| text.split([' ', ':', '(']).next()).flatten() {
        return if kind.is_empty() { "an expression".into() } else { format!("the `{kind}`") };
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= 60 {
        return text;
    }
    text.chars().take(57).chain("...".chars()).collect()
}

/// Two names that say the same thing: `hexToRgb` and `hex2rgb`. A fact, not a chance: in such
/// pairs one may do the job of the other, or call it, or only sound like it. One word alone says
/// too little, and so does the same method of two classes.
pub fn namesakes(name: &str, other: &str) -> bool {
    let split = |n: &str| n.rsplit_once(['.', ':']).map_or((String::new(), n.to_owned()), |(c, n)| (c.to_owned(), n.to_owned()));
    let said = |n: &str| {
        let mut out: Vec<String> = Vec::new();
        sci_find::terms::words(n, |w| {
            out.push(match w {
                "2" => "to".into(),
                "4" => "for".into(),
                w => sci_find::terms::stem(w).to_owned(),
            })
        });
        out
    };
    let ((class, own), (other_class, twin)) = (split(name), split(other));
    let words = said(&own);
    let siblings = !class.is_empty() && !other_class.is_empty() && class != other_class;
    !siblings && words.len() > 1 && words == said(&twin)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_same_code_is_only_said_of_the_same_code() {
        let said = |a: &str, b: &str| {
            let read = |code: &str| sci_engine::pair::Text::read("a.ts", code.into()).unwrap();
            let (a, b) = (read(a), read(b));
            let (a, b) = (a.longest().unwrap(), b.longest().unwrap());
            let index = sci_find::Index::new([&a.terms, &b.terms], Default::default());
            super::evidence(&sci_engine::pair::compare(&a, &b, &index).diff, None)
        };
        let one = "function a(x: number) { const y = x + 1; return y * 2; }";
        assert!(said(one, "function a(z: number) { const w = z + 1; return w * 2; }").contains("same code"));
        assert!(!said(one, "function a(x: number, k: number) { const y = x + k; return y * 2; }").contains("same code"));
        assert!(!said("const a = (x) => x.open;", "const a = (x) => load(x, () => x.name.length);").contains("same code"));
    }

    #[test]
    fn two_equal_texts_are_no_difference() {
        let differs = |left: &str, right: &str| super::ran(Some(&sci_run::Verdict::Different { input: "n=1".into(), left: left.into(), right: right.into() }));
        assert!(differs("returns 1", "returns 1").is_empty());
        assert_eq!(differs("returns 1", "returns 2"), ["not interchangeable: with n=1, one returns 1 and the other returns 2"]);
    }

    #[test]
    fn names_that_say_the_same() {
        assert!(super::namesakes("hexToRgb", "hex2rgb"));
        assert!(super::namesakes("parse_dates", "parseDate"));
        assert!(!super::namesakes("rgbToLab", "lab2rgb"));
        assert!(!super::namesakes("render", "render"));
        assert!(!super::namesakes("Card.render_title", "Chip.render_title"));
    }
}
