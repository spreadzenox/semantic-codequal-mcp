//! Lines written several times where no function is: templates, scripts, styles
//! and forms, whatever their language; and, in code, the few lines written again
//! as they are inside longer functions. Nothing is parsed: two lines of a page are
//! alike when they share most of their words, two lines of code when they are the
//! same.
use crate::{plain, project, Lines};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Longer files are data or were written by a tool.
const LONGEST: u64 = 300_000;
/// Lines that more than these share say nothing by what they share.
const OFTEN: usize = 24;
/// Of the words of two lines of a page, those that both must have.
const LIKE: (usize, usize) = (3, 5);
/// Pairs of lines, runs of them, and groups after which a project has said enough.
const MOST: (usize, usize, usize) = (2_000_000, 20_000, 2_000);

/// How a file is compared.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Page,
    Code,
}

/// Lines and letters without which a repetition is not worth a word.
fn least(way: Way) -> (usize, usize) {
    match way {
        Way::Page => (4, 80),
        Way::Code => (3, 60),
    }
}

/// Pages, scripts and styles, by the end of their name.
const PAGES: &[&str] = &[
    "erb", "haml", "slim", "blade.php", "twig", "ejs", "hbs", "handlebars", "mustache", "liquid", "njk", "jinja", "jinja2", "j2", "tmpl", "tpl", "gotmpl", "html", "htm", "cshtml", "razor", "jsp", "svelte", "astro", "vue", "stub", "sh", "bash", "zsh",
    "ps1", "psm1", "bat", "cmd", "fish", "css", "scss", "sass", "less", "slint", "qml", "xaml", "axaml", "xml", "sql", "graphql", "proto", "tf", "hcl", "nix", "mk", "cmake", "gradle", "groovy", "lua", "pl", "pm", "r", "jl", "dart", "ex", "exs", "elm", "hs",
    "scala", "clj", "erl", "vb", "fs", "pas", "sol", "zig", "v", "sv", "vhd", "vhdl", "asm", "glsl", "hlsl", "wgsl", "metal", "cl", "cu", "m", "mm",
];

/// How large a file is still read: a page of a million letters is written by hand.
pub fn longest(path: &str) -> u64 {
    if way(path) == Some(Way::Page) { 1_500_000 } else { LONGEST }
}

/// The steps of a machine that builds and tests.
fn flow(lower: &str, file: &str) -> bool {
    (file.ends_with(".yml") || file.ends_with(".yaml")) && (lower.contains(".github/workflows/") || lower.contains(".github/actions/") || file.ends_with(".gitlab-ci.yml"))
}

fn way(path: &str) -> Option<Way> {
    let lower = path.to_lowercase();
    let file = lower.rsplit('/').next().unwrap_or("");
    let ends = |e: &&str| file.strip_suffix(*e).is_some_and(|f| f.len() > 1 && f.ends_with('.'));
    // A prompt that was sent once, kept with what came of it, is data.
    let data = || lower.split('/').any(|d| matches!(d, "research" | "labelling" | "labeling" | "annotation" | "annotations" | "datasets" | "experiments" | "paper"));
    let text = || lower.contains("prompt") && !data() && (file.ends_with(".md") || file.ends_with(".txt"));
    if PAGES.iter().any(|e| ends(e)) || ["dockerfile", "makefile", "justfile"].iter().any(|n| file.starts_with(n)) || text() || flow(&lower, file) {
        return Some(Way::Page);
    }
    sci_langs::may_read(path).then_some(Way::Code)
}

/// Whether the lines of this file are worth comparing.
pub fn reads(path: &str) -> bool {
    // What a generator copies is written by hand, once for each kind.
    let own = path.split('/').filter(|d| *d != "stubs").collect::<Vec<_>>().join("/");
    // The words of an Android screen in each language.
    way(path).is_some() && !project::aside(&own) && !path.contains("/res/values-") && !path.contains(".min.")
}

/// A line that says something.
#[derive(Clone, Copy)]
struct Line {
    file: u32,
    at: u32,
    /// Its words among those of the list, sorted; the whole of it, in code.
    from: u32,
    words: u16,
    letters: u16,
}

/// The lines of some files, one after the other: a large project has millions.
#[derive(Default)]
pub struct Text {
    lines: Vec<(u32, u16, u16)>,
    words: Vec<u32>,
}

#[derive(Default)]
struct All {
    lines: Vec<Line>,
    words: Vec<u32>,
}

/// `name "example.org/a/b"`: one of a list of packages, in Go.
fn taken(line: &str) -> bool {
    let (name, path) = line.split_once(' ').unwrap_or(("", line));
    path.strip_prefix('"').and_then(|p| p.strip_suffix('"')).is_some_and(|p| p.contains('/') && !p.contains(['"', ' '])) && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
}

/// What every file must say again, and what is said to people.
pub(crate) fn told_anyway(line: &str) -> bool {
    const STARTS: &[&str] = &["import ", "public import ", "internal import ", "import(", "from ", "use ", "using ", "#include", "package ", "namespace ", "require", "} from", "//", "/*", "*", "@"];
    STARTS.iter().any(|s| line.starts_with(s)) || line.starts_with('#') && !line.starts_with("#define ") || line.starts_with("export ") && line.contains(" from ") || taken(line)
}

/// Languages where a class says each of its fields two or three times, with its type.
pub(crate) fn typed(path: &str) -> bool {
    [".java", ".kt", ".swift"].iter().any(|e| path.ends_with(e))
}

/// In Java, Kotlin or Swift, a field or a parameter with its type, or one given on under its
/// own name: `private final Clock clock;`, `val name: String?,`, `this.name = name;`.
pub(crate) fn declares(line: &str) -> bool {
    const FIRST: &[&str] = &["private", "protected", "public", "static", "final"];
    let own = line.trim_end_matches([',', ';', ' ']);
    let word = |w: &str| !w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || c == '_');
    let kind = |t: &str| t.contains(char::is_alphanumeric) && t.chars().all(|c| c.is_alphanumeric() || "_<>?.[], :!@&".contains(c));
    let plain = |v: &str| matches!(v, "null" | "nil" | "false" | "true" | "0" | "\"\"" | "[]" | "emptyList()");
    let (own, value) = own.split_once(" = ").map_or((own, None), |(name, value)| (name, Some(value.trim())));
    if let Some(value) = value.filter(|v| !plain(v)) {
        let name = own.trim_start_matches("this.").trim_start_matches("self.");
        return word(name) && value == name;
    }
    match own.split_once(':') {
        Some((names, of)) => !names.starts_with("case ") && names.split_whitespace().count() < 6 && names.split_whitespace().all(word) && kind(of),
        // `String name,`: of a record, or of a long list of parameters.
        None if line.ends_with(',') => own.rsplit_once(' ').is_some_and(|(of, name)| word(name) && kind(of)),
        None => line.ends_with(';') && FIRST.contains(&own.split(' ').next().unwrap_or("")) && kind(own),
    }
}

/// What the lines of one file say.
pub fn read(path: &str, source: &str) -> Text {
    let mut out = Text::default();
    let page = way(path) == Some(Way::Page);
    let typed = typed(path);
    for (n, line) in source.lines().enumerate() {
        let line = line.trim();
        let mut words: Vec<u32> = if page {
            plain::words(line).iter().filter(|w| w.len() > 1 || w.as_bytes()[0].is_ascii_digit()).map(|w| plain::number_of(w)).collect()
        } else if told_anyway(line) || !line.as_bytes().windows(2).any(|w| w.iter().all(u8::is_ascii_alphanumeric)) {
            Vec::new()
        } else {
            vec![plain::number_from(line.split_whitespace().flat_map(str::bytes))]
        };
        words.sort_unstable();
        words.dedup();
        words.truncate(usize::from(u16::MAX));
        if !words.is_empty() {
            let letters = line.chars().filter(|c| !c.is_whitespace()).count().min(usize::from(u16::MAX));
            // One class has the fields of another: that says little before there are many.
            let letters = if typed && declares(line) { letters.div_ceil(4) } else { letters };
            out.lines.push((n as u32 + 1, words.len() as u16, letters as u16));
            out.words.extend(words);
        }
    }
    out
}

impl All {
    fn push(&mut self, file: usize, text: &Text) {
        let file = file as u32;
        let mut from = self.words.len() as u32;
        for (at, words, letters) in &text.lines {
            self.lines.push(Line { file, at: *at, from, words: *words, letters: *letters });
            from += u32::from(*words);
        }
        self.words.extend(&text.words);
        // No run goes from one file into the next.
        self.lines.push(Line { file, at: 0, from, words: 0, letters: 0 });
    }

    fn words(&self, line: u32) -> &[u32] {
        let line = &self.lines[line as usize];
        &self.words[line.from as usize..][..usize::from(line.words)]
    }

    fn alike(&self, a: u32, b: u32) -> bool {
        let (a, b) = (self.words(a), self.words(b));
        let both = a.iter().filter(|w| b.binary_search(w).is_ok()).count();
        both > 0 && both * LIKE.1 >= LIKE.0 * (a.len() + b.len() - both)
    }

    /// Pairs of lines that are alike, the first first.
    fn pairs(&self) -> Vec<(u32, u32)> {
        let mut held: Vec<(u32, u32)> = (0..self.lines.len() as u32).flat_map(|n| self.words(n).iter().map(move |w| (*w, n))).collect();
        held.sort_unstable();
        let mut same: HashSet<(u32, u32)> = HashSet::new();
        for at in held.chunk_by(|a, b| a.0 == b.0).filter(|at| at.len() <= OFTEN) {
            for (n, (_, b)) in at.iter().enumerate() {
                same.extend(at[..n].iter().filter(|(_, a)| self.alike(*a, *b)).map(|(_, a)| (*a, *b)));
            }
            if same.len() > MOST.0 {
                break;
            }
        }
        // Lines of common words, beside two that are alike.
        let mut grow: Vec<(u32, u32)> = same.iter().copied().collect();
        grow.sort_unstable();
        while let Some((a, b)) = grow.pop().filter(|_| same.len() <= MOST.0) {
            for (a, b) in [(a.wrapping_sub(1), b.wrapping_sub(1)), (a + 1, b + 1)] {
                if a < b && (b as usize) < self.lines.len() && self.alike(a, b) && same.insert((a, b)) {
                    grow.push((a, b));
                }
            }
        }
        same.into_iter().collect()
    }
}

/// The same few lines, in several places.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// The number of a file, and lines of it.
    pub places: Vec<(usize, Lines)>,
    /// Lines that say something, and their letters.
    pub lines: usize,
    pub letters: usize,
}

/// Lines that both hold, of the longer one, or of the first with `part`.
fn over(a: &(usize, Lines), b: &(usize, Lines), part: bool) -> bool {
    let long = |l: Lines| l.1 - l.0 + 1;
    let both = (a.1 .1.min(b.1 .1) + 1).saturating_sub(a.1 .0.max(b.1 .0));
    a.0 == b.0 && both * 5 >= 3 * if part { long(a.1) } else { long(a.1).max(long(b.1)) }
}

/// What these files say several times, the longest first.
pub fn find(files: &[(&str, Text)]) -> Vec<Group> {
    let mut out: Vec<Group> = [Way::Page, Way::Code].into_iter().flat_map(|w| {
        let mut all = All::default();
        files.iter().enumerate().filter(|(_, (path, _))| way(path) == Some(w)).for_each(|(n, (_, text))| all.push(n, text));
        groups(&all, least(w))
    }).collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.letters));
    out
}

fn groups(all: &All, (few, letters): (usize, usize)) -> Vec<Group> {
    let list = &all.lines;
    // Runs, each as far from its copy from one end to the other.
    let mut pairs: Vec<(u32, u32)> = all.pairs().into_iter().map(|(a, b)| (b - a, a)).collect();
    pairs.sort_unstable();
    let said = |n: u32| list[n as usize].words > 0;
    // One line between two may be another.
    let follows = |(d, a): (u32, u32), (e, b): (u32, u32)| d == e && (b == a + 1 || b == a + 2 && said(a + 1) && said(a + 1 + d));
    let mut runs = Vec::new();
    for run in pairs.chunk_by(|x, y| follows(*x, *y)) {
        let (d, start) = run[0];
        // Three copies one after the other follow each other as two: each is a piece.
        for piece in run.chunk_by(|x, y| (x.1 - start) / d == (y.1 - start) / d) {
            let (from, to) = (piece[0].1, piece[piece.len() - 1].1);
            let long: usize = piece.iter().map(|(_, a)| usize::from(list[*a as usize].letters)).sum();
            if piece.len() >= few && long >= letters {
                let place = |a: u32, b: u32| (list[a as usize].file as usize, (list[a as usize].at, list[b as usize].at));
                runs.push((std::cmp::Reverse(long), place(from, to), place(from + d, to + d), piece.len()));
            }
        }
    }
    runs.sort_unstable();
    runs.truncate(MOST.1);
    let mut out: Vec<Group> = Vec::new();
    // Groups that have a place in a file.
    let mut there: HashMap<usize, BTreeSet<usize>> = HashMap::new();
    for (long, x, y, lines) in runs {
        let near: BTreeSet<usize> = [x.0, y.0].iter().filter_map(|f| there.get(f)).flatten().copied().collect();
        let mut new = true;
        for n in near {
            let has = |p, part| out[n].places.iter().any(|q| over(p, q, part));
            let (one, two) = (has(&x, false), has(&y, false));
            if one || two {
                out[n].places.extend([(one, x), (two, y)].into_iter().filter(|(has, _)| !has).map(|(_, p)| p));
                there.entry(x.0).or_default().insert(n);
                there.entry(y.0).or_default().insert(n);
            } else if !(has(&x, true) && has(&y, true)) {
                continue;
            }
            new = false;
            break;
        }
        if new && out.len() < MOST.2 {
            there.entry(x.0).or_default().insert(out.len());
            there.entry(y.0).or_default().insert(out.len());
            out.push(Group { places: vec![x, y], lines, letters: long.0 });
        }
    }
    for g in &mut out {
        g.places.sort_unstable();
        g.places.dedup();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(files: &[(&str, &str)]) -> Vec<Group> {
        super::find(&files.iter().map(|(path, source)| (*path, read(path, source))).collect::<Vec<_>>())
    }

    const CARD: &str = "<div class=\"card\">\n  <h2><%= chart.name %></h2>\n  <p class=\"muted\">Created by <%= chart.creator.name %></p>\n  <p class=\"muted\">Updated <%= chart.updated_at.to_fs(:long) %></p>\n</div>\n";

    #[test]
    fn a_card_written_again_for_another_thing_is_found() {
        let other = format!("<h1>Boards</h1>\n<main>\n{}</main>\n", CARD.replace("chart", "dashboard"));
        let found = find(&[("a/show.html.erb", CARD), ("a/index.html.erb", &other)]);
        assert_eq!(found.iter().map(|g| &g.places[..]).collect::<Vec<_>>(), [[(0, (1, 5)), (1, (3, 7))]]);
        // Pages are not compared with code, nor one that says something else.
        assert!(find(&[("a/show.html.erb", CARD), ("a/index.py", CARD)]).is_empty());
        assert!(find(&[("a/show.html.erb", CARD), ("a/b.html.erb", "<form>\n<input name=\"mail\">\n<input name=\"word\">\n<button>Send this message</button>\n</form>\n")]).is_empty());
    }

    #[test]
    fn three_places_are_one_answer() {
        let page = [CARD, "<hr>\n", CARD, "<nav>Menu</nav>\n", CARD].concat();
        let found = find(&[("a.html", &page)]);
        assert_eq!((found.len(), found[0].places.len()), (1, 3), "{found:?}");
    }

    #[test]
    fn code_is_compared_as_it_is_written() {
        let guard = "    if user is None or user.disabled:\n        log.warning(\"refused %s\", name)\n        raise Forbidden(\"this account is closed\")\n";
        let one = format!("import os\nimport sys\n\ndef a(user, name):\n    begin(1)\n{guard}    return 1\n");
        let two = format!("import os\nimport sys\n\ndef b(user, name):\n    other(2, 3)\n{guard}    stop(name)\n");
        assert_eq!(find(&[("a.py", &one), ("b.py", &two)]).iter().map(|g| &g.places[..]).collect::<Vec<_>>(), [[(0, (6, 8)), (1, (6, 8))]]);
        assert!(find(&[("a.py", &one), ("b.py", &two.replace("closed", "open").replace("or user", "and user"))]).is_empty());
    }

    #[test]
    fn a_few_fields_with_their_types_are_not_a_copy() {
        for line in ["private final Clock clock;", "val name: String?,", "private val at: Map<String, Int> = null,", "let title: String", "this.name = name;", "title = title,", "title: title,", "@NotNull String name,"] {
            assert!(declares(line), "{line}");
        }
        for line in ["return clock;", "val name = load(a)", "case .open: return a", "this.name = other;", "load(name, clock);", "private final Clock clock = Clock.system();", "default:", "count += 1", "\"a b\","] {
            assert!(!declares(line), "{line}");
        }
        let few = "    private final OrderService orderService;\n    private final ClientService clientService;\n    private final Clock clock;\n";
        let many = (0..20).map(|n| format!("    private String columnNumber{n};\n")).collect::<String>();
        let two = |fields: &str| find(&[("a/One.java", &format!("class One {{\n{fields}}}\n")), ("a/Two.java", &format!("class Two {{\n{fields}}}\n"))]).len();
        assert_eq!((two(few), two(&many)), (0, 1));
    }

    #[test]
    fn packages_asked_for_are_not_copies() {
        assert!(taken("\"example.org/a/b\"") && taken("api \"example.org/a/b\"") && !taken("path = \"a/b\"") && !taken("\"a/b\", \"c\""));
    }

    #[test]
    fn what_nobody_merges_is_not_read() {
        assert!(reads("app/views/a.html.erb") && reads("console/stubs/model.stub") && reads("build/Dockerfile") && reads("src/a.rs") && reads("prompts/judge.md"));
        assert!(!reads("tests/a.html") && !reads("docs/index.html") && !reads("README.md") && !reads("app/res/values-fr/strings.xml") && !reads("a.min.css") && !reads("a.png"));
    }
}
