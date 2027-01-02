use sci_lang_typescript::{JavaScript, Tsx, TypeScript};
use sci_uast::{flag, ts, Adapter, Kind, Tree};

fn read(adapter: &dyn Adapter, source: &str) -> Tree {
    let tree = adapter.read(source);
    assert_eq!(tree.check(), Ok(()), "{}", tree.dump(0));
    tree
}

fn body(adapter: &dyn Adapter, source: &str) -> String {
    let tree = read(adapter, source);
    let tops: Vec<_> = tree.children(0).map(|c| tree.dump(c)).collect();
    tops.join(" ")
}

#[test]
fn javascript_speaks_the_shared_words() {
    for (source, expected) in [
        (
            "i++",
            r#"(assign + target:(name "i") value:(literal int "1"))"#,
        ),
        (
            "a = b = 0",
            r#"(assign target:(name "a") value:(assign target:(name "b") value:(literal int "0")))"#,
        ),
        (
            "let x = 1, y",
            r#"(let target:(name "x") value:(literal int "1")) (let target:(name "y"))"#,
        ),
        (
            "[a, b] = f()",
            r#"(assign target:(name "a") target:(name "b") value:(call callee:(name "f")))"#,
        ),
        (
            "const [a] = f()",
            r#"(let target:(list (name "a")) value:(call callee:(name "f")))"#,
        ),
        (
            "const {a, b: c = 1} = o",
            r#"(let target:(map (entry "a" value:(name "a")) (entry "b" value:(assign ?? target:(name "c") value:(literal int "1")))) value:(name "o"))"#,
        ),
        (
            "a ? b : c",
            r#"(if cond:(name "a") then:(name "b") else:(name "c"))"#,
        ),
        (
            "if (a) f(); else if (b) g()",
            r#"(if cond:(name "a") then:(block (call callee:(name "f"))) else:(if cond:(name "b") then:(block (call callee:(name "g")))))"#,
        ),
        (
            "for (const x of xs) f(x)",
            r#"(loop for-each target:(name "x") iter:(name "xs") body:(block (call callee:(name "f") arg:(name "x"))))"#,
        ),
        (
            "for (let i = 0; i < n; i++) {}",
            r#"(loop for-c init:(let target:(name "i") value:(literal int "0")) cond:(binary < left:(name "i") right:(name "n")) step:(assign + target:(name "i") value:(literal int "1")) body:(block))"#,
        ),
        ("for (;;);", r#"(loop infinite body:(block))"#),
        (
            "xs.map(x => x)",
            r#"(call callee:(member "map" object:(name "xs")) arg:(function param:(param "x") body:(block (return value:(name "x")))))"#,
        ),
        (
            "new a.T(1)",
            r#"(call callee:(member "T" object:(name "a")) arg:(literal int "1"))"#,
        ),
        ("this.x", r#"(member "x" object:(this))"#),
        (
            "await f()",
            r#"(unary await value:(call callee:(name "f")))"#,
        ),
        ("`a${b}`", r#"(template "`a${b}`" part:(name "b"))"#),
        (
            "a, b, c",
            r#"(binary comma left:(binary comma left:(name "a") right:(name "b")) right:(name "c"))"#,
        ),
        (
            "switch (a) { case 1: case 2: f(); default: }",
            r#"(switch subject:(name "a") case:(case pattern:(literal int "1") pattern:(literal int "2") body:(block (call callee:(name "f")))) case:(case body:(block)))"#,
        ),
        (
            "import a, { b as c } from 'x/y'",
            r#"(import "x.y" (import-name "default" target:(name "a")) (import-name "b" target:(name "c")))"#,
        ),
        (
            "const { a, b: c } = require('./m')",
            r#"(import "./m" (import-name "a") (import-name "b" target:(name "c")))"#,
        ),
        (
            "const m = require('m')",
            r#"(import "m" (import-name "*" target:(name "m")))"#,
        ),
        (
            "export default f()",
            r#"(let target:(name "default") value:(call callee:(name "f")))"#,
        ),
        (
            "<A b=\"c\" d>x {e} <i/></A>",
            r#"(call callee:(name "A") arg:(named-arg "b" value:(literal str "\"c\"")) arg:(named-arg "d" value:(literal bool "true")) arg:(literal str "x") arg:(name "e") arg:(call callee:(name "i")))"#,
        ),
    ] {
        assert_eq!(body(&JavaScript, source), expected, "{source}");
    }
}

#[test]
fn typescript_speaks_the_shared_words() {
    for (source, expected) in [
        (
            "let x: Map<string, A[]> = y!",
            r#"(let target:(name "x") type:(type "Map<string,A[]>" (type "string") (type "A[]" (type "A"))) value:(unary non-null value:(name "y")))"#,
        ),
        (
            "f<T>(x as U)",
            r#"(call callee:(name "f") type:(type "T") arg:(cast type:(type "U") value:(name "x")))"#,
        ),
        (
            "type U = A | /* no */ 'b c' | B",
            r#"(class alias "U" type:(type "A|'bc'|B" (type "A") (type "'bc'") (type "B")))"#,
        ),
        (
            "interface I extends J { a: T; m(): void }",
            r#"(class interface "I" base:(type "J") body:(block (let target:(name "a") type:(type "T")) (function "m" type:(type "void"))))"#,
        ),
        (
            "class A extends B<T> implements C {}",
            r#"(class struct "A" base:(index object:(name "B") index:(type "T")) base:(type "C") body:(block))"#,
        ),
        (
            "enum E { A = 1, B }",
            r#"(class enum "E" body:(block (let target:(name "A") value:(literal int "1")) (let target:(name "B"))))"#,
        ),
        (
            "import x = require('x')",
            r#"(import "x" (import-name "*" target:(name "x")))"#,
        ),
    ] {
        assert_eq!(body(&TypeScript, source), expected, "{source}");
    }
}

#[test]
fn flags_tell_what_the_dump_does_not() {
    let source =
        "export class A { private static async f() {} #g() {} get h() {} constructor() {} }
        function hidden() {}
        function shown() {}
        export { shown };
        declare function d(): void;
        declare function e(): void;
        export { e as other };
        const v = <div/>;";
    let tree = read(&Tsx, source);
    let flags = |name: &str| {
        let id = tree
            .functions()
            .find(|f| tree.name(*f) == name)
            .expect(name);
        tree.node(id).flags
    };
    assert_eq!(
        flags("f"),
        flag::METHOD | flag::PRIVATE | flag::STATIC | flag::ASYNC
    );
    assert_eq!(flags("#g"), flag::METHOD | flag::PRIVATE);
    assert_eq!(flags("h"), flag::METHOD | flag::ACCESSOR);
    assert_eq!(flags("constructor"), flag::METHOD | flag::CONSTRUCTOR);
    assert_eq!(flags("hidden"), flag::PRIVATE);
    assert_eq!(flags("shown"), 0);
    assert_eq!(flags("d"), flag::PRIVATE | flag::DECLARATION);
    assert_eq!(flags("e"), flag::DECLARATION);
    let intrinsic = tree.nodes.iter().find(|n| n.kind == Kind::Call).unwrap();
    assert!(intrinsic.is(flag::MACRO));
}

#[test]
fn a_broken_file_keeps_its_healthy_functions() {
    let source = "function ok(x) { return x }\nfunction broken( { if (\n\nfunction fine(y) { return y }\nclass K { good() {} bad( { } also() {} }\n";
    for adapter in [&JavaScript as &dyn Adapter, &TypeScript, &Tsx] {
        let tree = read(adapter, source);
        let names: Vec<_> = tree.functions().map(|f| tree.name(f)).collect();
        assert!(
            names.contains(&"ok") && names.contains(&"fine"),
            "{names:?}"
        );
        assert!(tree.coverage().unread > 0);
    }
    // Every prefix of a file is a broken file.
    let whole = include_str!("everything.tsx");
    for (end, _) in whole.char_indices() {
        read(&Tsx, &whole[..end]);
        read(&JavaScript, &whole[..end]);
    }
}

#[test]
fn extreme_nesting_does_not_overflow() {
    for (open, middle, close) in [
        ("(", "1", ")"),
        ("[", "", "]"),
        ("a(", "", ")"),
        ("{", "", "}"),
    ] {
        let deep = format!("{}{middle}{}", open.repeat(20_000), close.repeat(20_000));
        read(&JavaScript, &deep);
        read(&TypeScript, &deep);
    }
    for joint in [" + ", ", ", " = ", " ? 1 : "] {
        read(&JavaScript, &vec!["a"; 20_000].join(joint));
    }
    read(
        &TypeScript,
        &format!("type T = {}", vec!["A"; 20_000].join(" | ")),
    );
}

#[test]
fn flow_and_bare_ampersands_are_read() {
    let tree = read(&JavaScript, "// @flow\nfunction f(x: number, y: ?string): Array<T> { return <a b=\"?x=1&y=2\">Q & A &amp; {x & 1}</a>; }");
    assert!(tree.unread.is_empty());
    let source = "const v = <a b=\"?x=1&y=2\">Q & A &amp; {x & 1}</a>;";
    assert_eq!(
        body(&Tsx, source),
        r#"(let target:(name "v") value:(call callee:(name "a") arg:(named-arg "b" value:(literal str "\"?x=1&y=2\"")) arg:(literal str "Q & A &amp;") arg:(binary & left:(name "x") right:(literal int "1"))))"#
    );
}

#[test]
fn what_the_grammar_does_not_know_is_mended() {
    let source = "interface G {\n  <T>(x: T): T['a']\n  // Two.\n  <T>(x: T, y: T): T\n}\nexport type * from './x'\n";
    for adapter in [&TypeScript as &dyn Adapter, &Tsx] {
        let tree = read(adapter, source);
        assert!(tree.unread.is_empty());
        assert_eq!(tree.functions().count(), 2);
    }
    let source = "let a: { b?: import('svelte').Snippet<[{ n: number }]>; c: import('../x').Item[] } = d;\nconst later = () => import('./y').then(f);\n";
    for adapter in [&TypeScript as &dyn Adapter, &Tsx] {
        let tree = read(adapter, source);
        assert!(tree.unread.is_empty(), "{}", tree.dump(0));
        assert!(!tree.dump(0).contains("__import"), "{}", tree.dump(0));
    }
    let source = "vi.mock('./x', async (load) => {\n  const real = await load<typeof import('./x')>();\n  const some = await load<Partial<typeof import(\"./(y)/z\")>>();\n  return { ...real, some };\n});\n";
    for adapter in [&TypeScript as &dyn Adapter, &Tsx] {
        let tree = read(adapter, source);
        assert!(tree.unread.is_empty(), "{}", tree.dump(0));
        assert!(["typeof import('./x')", "typeof import(\"./(y)/z\")"].iter().all(|t| tree.dump(0).contains(&format!("{t:?}")[1..format!("{t:?}").len() - 1])), "{}", tree.dump(0));
    }
}

/// Names the grammar takes for modifiers, and `import('x').infer<…>`.
#[test]
fn names_the_grammar_takes_for_modifiers_are_read() {
    for source in [
        "export interface RecordItem {\n  id: string;\n  abstract: string;\n}\n",
        "export type RecordItem = { abstract?: string; accessor: number };\n",
        "export class RecordItem { abstract: string; accessor?: number }\n",
        "export interface A { x: import('zod').infer<typeof import('pkg').schema>; }\n",
        "export function f(using: string) { return using; }\n",
    ] {
        for adapter in [&TypeScript as &dyn Adapter, &Tsx] {
            let tree = read(adapter, source);
            assert!(tree.unread.is_empty(), "{source}: {}", tree.dump(0));
        }
    }
    let tree = read(&Tsx, "export function View() { const using = 'hi'; return <p>{using}</p>; }\n");
    assert!(tree.unread.is_empty(), "{}", tree.dump(0));
    assert_eq!(tree.functions().count(), 1);
    let tree = read(&TypeScript, "export interface A { x: import('zod').infer<typeof import('pkg').schema>; }\n");
    assert!(tree.dump(0).contains("infer"), "{}", tree.dump(0));
    assert!(!tree.dump(0).contains("__import"), "{}", tree.dump(0));
    // The modifier and the declaration, where they are those, stay as they are.
    let tree = read(&TypeScript, "export abstract class C {\n  accessor z = 1;\n  abstract draw(): void;\n}\nusing file = open(1);\n");
    assert!(tree.unread.is_empty(), "{}", tree.dump(0));
    assert!(tree.dump(0).contains("\"draw\""), "{}", tree.dump(0));
    // Still wrong.
    assert!(!read(&TypeScript, "export interface RecordItem {\n  abstract: ;\n}\n").unread.is_empty());
}

/// Newer than the grammar: read whole, and nothing of what is written is lost.
#[test]
fn what_is_newer_than_the_grammar_is_read() {
    for (source, kept) in [
        (r"type P<S extends string> = S extends `\\${infer R}` ? P<R> : S;", r"\\"),
        (r"type Q<S extends string> = S extends `\`${infer R}\`` ? R : `a\${S}\n${S}`;", "`"),
        ("class C<in out T> { x!: T }", "C"),
        ("interface I<out A, in B extends A> { f(b: B): A }", "I"),
        ("type F<\n  in A,\n  out B,\n> = (a: A) => B;", "F"),
    ] {
        for adapter in [&TypeScript as &dyn Adapter, &Tsx] {
            let text = format!("{source}\nexport function f(a: number) {{ return `\\n${{a}}` + [a, out as string].length; }}\n");
            let tree = read(adapter, &text);
            assert!(tree.unread.is_empty(), "{source}: {}", tree.dump(0));
            assert!(tree.strings.iter().any(|s| s.contains(kept)) && !tree.strings.iter().any(|s| s.contains(['\u{1}', '\u{2}', '\u{3}', '\u{4}'])), "{}", tree.dump(0));
        }
    }
    // Still wrong.
    assert!(!read(&TypeScript, "class C<in out T { }").unread.is_empty());
}

/// Contract 4: every word of the source is in the tree. `SCI_CORPUS=<dir>`
/// checks real files too.
#[test]
fn everything_is_read_and_nothing_is_lost() {
    for (adapter, source) in [
        (&JavaScript as &dyn Adapter, include_str!("everything.js")),
        (&TypeScript, include_str!("everything.ts")),
        (&Tsx, include_str!("everything.tsx")),
    ] {
        let tree = read(adapter, source);
        let holes: Vec<_> = tree
            .nodes
            .iter()
            .filter(|n| matches!(n.kind, Kind::Opaque | Kind::Unread))
            .map(|n| &source[n.start as usize..n.end as usize])
            .collect();
        assert!(
            holes.is_empty() && tree.unread.is_empty(),
            "{holes:?} {:?}",
            tree.unread
        );
        assert_eq!(lost(adapter, source, &tree), Vec::<String>::new());
    }
    let Ok(root) = std::env::var("SCI_CORPUS") else {
        return;
    };
    let mut stack = vec![std::path::PathBuf::from(root)];
    while let Some(path) = stack.pop() {
        if path.is_dir() && !path.is_symlink() {
            stack.extend(
                std::fs::read_dir(&path)
                    .unwrap()
                    .flatten()
                    .map(|e| e.path()),
            );
            continue;
        }
        let adapter: &dyn Adapter = match path.extension().and_then(|e| e.to_str()) {
            Some("ts" | "mts" | "cts") => &TypeScript,
            Some("tsx") => &Tsx,
            Some("js" | "mjs" | "cjs" | "jsx") => &JavaScript,
            _ => continue,
        };
        let Ok(source) = std::fs::read_to_string(&path) else {
            continue;
        };
        if source.len() > 200_000 {
            continue;
        }
        let tree = adapter.read(&source);
        if tree.unread.is_empty() {
            for word in lost(adapter, &source, &tree).iter().take(3) {
                println!("{}: {word}", path.display());
            }
        }
    }
}

/// Words of the grammar's tree that no node above them spells.
fn lost(adapter: &dyn Adapter, source: &str, tree: &Tree) -> Vec<String> {
    let mut parser = ts::Parser::new();
    parser.set_language(&adapter.grammar()).unwrap();
    let parsed = parser.parse(source, None).unwrap();
    let mut out = Vec::new();
    let mut stack = vec![parsed.root_node()];
    while let Some(node) = stack.pop() {
        let mut cursor = node.walk();
        let kids: Vec<_> = node.named_children(&mut cursor).collect();
        let leaf = kids.is_empty() || matches!(node.kind(), "string" | "regex");
        if !leaf {
            stack.extend(kids);
        }
        let text = &source[node.byte_range()];
        // Type parameters have no word in the vocabulary.
        let skipped = matches!(
            node.kind(),
            "type_parameters"
                | "comment"
                | "hash_bang_line"
                | "jsx_closing_element"
                | "optional_chain"
                | "accessibility_modifier"
                | "override_modifier"
                | "debugger_statement"
                | "import_attribute"
                | "string_fragment"
                | "escape_sequence"
        );
        if skipped {
            for _ in 0..if leaf { 0 } else { node.named_child_count() } {
                stack.pop();
            }
            continue;
        }
        let silent = matches!(
            node.kind(),
            "this"
                | "super"
                | "statement_block"
                | "empty_statement"
                | "class_body"
                | "object"
                | "array"
                | "arguments"
                | "formal_parameters"
                | "return_statement"
                | "import"
                | "break_statement"
                | "continue_statement"
                | "yield_expression"
                | "jsx_expression"
                | "object_pattern"
                | "array_pattern"
                | "interface_body"
                | "template_string"
                | "export_clause"
                | "named_imports"
                | "jsx_opening_element"
                | "enum_body"
                | "switch_default"
                | "meta_property"
                | "program"
        );
        if leaf
            && !silent
            && text != "require"
            && !text.trim().is_empty()
            && !spelled(tree, node, text)
        {
            let line = source[..node.start_byte()].lines().count();
            out.push(format!("{line}: {} {text}", node.kind()));
        }
    }
    out
}

fn spelled(tree: &Tree, node: ts::Node<'_>, text: &str) -> bool {
    let bare: String = text.split_whitespace().collect();
    let bare = bare.trim_matches(['"', '\'']).replace('/', ".");
    // Layout around a JSX text is not kept.
    let start = (node.end_byte() - text.trim_start().len()) as u32;
    let end = start + text.trim().len() as u32;
    let mut stack = vec![0];
    while let Some(id) = stack.pop() {
        let name = tree.name(id);
        let own: String = name.split_whitespace().collect();
        if id != 0 && own.replace('/', ".").contains(&bare) {
            return true;
        }
        stack.extend(tree.children(id).filter(|c| {
            let c = tree.node(*c);
            c.start <= start && end <= c.end
        }));
    }
    false
}
