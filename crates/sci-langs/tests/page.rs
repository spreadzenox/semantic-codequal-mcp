//! Scripts inside pages are read where they are written.
use sci_langs::{code, page, read};
use sci_uast::{Kind, Lang};

/// Names of the functions, those without one too, with their lines.
fn functions(path: &str, source: &str) -> Vec<(String, usize)> {
    let tree = read(path, source).expect("an adapter");
    assert!(tree.unread.is_empty(), "{}", tree.dump(0));
    let line = |f| source[..tree.node(f).start as usize].matches('\n').count() + 1;
    tree.functions().map(|f| (tree.name(f).to_owned(), line(f))).collect()
}

fn named(list: &[(&str, usize)]) -> Vec<(String, usize)> {
    list.iter().map(|(n, l)| ((*n).to_owned(), *l)).collect()
}

const VUE: &str = "<template>\n  <!-- <script>no()</script> é -->\n  <button @click=\"save(1 > 0)\" title='{no}'>{{ total(rows) }} plain</button>\n</template>\n\n<script lang=\"ts\">\nexport const LIMIT: number = 3\n</script>\n<script setup lang=\"ts\" generic=\"T extends Array<number>\">\nconst text = '<b>é</b>'\nfunction save(n: number): void { send(n) }\nconst total = (rows: T): number => {\n  return rows.length\n}\n</script>\n\n<style>\na { color: red }\n</style>\n";

#[test]
fn the_scripts_of_a_component_are_read_at_their_lines() {
    assert_eq!(functions("a/Panel.vue", VUE), named(&[("save", 11), ("", 12)]));
    assert_eq!(sci_langs::lang_of("a/Panel.vue", VUE), Some(Lang::TypeScript));
    let text = code("a/Panel.vue", VUE);
    assert_eq!((text.len(), text.lines().count()), (VUE.len(), VUE.lines().count()));
    assert!(!text.contains("color") && !text.contains("plain") && text.contains("'<b>é</b>'"));
    // Given what it answers, it answers the same, in the same language.
    assert_eq!(code("a/Panel.vue", &text), text);
    assert_eq!(sci_langs::lang_of("a/Panel.vue", &text), Some(Lang::TypeScript));
    assert_eq!(read("a/Panel.vue", &text), read("a/Panel.vue", VUE));
}

#[test]
fn a_page_is_code_when_it_holds_some() {
    let page = "<!DOCTYPE html>\n<html><head>\n<script src=\"lib.js\"></script>\n<script type=\"application/json\">{\"a\": function}</script>\n<SCRIPT>\nfunction show(a) { return a + 1 }\n</SCRIPT><script type=module>(function () { show(2) })()</script>\n</head><body></body></html>\n";
    assert_eq!(functions("index.html", page), named(&[("show", 6), ("", 7)]));
    let tree = read("index.html", page).unwrap();
    assert_eq!((0..tree.nodes.len() as u32).filter(|n| tree.node(*n).kind == Kind::Call).count(), 2, "two scripts are two texts: {}", tree.dump(0));
    for none in ["<p>only words, a < b</p>\n", "{% extends 'a' %}\n<p>x</p>", "Hello {{ name }}\n", "<script src='a.js'></script>", "<script>cut"] {
        assert_eq!(sci_langs::lang_of("index.html", none), None, "{none}");
    }
    assert!(sci_langs::may_read("index.html") && sci_langs::lang_of("a.svelte", "<p>x</p>").is_some());
}

#[test]
fn what_a_server_writes_in_a_script_stands_for_a_value() {
    let page = "<script>\n{% include 'a.js' %}\nfunction load(id) {\n  {% if é %}\n  const all = {{ rows|tojson }};\n  {% endif %}\n  fetch({{ url('add') }}, { a: <%= n %>, b: '{{ text }}' });\n  { { all; } }\n}\n</script>";
    assert_eq!(functions("a.html", page), named(&[("load", 3)]));
    assert!(code("a.html", page).contains("'{{ text }}'"));
    assert_eq!(functions("a.html", "<script type='text/babel'>\nconst A = () => <p style={{ color: 'red' }}>x</p>;\n</script>"), named(&[("", 2)]));
    // Nothing but what a tag runs: no function, and no failure.
    assert_eq!(functions("a.html", "<p onclick='go()'>x</p>"), []);
    let blank = code("a.html", "<p onclick='go()'>x</p>");
    assert!(read("a.html", &blank).is_some());
}

#[test]
fn a_draft_for_a_page_may_be_the_code_alone() {
    let bare = "function size(n: number): string {\n  return `${n} kB`;\n}\n";
    for path in ["a.vue", "a.svelte", "a.html"] {
        assert_eq!(functions(path, &page::draft(path, bare)), named(&[("size", 1)]));
    }
    assert_eq!(page::draft("a.vue", VUE), VUE);
    assert_eq!(page::draft("a.ts", bare), bare);
}

#[test]
fn what_a_template_uses_is_known() {
    let words = |path: &str, source: &str| {
        let text = page::expressions(path, source);
        assert_eq!(text.len(), source.len());
        text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 1).map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(words("a.vue", VUE), ["save", "no", "total", "rows"]);
    let svelte = "<script>\n  let hidden = 1;\n</script>\n{#if ready}\n<Row on:click={() => pick(row)} {...rest} name=\"a {label}\" /> text\n{/if}\n";
    assert_eq!(words("a.svelte", svelte), ["if", "ready", "pick", "row", "rest", "label", "if"]);
    assert_eq!(words("a.html", "<a onclick=\"save()\" one=\"two\">{three}</a><script>four()</script>"), ["save"]);
    assert_eq!(sci_langs::lang_of("a.html", "<a onclick=\"save()\">x</a>"), Some(Lang::JavaScript));
}

#[test]
fn what_a_component_gives_to_others_is_known() {
    let svelte = "<script module>export function build(list) { return list.length }</script>\n<script>function own() { return 1 }</script>\n";
    assert!(!page::inside("a/Card.svelte", svelte, "build"));
    assert!(page::inside("a/Card.svelte", svelte, "own"));
    let legacy = "<script context=\"module\">export const limit = 3</script>\n";
    assert!(!page::inside("a/Card.svelte", legacy, "limit"));
    let vue = "<script setup>function save() { return 1 }</script>\n<script>export function load() { return 2 }</script>\n";
    assert!(page::inside("a/Panel.vue", vue, "save"));
    assert!(!page::inside("a/Panel.vue", vue, "load"));
    assert!(page::inside("a/Panel.vue", "<script>export function load() { return 2 }</script>\n", "load"));
    assert!(page::inside("a/Page.astro", "---\nexport function load() { return 2 }\n---\n", "load"));
    assert!(page::inside("a/page.html", "<script>export function load() { return 2 }</script>\n", "load"));
    assert!(!page::inside("a/load.ts", "export function load() { return 2 }\n", "load"));
}

#[test]
fn a_module_unit_is_read_at_its_lines() {
    let source = "export module events;\nimport other;\nmodule;\nexport import third;\nnamespace Bus {\n    static int onInitEvent() { return 42; }\n    export int compute_answer() { return onInitEvent(); }\n}\nconst char* note = \"export module\";\n";
    assert_eq!(sci_langs::lang_of("src/events.ixx", source), Some(Lang::Cpp));
    assert!(sci_langs::may_read("src/events.cppm") && sci_langs::is_module("src/events.c++m"));
    let text = code("src/events.ixx", source);
    assert_eq!(text.len(), source.len());
    assert_eq!(text.lines().count(), source.lines().count());
    assert!(text.contains("\"export module\""), "{text}");
    assert!(!text.contains("export module events") && !text.contains("import other"), "{text}");
    assert!(functions("src/events.ixx", source).iter().any(|(n, l)| n.contains("onInitEvent") && *l == 6), "{:?}", functions("src/events.ixx", source));
    assert!(functions("src/events.ixx", source).iter().any(|(n, l)| n.contains("compute_answer") && *l == 7), "{:?}", functions("src/events.ixx", source));
    // An ordinary C++ file keeps its words: only module units are blanked.
    assert_eq!(code("src/main.cpp", "export int f();\n"), "export int f();\n");
}
