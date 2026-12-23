use sci_frontend_ts::classify_exclusion;

fn dense_single_line(bytes: usize) -> String {
    let mut source = String::with_capacity(bytes + 4);
    let mut index = 0usize;
    while source.len() < bytes {
        source.push_str(&format!("a{index}=1;"));
        index += 1;
    }
    source
}

#[test]
fn excludes_dependency_and_output_directories_case_insensitive() {
    for (path, segment) in [
        ("src/node_modules/pkg/index.js", "node_modules"),
        ("src/NODE_MODULES/pkg/index.ts", "node_modules"),
        ("dist/app.js", "dist"),
        ("packages/web/DiSt/app.ts", "dist"),
        ("build/out.js", "build"),
        ("vendor/library/index.mjs", "vendor"),
        ("src\\node_modules\\pkg\\index.ts", "node_modules"),
        ("src\\Build\\out.ts", "build"),
    ] {
        let info = classify_exclusion(path, "const x = 1;\n").unwrap();
        assert!(
            info.reason.to_ascii_lowercase().contains(segment),
            "{}",
            info.reason
        );
        assert_eq!(info.bytes, "const x = 1;\n".len());
    }
    for path in [
        "src/mydist/app.ts",
        "src/builder.ts",
        "src/vendorish/index.ts",
        "src/node_modules_backup/index.ts",
        "src/dist-utils/app.ts",
        "src/my_vendor/app.ts",
    ] {
        assert_eq!(classify_exclusion(path, "const x = 1;\n"), None, "{path}");
    }
}

#[test]
fn excludes_minified_and_bundled_js_filenames() {
    for path in [
        "public/app.min.js",
        "public/APP.MIN.JS",
        "public/library.bundle.js",
        "public/module.min.mjs",
        "public/module.min.cjs",
        "public/chunk.bundle.mjs",
        "public/chunk.bundle.cjs",
    ] {
        let info = classify_exclusion(path, "export const x = 1;\n").unwrap();
        assert!(
            info.reason.contains("minified") || info.reason.contains("bundle"),
            "{path}: {}",
            info.reason
        );
    }
    for path in [
        "src/app.min.ts",
        "src/app.bundle.tsx",
        "src/min.js.ts",
        "src/bundle.mjs.ts",
        "src/min.json",
        "src/bundle.css",
    ] {
        assert_eq!(
            classify_exclusion(path, "export const x = 1;\n"),
            None,
            "{path}"
        );
    }
}

#[test]
fn preserves_declaration_files_for_types() {
    for path in ["types/index.d.ts", "pkg/index.d.mts", "pkg/index.d.cts"] {
        assert_eq!(
            classify_exclusion(path, "export declare function f(x: number): string;\n"),
            None,
            "{path}"
        );
    }
    for path in [
        "node_modules/pkg/index.d.ts",
        "dist/types.d.mts",
        "build/types.d.cts",
    ] {
        assert!(
            classify_exclusion(path, "export declare const x: number;\n").is_some(),
            "{path}"
        );
    }
}

#[test]
fn detects_webpack_bootstraps() {
    for source in [
        "var __webpack_require__ = function (id) { return modules[id]; };",
        "const value = __webpack_require__(42);",
        "(self.webpackChunk = self.webpackChunk || []).push([[1], { 2: function () {} }]);",
        "module.exports = __webpack_require__;",
    ] {
        let info = classify_exclusion("assets/main.js", source).unwrap();
        assert!(info.reason.contains("webpack"), "{}", info.reason);
    }
}

#[test]
fn detects_rollup_and_vite_wrappers() {
    for source in [
        "(function (global, factory) { typeof exports === 'object' ? factory(exports) : factory(global.lib = {}); })(this, function (exports) { 'use strict'; });",
        "(function (exports) { 'use strict'; Object.defineProperty(exports, '__esModule', { value: true }); return exports; })({});",
        "function getDefaultExportFromCjs(x) { return x && x.__esModule ? x.default : x; }",
    ] {
        let info = classify_exclusion("assets/vendor.js", source).unwrap();
        assert!(info.reason.contains("Rollup"), "{}", info.reason);
    }
    for source in [
        "const __vite__mapDeps = (i, m = __vite__mapDeps) => i.map((x) => m[x]);",
        "export const load = () => __vitePreload(() => import('./x.js'), []);",
    ] {
        let info = classify_exclusion("assets/app.js", source).unwrap();
        assert!(info.reason.contains("Vite"), "{}", info.reason);
    }
}

#[test]
fn detects_parcel_esbuild_browserify_and_systemjs_bootstraps() {
    let cases = [
        ("parcelRequire = function (name) { return modules[name]; };", "Parcel"),
        ("newRequire(id, parent) with parcelRequire fallback", "Parcel"),
        ("var __toCommonJS = (mod) => __copyProps({}, mod);", "esbuild"),
        ("var __commonJS = (cb, mod) => function () {};", "esbuild"),
        ("(function(){function r(e,n,t){function o(i,f){if(!n[i]){}} return o} })([]);", "Browserify"),
        ("System.register([], function (exports, context) { return { execute: function () {} }; });", "SystemJS"),
        ("System.register", "SystemJS"),
        ("var __toCommonJS;", "esbuild"),
    ];
    for (source, marker) in cases {
        let info = classify_exclusion("assets/bundle.js", source).unwrap();
        assert!(info.reason.contains(marker), "{marker}: {}", info.reason);
    }
}

#[test]
fn bootstrap_words_inside_strings_and_comments_do_not_exclude() {
    let source = r#"
const text = "__webpack_require__(1) __toCommonJS(";
// System.register([], function () {}) parcelRequire =
/* __vitePreload(() => import("./x"), []) */
const other = `(function (global, factory) { factory(); })`;
export { text, other };
"#;
    assert_eq!(classify_exclusion("src/util.ts", source), None);
}

#[test]
fn minification_heuristic_excludes_dense_large_single_line() {
    let source = dense_single_line(33_000);
    assert!(source.len() >= 32 * 1024);
    assert!(source.lines().count() == 1);
    let info = classify_exclusion("src/generated.js", &source).unwrap();
    assert_eq!(info.reason, "minified token density");
    assert_eq!(info.bytes, source.len());
    assert!(info.max_line_bytes > 8192);
    assert!(info.whitespace_ratio < 0.05);
    assert!(info.median_tokens_per_line > 1000.0);
}

#[test]
fn minification_heuristic_requires_size_threshold() {
    let source = dense_single_line(24_000);
    assert!(source.len() >= 8192 && source.len() < 32 * 1024);
    assert_eq!(classify_exclusion("src/compact.js", &source), None);
}

#[test]
fn minification_heuristic_requires_long_line_and_dense_median() {
    let mut source = String::new();
    while source.len() < 40 * 1024 {
        source.push_str("a=1;b=2;c=3;d=4;\n");
    }
    assert!(source.len() >= 32 * 1024);
    assert!(source.lines().all(|line| line.len() <= 8192));
    assert_eq!(classify_exclusion("src/source.js", &source), None);
}

#[test]
fn minification_heuristic_requires_low_non_string_whitespace() {
    let mut source = String::with_capacity(36_000);
    let mut index = 0usize;
    while source.len() < 35_000 {
        source.push_str(&format!("a{index} = 1; "));
        index += 1;
    }
    assert!(source.len() >= 32 * 1024);
    assert_eq!(source.lines().count(), 1);
    assert_eq!(classify_exclusion("src/formatted.js", &source), None);
}

#[test]
fn large_multiline_template_literal_is_not_excluded() {
    let mut source = String::from("export const template = `\n");
    for line in 0..500 {
        source.push_str(&format!("line {line}: {}\n", "alpha beta gamma ".repeat(8)));
    }
    source.push_str("`;\n");
    assert!(source.len() >= 32 * 1024);
    assert_eq!(classify_exclusion("src/template.ts", &source), None);
}

#[test]
fn large_template_with_one_very_long_line_is_not_excluded() {
    let mut source = String::from("export const template = `\n");
    source.push_str(&"dense-code-without-spaces=".repeat(1500));
    source.push_str("\n`;\n");
    assert!(source.len() >= 32 * 1024);
    assert_eq!(classify_exclusion("src/template.ts", &source), None);
}

#[test]
fn large_comment_and_escaped_string_content_is_not_excluded() {
    let mut source = String::from("/*\n");
    source.push_str(&"a=1;".repeat(10_000));
    source.push_str("\n*/\nexport const escaped = \"a\\\"b\\\\c\";\n");
    assert!(source.len() >= 32 * 1024);
    assert_eq!(classify_exclusion("src/commented.ts", &source), None);
}

#[test]
fn large_unicode_content_is_not_excluded() {
    let mut source = String::from("export const greeting = `\n");
    for _ in 0..1200 {
        source.push_str("你好世界 🚀 café naïve — ");
    }
    source.push_str("\n`;\n");
    assert!(source.len() >= 32 * 1024);
    assert_eq!(classify_exclusion("src/unicode.ts", &source), None);
    let identifiers = "算术 = 一 + 二;\n".repeat(3000);
    assert!(identifiers.len() >= 32 * 1024);
    assert_eq!(classify_exclusion("src/unicode.ts", &identifiers), None);
}

#[test]
fn compact_handwritten_code_under_threshold_is_not_excluded() {
    let source = "function add(a,b){return a+b};".repeat(900);
    assert!(source.len() > 8192 && source.len() < 32 * 1024);
    assert_eq!(classify_exclusion("src/handwritten.js", &source), None);
}

#[test]
fn exclusion_info_reports_metrics_for_small_and_excluded_sources() {
    let source = "const a = 1;\nconst bb = 2;\n";
    let info = classify_exclusion("dist/app.js", source).unwrap();
    assert_eq!(info.bytes, source.len());
    let max_line = source
        .lines()
        .map(str::len)
        .max()
        .expect("at least one line");
    assert_eq!(info.max_line_bytes, max_line);
    assert_eq!(info.max_line_bytes, "const bb = 2;".len());
    assert!(info.whitespace_ratio > 0.0 && info.whitespace_ratio < 1.0);
    assert!(info.median_tokens_per_line >= 3.0);
}

#[test]
fn ordinary_source_files_are_not_excluded() {
    let sources = [
        "import { z } from 'zod'; export const schema = z.object({ name: z.string() });",
        "export class UserService { constructor(private repo) {} async find(id) { return this.repo.get(id); } }",
        "const handler = async (c) => c.json({ ok: true });",
        "function render() { return <div className=\"x\">{name}</div>; }",
    ];
    for source in sources {
        assert_eq!(
            classify_exclusion("src/index.tsx", source),
            None,
            "{source}"
        );
    }
}
