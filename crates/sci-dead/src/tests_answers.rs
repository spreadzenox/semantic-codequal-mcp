//! What a class has to hold because an interface, a protocol or a base asks for
//! it is never told, in each language; what stands beside it still is.
use crate::tests::run;

/// All that is told, in any group, by its name alone.
fn told(files: &[(&str, &str)]) -> Vec<String> {
    let report = run(files);
    for f in &report.found {
        // Seen when a test fails.
        println!("{}:{} {} {}: {} {:?}", f.path, f.line, f.name, f.group, f.why, f.check);
    }
    let mut out: Vec<String> = report.found.iter().filter(|f| f.kind != "dependency").map(|f| f.name.clone()).collect();
    out.sort();
    out
}

#[test]
fn csharp() {
    let all = told(&[
        ("App.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>\n"),
        ("One.cs", "using Lib;\npublic partial class One : IOutside\n{\n    ILogin IOutside.CreateLogin(string name)\n    {\n        return new Login(name);\n    }\n\n    int IOutside.Depth { get { return 3; } }\n}\n"),
        ("One.Part.cs", "public partial class One\n{\n    public int Outer(int a)\n    {\n        return a * 2;\n    }\n}\n"),
        ("Two.cs", "public class Two : Impl, Lib.IDeep { }\npublic class Impl\n{\n    public int Deep(int a)\n    {\n        return a * 2;\n    }\n}\npublic class Base\n{\n    public virtual int Step(int a)\n    {\n        return a * 2;\n    }\n}\npublic class Three : Base\n{\n    public override int Step(int a)\n    {\n        return a * 3;\n    }\n}\npublic class Plain\n{\n    public int Spare(int a)\n    {\n        return a * 2;\n    }\n}\n"),
        ("Program.cs", "public static class Program\n{\n    public static void Main() { Show(new One(), new Two(), new Three(), new Plain()); }\n    static void Show(params object[] all) { System.Console.WriteLine(all); }\n}\n"),
    ]);
    assert_eq!(all, ["Plain.Spare"]);
}

#[test]
fn java() {
    let all = told(&[("A.java", "import org.lib.*;\n\nabstract class Mid implements Outside { }\nclass One extends Mid {\n  public int outer(int a) {\n    return a * 2;\n  }\n}\nclass Impl {\n  public int deep(int a) {\n    return a * 2;\n  }\n}\nclass Two extends Impl implements Deep { }\nenum Kind implements Outside {\n  A;\n  public int outer(int a) {\n    return a * 2;\n  }\n}\nclass Plain {\n  int spare(int a) {\n    return a * 2;\n  }\n}\npublic class A {\n  public static void main(String[] v) {\n    System.out.println(new One() + \"\" + new Two() + Kind.A + new Plain());\n  }\n}\n")]);
    assert_eq!(all, ["Plain.spare"]);
}

#[test]
fn kotlin() {
    let all = told(&[("A.kt", "import org.lib.*\n\nopen class Impl {\n  fun deep(a: Int): Int {\n    return a * 2\n  }\n}\nclass Two : Impl(), Deep\nopen class Base {\n  open fun step(a: Int): Int {\n    return a * 2\n  }\n}\nclass Three : Base() {\n  override fun step(a: Int): Int {\n    return a * 3\n  }\n}\nobject Four : Outside {\n  override val seen = 3\n  override fun outer(a: Int): Int {\n    return a * 2\n  }\n}\nclass Plain {\n  fun spare(a: Int): Int {\n    return a * 2\n  }\n}\nfun main() {\n  println(listOf(Two(), Three(), Four, Plain()))\n}\n")]);
    assert_eq!(all, ["Plain.spare"]);
}

#[test]
fn swift() {
    let all = told(&[
        ("One.swift", "import Lib\n\nstruct One {\n  let n: Int\n}\nclass Impl {\n  func deep(_ a: Int) -> Int {\n    return a * 2\n  }\n}\nclass Two: Impl {}\nclass Base {\n  func step(_ a: Int) -> Int {\n    return a * 2\n  }\n}\nclass Three: Base {\n  override func step(_ a: Int) -> Int {\n    return a * 3\n  }\n}\nstruct Plain {\n  func spare(_ a: Int) -> Int {\n    return a * 2\n  }\n}\n"),
        ("One+Outside.swift", "import Lib\n\nextension One: Outside {}\nextension Two: Deep {}\nextension One {\n  func outer(_ a: Int) -> Int {\n    return a * 2\n  }\n}\n"),
        ("main.swift", "print(One(n: 1), Two(), Three(), Plain())\n"),
    ]);
    assert_eq!(all, ["Plain.spare"]);
}

#[test]
fn php() {
    let all = told(&[("a.php", "<?php\nnamespace App;\nuse Lib\\{Outside, Deep};\ntrait Shares {\n  public function outer($a) {\n    return $a * 2;\n  }\n}\nclass One implements Outside { use Shares; }\nclass Impl {\n  public function deep($a) {\n    return $a * 2;\n  }\n}\nclass Three extends Impl implements Deep { }\nclass Plain {\n  public function spare($a) {\n    return $a * 2;\n  }\n}\nvar_dump(new One(), new Three(), new Plain());\n")]);
    assert_eq!(all, ["Plain.spare"]);
}

#[test]
fn rust() {
    let all = told(&[
        ("Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\n\n[dependencies]\nlib = \"1\"\n"),
        ("src/main.rs", "struct One;\nimpl lib::Outside for One {\n    type Item = i32;\n    const DEPTH: usize = 3;\n    fn outer(&self, a: i32) -> i32 {\n        a * 2\n    }\n}\nimpl<'a> lib::Wide<'a> for &'a One {\n    fn wide(&self, a: i32) -> i32 {\n        a * 2\n    }\n}\nimpl One {\n    fn spare(&self, a: i32) -> i32 {\n        a * 2\n    }\n}\nfn main() {\n    lib::take(One);\n}\n"),
    ]);
    assert_eq!(all, ["One.spare"]);
}

#[test]
fn python() {
    let all = told(&[("main.py", "import sys\nfrom abc import ABC, abstractmethod\nfrom typing import Protocol\n\nimport lib\nfrom lib import Outside\n\n\nclass Own(Protocol):\n    def alpha(self, a): ...\n\n\ndef take(x: Own):\n    print(x)\n\n\nclass Base(ABC):\n    @abstractmethod\n    def beta(self, a):\n        \"\"\"What it costs.\"\"\"\n\n\nclass One(Base, Outside):\n    def alpha(self, a):\n        return a * 2\n\n    def beta(self, a):\n        return a * 2\n\n    def outer(self, a):\n        return a * 2\n\n    def __enter__(self):\n        return self\n\n\nclass Three:\n    def alpha(self, a):\n        return a * 2\n\n\nclass Taken:\n    def deep(self, a):\n        return a * 2\n\n\nclass Tee:\n    def write(self, a):\n        return a * 2\n\n\nclass Collector:\n    def collect(self):\n        return 1\n\n\nclass Plain:\n    def spare(self, a):\n        return a * 2\n\n\nlib.take(Taken())\nsys.stdout = Tee()\nkept = Collector()\nlib.REGISTRY.register(kept)\ntake(Three())\nprint(One(), Plain())\n")]);
    assert_eq!(all, ["Plain.spare"]);
}

#[test]
fn typescript() {
    let all = told(&[
        ("package.json", "{\"name\": \"a\", \"private\": true, \"main\": \"main.ts\"}"),
        ("main.ts", "import { Deep, Outside } from 'lib';\n\ninterface Own {\n  alpha(a: number): number;\n}\nclass One extends Outside {\n  outer(a: number) {\n    return a * 2;\n  }\n}\nclass Impl {\n  deep(a: number) {\n    return a * 2;\n  }\n}\nclass Two extends Impl implements Deep {}\nclass Three {\n  alpha(a: number) {\n    return a * 2;\n  }\n}\nclass Plain {\n  spare(a: number) {\n    return a * 2;\n  }\n}\nconst own: Own = new Three();\nconsole.log(new One(), new Two(), own, new Plain());\n"),
    ]);
    assert_eq!(all, ["Plain.spare"]);
}

#[test]
fn go() {
    let all = told(&[
        ("go.mod", "module a\n\ngo 1.22\n"),
        ("main.go", "package main\n\nimport \"example.org/lib\"\n\ntype Own interface{ Alpha(a int) int }\n\ntype One struct{}\n\nfunc (o One) Alpha(a int) int {\n\treturn a * 2\n}\n\nfunc (o One) Outer(a int) int {\n\treturn a * 2\n}\n\ntype Plain struct{}\n\nfunc (p Plain) spare(a int) int {\n\treturn a * 2\n}\n\nvar _ Own = One{}\nvar kept = Plain{}\n\nfunc main() {\n\tlib.Take(One{})\n\tprintln(kept)\n}\n"),
    ]);
    assert_eq!(all, ["Plain.spare"]);
}

#[test]
fn bases_and_embedded_types_from_outside() {
    let all = told(&[
        ("wrap.py", "from twisted.internet import protocol\nfrom zope.interface import implementer\nfrom twisted.internet.interfaces import ITransport\n\n\nclass Wrapper(protocol.Protocol):\n    def connectionMade(self):\n        return 1\n\n    def pauseProducing(self):\n        return 2\n\n\n@implementer(ITransport)\nclass Other:\n    def writeSequence(self, rows):\n        return rows\n\n\nprint(Wrapper(), Other())\n"),
        ("go.mod", "module ex\n\ngo 1.22\n"),
        ("k/k.go", "package k\n\nimport (\n\t\"io\"\n\t\"net\"\n\n\t\"example.com/codec\"\n)\n\ntype growing struct{ r io.Reader }\n\nfunc (f *growing) ReadFrame() ([]byte, error) { return io.ReadAll(f.r) }\n\nfunc (f *growing) IsSafe() bool { return true }\n\nfunc New(r io.Reader) codec.Framer { return &growing{r: r} }\n\ntype plain struct{ net.Conn }\n\nfunc (p *plain) SyscallConn() int { return 1 }\n\nfunc Wrap(c net.Conn) *plain { return &plain{c} }\n"),
        ("main.go", "package main\n\nimport \"ex/k\"\n\nfunc main() {\n\tprintln(k.New(nil), k.Wrap(nil))\n}\n"),
    ]);
    assert_eq!(all, [] as [&str; 0]);
}

#[test]
fn a_helper_that_a_test_calls_does_not_fall() {
    let report = run(&[
        ("go.mod", "module example.org/a\n\ngo 1.22\n"),
        ("main.go", "package main\n\nfunc main() {}\n\nfunc fetchRows(body string) []string {\n\tif body == \"\" {\n\t\treturn nil\n\t}\n\trows := parseRows(body)\n\treturn rows\n}\n\nfunc parseRows(body string) []string {\n\tvar out []string\n\tfor range body {\n\t\tout = append(out, body)\n\t}\n\treturn out\n}\n"),
        ("main_test.go", "package main\n\nimport \"testing\"\n\nfunc TestRows(t *testing.T) {\n\tif parseRows(\"a\") == nil {\n\t\tt.Fatal()\n\t}\n}\n"),
    ]);
    let groups: Vec<(&str, &str, usize)> = report.found.iter().map(|f| (f.name.as_str(), f.group, f.falls_with.len())).collect();
    assert_eq!(groups, [("fetchRows", "unused", 0), ("parseRows", "test_only", 0)]);
}

#[test]
fn examples_and_documents_use_what_they_name() {
    let all = told(&[
        ("pyproject.toml", "[project]\nname = \"shoplib\"\nversion = \"1\"\n"),
        ("README.md", "# shoplib\n\n    from shoplib import slugify\n    slugify(\"A b\")\n"),
        ("shop/__init__.py", "from shop.text import *\n"),
        ("shop/text.py", "def slugify(a):\n    return a.lower()\n\n\ndef spare(a):\n    return a.upper()\n"),
        ("Cargo.toml", "[package]\nname = \"kit\"\nversion = \"0.1.0\"\npublish = false\n"),
        ("src/lib.rs", "//! ```\n//! assert_eq!(kit::halve(4), 2);\n//! ```\n\npub fn halve(x: i32) -> i32 {\n    x / 2\n}\n"),
        ("package.json", "{\"name\": \"a\", \"private\": true, \"main\": \"web/main.ts\"}"),
        ("web/main.ts", "import { graphql } from './gql';\nimport './run';\n\nexport const fieldsFragment = graphql(`fragment AdminFields on Chain { id }`);\nexport const rowsFragment = graphql(`fragment Rows on Chain { id }`);\nexport const lostFragment = graphql(`fragment Lost on Chain { id }`);\n"),
        ("web/run.ts", "import { graphql } from './gql';\nimport { run } from 'lib';\n\nrun(graphql(`query All { chains { ...AdminFields ...Rows } }`));\n"),
        ("web/gql.ts", "export function graphql(text: string) {\n  return text;\n}\n"),
    ]);
    assert_eq!(all, ["lostFragment", "spare"]);
}

#[test]
fn an_index_taken_whole_gives_what_it_offers_again() {
    let all = told(&[
        ("package.json", "{\"name\": \"a\", \"private\": true, \"type\": \"module\", \"main\": \"main.ts\"}"),
        ("main.ts", "import * as tools from './tools/index.js';\n\nconsole.log(Object.values(tools));\n"),
        ("tools/index.ts", "export * from './clients.js';\nexport { rows as lines } from './rows.js';\n"),
        ("tools/clients.ts", "export function search(a: number) {\n  return a * 2;\n}\n"),
        ("tools/rows.ts", "export function rows(a: number) {\n  return a * 2;\n}\n\nexport function lost(a: number) {\n  return a * 2;\n}\n"),
    ]);
    assert_eq!(all, ["lost"]);
}

#[test]
fn a_type_that_declarations_have_to_name_keeps_its_word() {
    let of = |settings: &str| {
        let report = run(&[
            ("package.json", "{\"name\": \"a\", \"private\": true, \"type\": \"module\", \"main\": \"main.ts\"}"),
            ("tsconfig.json", settings),
            ("main.ts", "import { read } from './rows.js';\n\nconsole.log(read());\n"),
            ("rows.ts", "export interface Page {\n  rows: number;\n}\n\nexport function read(): Page {\n  return { rows: 1 };\n}\n"),
        ]);
        report.found.iter().find(|f| f.name == "Page").map(|f| f.risky)
    };
    assert_eq!(of("{\"compilerOptions\": {\"declaration\": true}}"), Some(true));
    assert_eq!(of("{}"), Some(false));
}

#[test]
fn a_name_that_another_class_has_too() {
    let report = run(&[
        ("package.json", "{\"name\": \"a\", \"private\": true, \"main\": \"main.js\"}"),
        ("main.js", "import { terrainPick } from './pick.js';\nimport './mesh.js';\n\nconsole.log(terrainPick.raycast(1) + terrainPick.raycast(2));\n"),
        ("pick.js", "class TerrainPick {\n  raycast(a) {\n    return a * 3;\n  }\n}\nexport const terrainPick = new TerrainPick();\n"),
        ("mesh.js", "function raycast(a) {\n  const b = a * 2;\n  return b;\n}\n\nfunction forgotten(a) {\n  const b = a * 2;\n  return b;\n}\n\nexport function other(a) {\n  const b = a * 2;\n  return b;\n}\n"),
        ("lib.py", "def raycast(a):\n    b = a * 2\n    return b\n"),
        ("run.py", "import lib\n\nprint(lib)\n"),
    ]);
    let why = |path: &str, name: &str| report.found.iter().find(|f| f.path == path && f.name == name).map(|f| f.why.as_str());
    assert_eq!(why("lib.py", "raycast"), Some("nothing uses this one: the 2 other `raycast` are on `TerrainPick`"));
    assert_eq!(why("mesh.js", "other"), Some("nothing in 6 files names it"));
}

/// Kept for somebody else, and the project says so.
#[test]
fn kept_for_others() {
    let two = |name: &str| format!("export function {name}() {{\n  const a = 1;\n  const b = 2;\n  return a + b;\n}}\n");
    let kit = "{\"aliases\":{\"components\":\"@/components\",\"ui\":\"@/components/ui\"}}";
    let card = format!("export function Card() {{\n  return 1;\n}}\n{}", two("CardFooter"));
    let (menu, mine) = (two("Menu"), format!("{}console.log(Shown());\nfunction Shown() {{ return 1; }}\n", two("Mine")));
    let all = told(&[("package.json", "{\"name\":\"a\",\"private\":true,\"main\":\"src/main.ts\"}"), ("components.json", kit), ("src/main.ts", "import { Card } from './components/ui/card';\nimport './components/mine';\nconsole.log(Card());\n"), ("src/components/ui/card.ts", &card), ("src/components/ui/menu.ts", &menu), ("src/components/mine.ts", &mine)]);
    assert_eq!(all, ["CardFooter", "Mine", "menu.ts"]);
    let shown = |files: &[(&str, &str)]| -> Vec<String> { run(files).short().found.into_iter().map(|f| f.name).collect() };
    assert_eq!(shown(&[("package.json", "{\"name\":\"a\",\"private\":true,\"main\":\"src/main.ts\"}"), ("components.json", kit), ("src/main.ts", "import { Card } from './components/ui/card';\nimport './components/mine';\nconsole.log(Card());\n"), ("src/components/ui/card.ts", &card), ("src/components/ui/menu.ts", &menu), ("src/components/mine.ts", &mine)]), ["Mine"]);

    let snips = "public class Snips\n{\n    // begin-snippet: UseIt\n    public int UseIt(int a)\n    {\n        int b = a;\n        return b * 2;\n    }\n    // end-snippet\n\n    public int Lost(int a)\n    {\n        int b = a;\n        return b * 2;\n    }\n}\npublic static class Program\n{\n    public static void Main() { System.Console.WriteLine(new Snips()); }\n}\n";
    assert_eq!(shown(&[("App.csproj", "<Project><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>"), ("P.cs", snips)]), ["Snips.Lost"]);

    let mover = "namespace Shop\n{\n    public static class Mover\n    {\n        public static float MoveBy(float a)\n        {\n            return a * 2;\n        }\n\n        static float Hidden(float a)\n        {\n            float b = a;\n            return b * 2;\n        }\n    }\n}\n";
    assert_eq!(told(&[("package.json", "{\"name\":\"com.shop.kit\",\"version\":\"1.0.0\",\"unity\":\"2021.3\"}"), ("Runtime/Mover.cs", mover)]), ["Mover.Hidden"]);
}

#[test]
fn called_from_the_platform() {
    let all = told(&[
        ("src/commonMain/kotlin/P.kt", "package a\n\nexpect fun platform(): String\n\nfun main() {\n  println(1)\n}\n"),
        ("src/iosMain/kotlin/P.kt", "package a\n\nactual class Clock actual constructor() {\n  actual fun now(): Long {\n    return 1L\n  }\n}\n\nactual fun platform(): String {\n  return \"ios\"\n}\n\nactual val depth: Int = 3\n\nfun spare(a: Int): Int {\n  return a * 2\n}\n"),
    ]);
    assert_eq!(all, ["spare"]);
    let all = told(&[
        ("package.json", "{\"name\":\"a\",\"private\":true,\"main\":\"main.js\"}"),
        ("main.js", "const w = new Worker(new URL('./work.js', import.meta.url));\nw.postMessage(1);\n"),
        ("twice.js", "export function twice(a) {\n  return a * 2;\n}\n"),
        ("work.js", "import { twice } from './twice.js';\nself.onmessage = (e) => {\n  self.postMessage(twice(e.data));\n};\nonerror = function (e) {\n  console.log(e);\n};\nfunction onunhandledrejection(e) {\n  console.log(e);\n}\nfunction spare(e) {\n  console.log(e);\n}\n"),
    ]);
    assert_eq!(all, ["spare"]);
}

/// What a program that is not here looks for in a file that it opens.
#[test]
fn read_by_a_host() {
    let all = told(&[("LocalSettings.php", "<?php\n$wgSitename = 'a';\n$wgServer = 'b';\nconst SPARE = 3;\nfunction spare($a) {\n  return $a * 2;\n}\n")]);
    assert_eq!(all, ["SPARE", "spare"]);
    let all = told(&[
        ("package.json", "{\"name\":\"a\",\"private\":true,\"dependencies\":{\"plasmo\":\"1\"}}"),
        ("src/content.tsx", "import { shown, spare } from './lib';\nexport const getStyle = () => {\n  return shown();\n};\nexport default function A() {\n  return 1;\n}\n"),
        ("src/lib.ts", "export function shown() {\n  return 1;\n}\nexport function spare(a) {\n  return a * 2;\n}\n"),
    ]);
    assert_eq!(all, ["spare"]);
    let all = told(&[("mkdocs.yml", "hooks:\n  - hooks/docs.py\n"), ("hooks/docs.py", "def on_post_build(config):\n    print(config)\n\n\ndef spare(a):\n    return a * 2\n")]);
    assert_eq!(all, ["spare"]);
}

/// The clean facts that say that code is there for others.
#[test]
fn offered_to_others() {
    let go = "package hash\n\n// DirFiles is offered.\nfunc DirFiles(a int) int {\n\tb := a * 2\n\treturn b\n}\n\nfunc inner(a int) int {\n\tb := a * 2\n\treturn b\n}\n";
    let with = |readme: &str| told(&[("go.mod", "module github.com/a/b\n"), ("README.md", readme), ("cmd/x/main.go", "package main\n\nfunc main() {}\n"), ("hash/hash.go", go)]);
    assert_eq!(with("See https://pkg.go.dev/github.com/a/b/hash"), ["inner"]);
    assert_eq!(with("A program."), ["DirFiles", "inner"]);

    let c = [("include/lib/a.h", "int lib_put(int a);\n"), ("src/a.c", "#include \"lib/a.h\"\n\nint lib_put(int a) {\n  int b = a;\n  return b * 2;\n}\n\nstatic int spare(int a) {\n  int b = a;\n  return b * 2;\n}\n"), ("CMakeLists.txt", "add_library(${PROJECT_NAME} src/a.c)\ninstall(DIRECTORY include/ DESTINATION include)\n")];
    assert_eq!(told(&c), ["spare"]);

    let cs = "namespace System.Runtime.CompilerServices\n{\n    internal static class IsExternalInit { }\n}\n";
    let main = "public static class Program\n{\n    public static void Main() { }\n}\npublic class Lost\n{\n    public int A(int a) { return a; }\n}\n";
    assert_eq!(told(&[("App.csproj", "<Project><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>"), ("Init.cs", cs), ("P.cs", main)]), ["Lost"]);
}

/// What a first reading of new repositories showed.
#[test]
fn asked_for_out_of_sight() {
    let all = told(&[("w.py", "class Weight:\n    def __init__(self, a):\n        self.a = a\n\n    def move_to(self, device):\n        self.a = device\n        return 0\n\n\nclass Kept:\n    def spare(self, a):\n        return a * 2\n\n\ndef patch(model, rows):\n    model.add_weight_wrapper('k', Weight(1))\n    rows.append(Kept())\n\n\npatch(input(), [])\n")]);
    assert_eq!(all, ["Kept.spare"]);
    let shown = |files: &[(&str, &str)]| -> Vec<String> { run(files).short().found.into_iter().map(|f| f.name).collect() };
    assert_eq!(shown(&[("tools/run.cpp", "#include \"Filter.cpp\"\nPlugin* pluginInstance = nullptr;\nstatic int spare(int a) {\n  int b = a;\n  int c = b;\n  return c * 2;\n}\nint main() { return 0; }\n")]), ["spare"]);
    assert_eq!(shown(&[("shims/gnuradio/head.py", "import sys\n\n\ndef set_length(n):\n    a = n\n    b = a\n    return b * 2\n\n\nprint(sys.path)\n"), ("app.py", "def lost(n):\n    a = n\n    b = a\n    c = b\n    return c * 2\n\n\nprint(1)\n")]), ["lost"]);
}

/// What the readings of whole answers showed.
#[test]
fn taken_by_its_place() {
    let next = ("package.json", r#"{"name":"a","private":true,"dependencies":{"next":"1"}}"#);
    let client = "export default function Client() {\n  const a = 1;\n  const b = a;\n  return b;\n}\n\nexport function lost() {\n  const a = 1;\n  const b = a;\n  return b;\n}\n";
    assert_eq!(told(&[next, ("src/app/[locale]/feedback/page.tsx", "export { default } from \"./Client\";\n"), ("src/app/[locale]/feedback/Client.tsx", client)]), ["lost"]);
    assert_eq!(told(&[next, ("src/app/x/page.tsx", "export { Page as default } from \"./Client\";\n"), ("src/app/x/Client.tsx", &client.replace("default function Client", "function Page"))]), ["lost"]);
    let patch = "using HarmonyLib;\n[HarmonyPatch(typeof(Pawn), \"Kill\")]\npublic static class Pawn_Kill\n{\n    private static void Postfix(Pawn __instance) { __instance.Drop(); }\n    private static void Spare(Pawn p) { p.Drop(); p.Drop(); }\n}\n";
    assert_eq!(told(&[("Mod.cs", patch)]), ["Pawn_Kill.Spare"]);
    let job = "import { task } from 'runner';\nexport const sweep = task({ id: 'sweep' });\nexport function helper() {\n  return 1;\n}\n";
    let all = told(&[("package.json", "{\"private\":true}"), ("jobs/trigger.config.js", "export default { dirs: ['./src/work'] };\n"), ("jobs/src/work/sweep.ts", job), ("jobs/src/other/lost.ts", "export function lost() {\n  const a = 1;\n  const b = a;\n  return b;\n}\n")]);
    assert_eq!(all, ["lost.ts"]);
    // What falls with another goes with it, whatever a comment says.
    let beam = "// The corners are counted once (see locate).\nexport const kept = 1;\n\nfunction locate(a) {\n  const b = a;\n  return b + 1;\n}\n\nexport function beam(a) {\n  return locate(a) * 2;\n}\n";
    let found = run(&[("package.json", "{\"private\":true}"), ("beam.js", beam), ("main.js", "import { kept } from './beam.js';\nconsole.log(kept);\n"), ("card.json", "{\"description\": \"Search posts or locate an account\"}")]).found;
    let mut names: Vec<&str> = found.iter().map(|f| f.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["beam", "locate"]);
    let cards = run(&[("package.json", "{\"private\":true}"), ("cards.js", "const ALL = [];\nexport function defineCard(c) {\n  ALL.push(c);\n  return c;\n}\nexport const show = () => ALL.map(String);\n"), ("main.js", "import { defineCard, show } from './cards.js';\nexport const FirstCard = defineCard({ name: 'first' });\nconsole.log(show());\n")]).short().found;
    let cards: Vec<&str> = cards.iter().map(|f| f.name.as_str()).collect();
    assert!(cards.is_empty(), "{cards:?}");
}

/// What the second reading of new repositories showed.
#[test]
fn kept_for_data_and_for_readers() {
    let shown = |files: &[(&str, &str)]| -> Vec<String> { run(files).short().found.into_iter().map(|f| f.name).collect() };
    let panel = "export default function Panel() {\n  const a = 1;\n  const b = a;\n  return b;\n}\n";
    let private = ("package.json", "{\"private\":true}");
    assert!(shown(&[private, ("Panel.js", panel), ("main.js", "const show = () => {\n  const Panel = require('./Panel').default;\n  return Panel();\n};\nshow();\n")]).is_empty());
    assert!(shown(&[private, ("Panel.js", panel), ("main.js", "const show = async () => (await import('./Panel')).default();\nshow();\n")]).is_empty());
    let channel = "from enum import Enum\n\n\nclass Channel(str, Enum):\n    MAIL = 'mail'\n    PUSH = 'push'\n\n\nprint(Channel.MAIL)\n";
    assert_eq!(told(&[("c.py", channel)]), ["Channel.PUSH"]);
    assert!(shown(&[("c.py", channel), ("d.py", "from c import Channel\n\nprint(Channel(input()))\n")]).is_empty());
    let lone = "def issue(user):\n    a = user\n    b = a\n    c = b\n    d = c\n    return d * 2\n\n\nprint(1)\n";
    assert!(shown(&[("lesson-solution/app/s.py", lone)]).is_empty());
    assert_eq!(shown(&[("lesson/app/s.py", lone)]), ["issue"]);
    for (path, text) in [
        ("A.java", "public class A {\n  enum Kind { MAIL, PUSH }\n  public static void main(String[] a) { System.out.println(Kind.MAIL); System.out.println(Kind.valueOf(a[0])); }\n}\n"),
        ("a.php", "<?php\nenum Kind: string {\n    case Mail = 'mail';\n    case Push = 'push';\n}\necho Kind::Mail->value;\necho Kind::from($argv[1])->value;\n"),
        ("main.swift", "enum Kind: String {\n    case mail\n    case push\n}\nprint(Kind.mail)\nprint(Kind(rawValue: CommandLine.arguments[1])!)\n"),
        ("main.kt", "enum class Kind { MAIL, PUSH }\nfun main(a: Array<String>) { println(Kind.MAIL); println(Kind.valueOf(a[0])) }\n"),
        ("a.ts", "enum Kind { Mail = 'mail', Push = 'push' }\nconsole.log(Kind.Mail, process.argv[2] as Kind);\n"),
    ] {
        let all = shown(&[private, (path, text)]);
        assert!(all.is_empty(), "{path}: {all:?}");
    }
}

/// `module.exports = Cart`, and a route that names a method of it.
#[test]
fn a_module_that_is_a_class() {
    let cart = "const { note } = require('./note');\n\nclass Cart {\n  static open(req) {\n    note(req);\n    return 1;\n  }\n}\n\nmodule.exports = Cart;\n";
    let note = "function note(req) {\n  const a = req;\n  const b = a;\n  const c = b;\n  return c;\n}\n\nmodule.exports = { note };\n";
    let test = "const { note } = require('../note');\ntest('note', () => { expect(note(1)).toBe(1); });\n";
    let all = told(&[("package.json", "{\"private\":true,\"scripts\":{\"start\":\"node main.js\"}}"), ("main.js", "const cart = require('./cart');\nconst app = require('express')();\napp.get('/', cart.open);\n"), ("cart.js", cart), ("note.js", note), ("tests/note.test.js", test)]);
    assert!(all.is_empty(), "{all:?}");
}

/// What is told as code to remove, with whether it is safe.
fn marked(files: &[(&str, &str)]) -> Vec<(String, bool)> {
    let mut out: Vec<_> = run(files).found.iter().filter(|f| matches!(f.group, "unused" | "small")).map(|f| (f.name.clone(), f.safe && !f.risky)).collect();
    out.sort();
    out
}

#[test]
fn messages_of_unity() {
    let body = "\n    {\n        int a = 1;\n        int b = a + 1;\n        Debug.Log(b);\n    }\n";
    let names = ["Awake", "Start", "OnEnable", "LateUpdate", "OnGUI", "OnApplicationPause", "OnTriggerEnter2D", "Reset", "OnValidate", "OnDisable", "OnDestroy"];
    let methods: String = names.iter().map(|n| format!("    void {n}(){body}")).collect();
    let all = marked(&[
        ("ProjectSettings/ProjectVersion.txt", "m_EditorVersion: 6000.0.1f1\n"),
        ("Assets/Boot.cs", &format!("using UnityEngine;\npublic class Boot : MonoBehaviour\n{{\n    [RuntimeInitializeOnLoadMethod]\n    static void Begin(){body}{methods}    void Forgotten(){body}    void OnFire(InputValue value){body}}}\n")),
        ("Assets/Low.cs", &format!("public class Low : Boot\n{{\n    void FixedUpdate(){body}}}\n")),
        ("Assets/Editor/Import.cs", &format!("using UnityEditor;\npublic class Import : AssetPostprocessor\n{{\n    void OnPreprocessTexture(){body}    static void OnPostprocessAllAssets(string[] a){body}}}\n")),
        ("Assets/Clock.cs", &format!("public class Clock\n{{\n    void OnMouseDown(){body}}}\n")),
        ("tests/stubs/UnityEngine.cs", "namespace UnityEngine\n{\n    public class MonoBehaviour { }\n}\n"),
        ("Assets/Main.unity", "m_Component: Boot Low Clock\n"),
    ]);
    // A plain class gets no message; what is hidden under a base from outside is never sure.
    assert_eq!(all, [("Boot.Forgotten".to_owned(), false), ("Clock.OnMouseDown".to_owned(), true)]);
}

#[test]
fn hooks_that_others_call_by_name() {
    let c = "\n{\n    int a = 1;\n    int b = a;\n    a = b;\n}\n";
    let php = "\n    {\n        $a = 1;\n        $b = 2;\n        return $a + $b;\n    }\n";
    let all = marked(&[
        ("Source/Ship.h", "#include \"CoreMinimal.h\"\nUCLASS()\nclass AShip : public AActor\n{\n    GENERATED_BODY()\npublic:\n    UFUNCTION(BlueprintCallable, Category = \"Ship\")\n    void Repair(int n);\n    UFUNCTION(BlueprintNativeEvent)\n    void Fire();\n    void Lonely(int n);\n};\nclass Dock\n{\n    void Idle(int n);\n};\n"),
        ("Source/Ship.cpp", &format!("#include \"Ship.h\"\nvoid AShip::Repair(int n){c}void AShip::Fire_Implementation(){c}void AShip::Lonely(int n){c}void Dock::Idle(int n){c}")),
        ("board/board.ino", &format!("void setup(){c}void loop(){c}void serialEvent(){c}")),
        ("game/Player.cs", "using Godot;\npublic partial class Player : Node2D\n{\n    public override void _Ready()\n    {\n        GD.Print(1);\n        GD.Print(2);\n        GD.Print(3);\n    }\n    private void OnTimerTimeout()\n    {\n        GD.Print(1);\n        GD.Print(2);\n        GD.Print(3);\n    }\n}\n"),
        ("game/player.tscn", "[ext_resource path=\"res://Player.cs\"]\n[connection signal=\"timeout\" from=\"Timer\" to=\".\" method=\"OnTimerTimeout\"]\n"),
        ("dyn/main.swift", "@dynamicCallable struct D {\n    func dynamicallyCall(withArguments a: [Int]) -> Int {\n        let n = a.count\n        let m = n + 1\n        return m\n    }\n}\nprint(D()(1, 2))\n"),
        ("app/OrderObserver.php", &format!("<?php\nclass OrderObserver\n{{\n    public function created($o){php}    public function forgotten($o){php}}}\n")),
        ("app/Cart.php", &format!("<?php\nclass Cart extends Component\n{{\n    public function updatedTotal($o){php}    public function mount($o){php}    public function __invoke(){php}}}\n")),
        ("app/index.php", "<?php\nwatch(OrderObserver::class);\nwatch(Cart::class);\n"),
    ]);
    let names: Vec<&str> = all.iter().map(|a| a.0.as_str()).collect();
    // `Lonely` may stand for one of `AActor`: C++ asks for no word that says so.
    assert_eq!(names, ["Dock.Idle", "OrderObserver.forgotten"]);
}

#[test]
fn a_name_is_no_mark() {
    let body = "    a = rows\n    b = a\n    c = b\n    return c\n\n\n";
    let py = format!(
        "def drop_unused_rows(rows):\n{body}def find_deprecated(rows):\n    \"\"\"Find deprecated rows.\"\"\"\n{body}def warns(rows):\n    log('deprecated')\n{body}\
         def older(rows):\n    \"\"\"Deprecated: use newer.\"\"\"\n{body}def beside(rows):  # unused, on purpose\n{body}@deprecated\ndef marked(rows):\n{body}print(1)\n"
    );
    let c = "\n{\n    int a = 1;\n    int b = a;\n    a = b;\n}\n";
    let all = marked(&[
        ("m.py", &py),
        ("a.c", &format!("static void unused_slots(void){c}static void __attribute__((unused)) held(void){c}static UNUSED void kept(void){c}static UnusedRow *made(void){c}int main(void) {{ return 0; }}\n")),
        ("a.cs", "class Till\n{\n    [Obsolete(\"no\")] private void Old()\n    {\n        int a = 1;\n        int b = a;\n        a = b;\n    }\n    static void Main() { }\n}\n"),
    ]);
    let names: Vec<&str> = all.iter().filter(|a| a.1).map(|a| a.0.as_str()).collect();
    assert_eq!(names, ["drop_unused_rows", "find_deprecated", "made", "unused_slots", "warns"]);
}

/// Nobody writes the name of a specialised template: the template is asked for.
#[test]
fn a_specialised_template_is_not_told() {
    let c = "\n{\n    bool from_python(int b)\n    {\n        int c = b;\n        b = c;\n        return b;\n    }\n};\n";
    let all = marked(&[("a.cpp", &format!("#include <lib.h>\ntemplate <>\nstruct type_caster<Toned>{c}static int alone(int b)\n{{\n    int c = b;\n    b = c;\n    return b;\n}}\nint main() {{ return 0; }}\n"))]);
    let names: Vec<&str> = all.iter().map(|a| a.0.as_str()).collect();
    assert_eq!(names, ["alone"]);
}

/// A folder under another licence is left alone, its list of packages too.
#[test]
fn a_folder_of_others_is_not_told() {
    let py = "def alone(a):\n    b = a\n    c = b\n    return c\n\n\nprint(1)\n";
    let report = run(&[("LICENSE", "Copyright (c) 2026 Ann Lee\n"), ("mesh/LICENSE", "Copyright (c) 2015 Denis Moreau\n"), ("mesh/a.py", &py.replace("alone", "spare")), ("mesh/requirements.txt", "docutils\n"), ("app/a.py", py), ("app/b.py", "print(2)\n"), ("requirements.txt", "docutils\n")]);
    let told: Vec<&str> = report.found.iter().map(|f| f.path.as_str()).collect();
    assert_eq!((told, report.theirs), (vec!["app/a.py", "requirements.txt"], vec!["mesh/a.py".to_owned()]));
}

/// What the plain list says is safe is what `--apply` takes, no more and no less.
#[test]
fn safe_is_what_goes() {
    let dir = tempfile::tempdir().unwrap();
    let body = "\n{\n    int a = 1;\n    int b = a;\n    a = b;\n}\n";
    let library = format!("// Copyright (c) 2015 Denis Moreau\n// MIT License\nstatic void theirs(void){body}");
    for (path, text) in [
        ("LICENSE", "Copyright (c) 2026 Ann Lee\n".to_owned()),
        ("a.c", format!("int main(void) {{ return 0; }}\nstatic void goes(void){body}")),
        ("b.c", format!("static void stays(void){} int shared = 1;\n", body.trim_end())),
        ("m.py", "\u{feff}def dead_one():\n    a = 1\n    b = a\n    c = b\n    return c\n\n\nLIMIT = 5\nprint(1)\n".to_owned()),
        ("single.c", library.clone()),
        ("d.c", "int d;\n".to_owned()), ("e.c", "int e;\n".to_owned()), ("f.c", "int f;\n".to_owned()), ("g.c", "int g;\n".to_owned()),
        ("mesh/LICENSE.md", "Copyright (c) 2012-2022 Denis Moreau\n".to_owned()),
        ("mesh/CMakeLists.txt", String::new()),
        ("mesh/a.c", format!("static void deep(void){body}")),
    ] {
        std::fs::create_dir_all(dir.path().join(path).parent().unwrap()).unwrap();
        std::fs::write(dir.path().join(path), text).unwrap();
    }
    let report = crate::analyze(dir.path(), "").unwrap();
    assert_eq!(report.theirs, ["mesh/a.c", "single.c"]);
    let mut safe: Vec<&str> = report.found.iter().filter(|f| f.safe).map(|f| f.name.as_str()).collect();
    safe.sort_unstable();
    let out = crate::trim(dir.path(), crate::Asked::default()).unwrap();
    let mut gone: Vec<&str> = out.gone.iter().map(|g| g.name.as_str()).collect();
    gone.sort_unstable();
    assert_eq!(safe, gone);
    assert_eq!(gone, ["dead_one", "goes"]);
    let stays = report.found.iter().find(|f| f.name == "stays").unwrap();
    assert!(stays.check.iter().any(|c| c.starts_with("to remove by hand: ")), "{:?}", stays.check);
    assert!(out.files["m.py"].1.as_deref().unwrap().starts_with("\u{feff}LIMIT"));
}

fn listed(files: &[(&str, &str)]) -> Vec<String> {
    let mut out: Vec<String> = run(files).found.iter().filter(|f| matches!(f.group, "unused" | "small" | "local_export")).map(|f| f.name.clone()).collect();
    out.sort();
    out
}

const LINES: &str = " {\n  let a = b;\n  b = a;\n  a = b;\n  return a;\n}\n";

/// Storybook reads every export, whatever its letters.
#[test]
fn stories_are_read_whole() {
    let story = "import { Button } from './button';\nexport default { component: Button };\nexport const 主_hover = { args: { variant: 'primary' }, play: hovered };\nexport const 普通 = {\n  args: {\n    a: 1,\n    b: 2,\n  },\n};\n";
    assert!(listed(&[("src/button.story.tsx", story), ("src/button.tsx", "export const Button = () => null;\n"), ("src/main.ts", "import { Button } from './button';\nshow(Button);\n")]).is_empty());
}

/// A test that goes through all that a module offers names each of its tables; one that only borrows the module does not.
#[test]
fn a_test_that_goes_through_a_module() {
    let schema = format!("export function cart(b){LINES}export function total(b){LINES}");
    let with = |test: &str| listed(&[("src/schema/rows.ts", &schema), ("src/schema/index.ts", "export * from './rows';\n"), ("src/main.ts", "import { total } from './schema';\nshow(total);\n"), ("src/shape.test.ts", test)]);
    assert!(with("import * as schema from './schema';\nit('has keys', () => { for (const t of Object.values(schema)) expect(t).toBeTruthy(); });\n").is_empty());
    assert_eq!(with("import * as schema from './schema';\nit('spies', () => { vi.spyOn(schema, 'total'); });\n"), ["cart"]);
}

/// Drizzle and SQLAlchemy make the migrations from what is declared.
#[test]
fn a_table_of_the_database_is_not_listed() {
    let ts = "import { pgTable, uuid, text, pgEnum } from 'drizzle-orm/pg-core';\nexport const kind = pgEnum('kind', ['a']);\nexport const auditLog = pgTable('audit_log', {\n  id: uuid('id'),\n  at: text('at'),\n  by: text('by'),\n});\nexport const LIMITS = {\n  a: 1,\n  b: 2,\n  c: 3,\n  d: 4,\n};\n";
    assert_eq!(listed(&[("src/schema.ts", ts), ("src/main.ts", "import './schema';\nshow(1);\n")]), ["LIMITS"]);
    let py = "from sqlalchemy import Table, Column\n\nrows = Table(\n    'rows',\n    metadata,\n    Column('id'),\n    Column('at'),\n)\n\n\nclass Audit(Base):\n    __tablename__ = 'audit'\n    id = Column()\n    at = Column()\n\n\nclass Base:\n    a = 1\n";
    assert!(listed(&[("shop/models.py", py), ("shop/main.py", "import models\nprint(models)\n")]).is_empty());
}

/// The name may be of no use: the call is the program.
#[test]
fn a_value_made_for_what_it_starts() {
    let js = format!("import Phaser from 'phaser';\nimport {{ app, shape }} from './app';\nconst _game = new Phaser.Game({{\n  a: 1,\n  b: 2,\n  c: 3,\n}});\nconst server = app.listen(80, () => {{\n  a(1);\n  b(2);\n  c(3);\n}});\nconst figure = shape({{\n  a: 1,\n  b: 2,\n  c: 3,\n}});\nconst seen = new Set([\n  1,\n  2,\n  3,\n  4,\n]);\n");
    assert_eq!(listed(&[("src/main.ts", &js), ("src/app.ts", "export const app = 1;\nexport const shape = 2;\n")]), ["figure", "seen"]);
}

/// `x-data="dashboard()"`, in any page; the script has a method whose name begins with `export`.
#[test]
fn a_function_that_a_page_calls() {
    let js = format!("function dashboard(b) {{\n  return {{\n    rows: [],\n    exportRows(id) {{\n      return id;\n    }},\n  }};\n}}\nfunction lost(b){LINES}");
    for page in ["templates/index.html", "resources/views/shop.blade.php", "views/shop.twig", "views/shop.erb", "views/shop.j2", "views/shop.jinja", "views/Shop.cshtml", "views/shop.jsp", "views/shop.ejs", "views/shop.hbs", "views/shop.liquid", "views/shop.njk", "views/shop.html.heex", "views/shop.templ", "src/Shop.vue", "src/shop.astro", "src/shop.svelte", "src/shop.php"] {
        let text = "<div x-data=\"dashboard()\" x-init=\"init()\">\n  <p>Rows</p>\n</div>\n";
        let text = if page.ends_with(".vue") { format!("<template>\n{text}</template>\n") } else { text.to_owned() };
        let all = listed(&[("static/js/app.js", &js), (page, &text)]);
        assert!(!all.contains(&"dashboard".to_owned()) && (page.ends_with(".php") || all == ["lost"]), "{page}: {all:?}");
    }
}

/// What a host asks for by its name.
#[test]
fn a_host_calls_these() {
    let js = format!("import cf from 'cloudfront';\ncf.kvs();\nasync function handler(b){LINES}function lost(b){LINES}");
    assert_eq!(listed(&[("infra/route.js", &js)]), ["lost"]);
    let body = "\n    {\n        int a = 1;\n        int b = a;\n        a = b;\n    }\n";
    let cs = format!("using Mono.Cecil;\npublic class Preloader\n{{\n    public static IEnumerable<string> TargetDLLs {{ get; }} = new[] {{ \"Game.dll\" }};\n    public static void Initialize(){body}    public static void Patch(AssemblyDefinition assembly){body}    public static void Lost(){body}}}\n");
    assert_eq!(listed(&[("Preloader.cs", &cs), ("Main.cs", "class Till\n{\n    static void Main() { }\n}\n")]), ["Preloader.Lost"]);
}

/// The project makes a mark for others to look for: they call what is under it.
#[test]
fn a_class_under_a_mark_of_the_project() {
    let body = "\n    {\n        int a = 1;\n        int b = a;\n        a = b;\n    }\n";
    let cs = |mark: &str| format!("using System;\npublic class PlacerAttribute : Attribute\n{{\n}}\n{mark}\npublic static class Rows\n{{\n    public static void Attach(){body}    private static void Lost(){body}    public static void Main() {{ }}\n}}\n");
    assert_eq!(listed(&[("Rows.cs", &cs("[Placer]"))]), ["Rows.Lost"]);
    assert!(listed(&[("Rows.cs", &cs("[Obsolete]"))]).contains(&"Rows.Attach".to_owned()));
}

/// A file too large to be read still uses what it names.
#[test]
fn a_file_too_large_uses_what_it_names() {
    let mut large = String::from("import { inLanguage } from './zone-context';\nexport function run() { return inLanguage(1); }\n");
    while large.len() < 1_600_000 {
        large.push_str("// what this service does, said at length\n");
    }
    let small = format!("export function inLanguage(b){LINES}");
    let files = [("src/service.ts", large.as_str()), ("src/zone-context.ts", &small), ("src/other-zone.ts", &small.replace("inLanguage", "outLanguage")), ("src/a.ts", "import './b';\n"), ("src/b.ts", "show(1);\n")];
    let report = run(&files);
    assert_eq!(report.not_read.as_deref(), Some("too large: src/service.ts"));
    assert_eq!(listed(&files), ["other-zone.ts"]);
}

/// Two scripts that a tool writes one after the other: the second calls what the first declares.
#[test]
fn a_script_that_calls_what_another_holds() {
    let first = format!("function callp(b){LINES}function lost(b){LINES}function read() {{ var fs = require('fs'); return fs; }}\nread();\n");
    assert_eq!(listed(&[("rt/first.js", &first), ("rt/window.js", "function send(m) {\n  callp(m);\n}\nsend(1);\n")]), ["lost"]);
}

/// `static Up_f = class UpCommand {}`: people name the field, and a class handed over is named by nobody.
#[test]
fn the_name_of_a_class_written_as_a_value() {
    let run_ = "{\n    run(b) {\n      let a = b;\n      b = a;\n      a = b;\n      return a;\n    }\n  }";
    for path in ["src/input.ts", "src/input.js"] {
        let input = format!("import {{ Command, add }} from 'console';\nexport class Input {{\n  static Up_f = class UpCommand extends Command {run_};\n  static start() {{ add('up', Input.Up_f); }}\n}}\nexport const Down = class DownCommand extends Command {run_};\nadd('left', class LeftCommand extends Command {run_});\nadd('right', function rightCommand(b){LINES});\nexport const all = {{ near: class NearCommand extends Command {run_} }};\nclass Lost {run_}\n");
        let main = ("src/main.ts", "import { Input, Down, all } from './input';\nInput.start();\nshow(Down, all);\n");
        assert_eq!(listed(&[(path, &input), main]), ["Lost"], "{path}");
    }
    // The field that nobody names is still told under the name that people would write.
    let alone = format!("const Down = class DownCommand {run_};\nimport {{ add }} from 'console';\nadd(1);\n");
    assert_eq!(listed(&[("src/a.ts", &alone)]), ["Down"]);
    // `module.exports = class Cart`: another file requires it, and its methods are read as before.
    for cart in [format!("module.exports = class Cart {run_};\n"), format!("class Cart {run_}\nmodule.exports = Cart;\n")] {
        for name in ["Cart", "Basket"] {
            let main = format!("const {name} = require('./cart');\nshow(new {name}());\n");
            assert_eq!(listed(&[("src/cart.js", &cart), ("src/main.js", &main)]), ["Cart.run"], "{cart}{main}");
        }
    }
}

/// What SwiftUI, UIKit, AppKit and Combine call when a type has it.
#[test]
fn what_a_protocol_of_apple_may_call() {
    let body = "{\n        var a = 1\n        let b = a\n        a = b\n        return a\n    }\n";
    let with = |base: &str, name: &str| {
        let one = format!("import SwiftUI\n\nstruct Rows: {base} {{\n    func {name}(of g: Int) -> Int {body}    func lost(of g: Int) -> Int {body}}}\n");
        listed(&[("Rows.swift", &one), ("main.swift", "print(Rows())\n")])
    };
    for (base, name) in [("Layout", "explicitAlignment"), ("SwiftUI.Layout", "spacing"), ("InsettableShape", "inset"), ("DynamicProperty", "update"), ("FormatStyle", "format"), ("OptionSet", "union")] {
        assert_eq!(with(base, name), ["Rows.lost"], "{base}");
    }
    // The name means nothing without its protocol.
    assert_eq!(with("View", "explicitAlignment"), ["Rows.explicitAlignment", "Rows.lost"]);
    // Those whose methods we do not list may call any of them.
    for base in ["UITableViewDelegate", "NSWindowDelegate", "Publisher", "Subscriber", "Widget"] {
        assert!(with(base, "anything").is_empty(), "{base}");
    }
}

/// `#[macro_export]` gives a macro to the users of a crate, and `pub use platform::*` what its modules hold.
#[test]
fn what_a_crate_gives_to_others() {
    let mac = "macro_rules! tally {\n    ($a:expr) => {{\n        let b = $a;\n        let c = b;\n        c\n    }};\n}\n";
    let body = "{\n    let a = 1;\n    let b = a;\n    let c = b;\n    c\n}\n";
    let kit = format!("#[macro_export]\n{mac}\n{}", mac.replace("tally", "lost"));
    let platform = format!("#[cfg(unix)]\npub fn data_dir() -> u32 {body}\n#[cfg(windows)]\npub fn data_dir() -> u32 {body}\nfn gone() -> u32 {body}");
    let root = "mod kit;\nmod platform;\npub use platform::*;\n";
    let files = [("Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\n"), ("src/lib.rs", root), ("src/kit.rs", &kit), ("src/platform.rs", &platform)];
    assert_eq!(listed(&files), ["gone", "lost"]);
    // A program has no users of its names.
    let mut program = files.to_vec();
    program[1] = ("src/main.rs", "mod kit;\nmod platform;\nfn main() {}\n");
    assert!(listed(&program).contains(&"tally".to_owned()) && listed(&program).contains(&"data_dir".to_owned()));
}

/// An application of Electron: nobody imports its public names.
#[test]
fn an_application_of_electron_keeps_no_name_for_others() {
    let util = format!("export function neverCalled(b){LINES}");
    let with = |more: &str| listed(&[("package.json", &format!("{{\"name\":\"desk\",\"version\":\"1.0.0\",\"repository\":\"x/y\",\"main\":\"./out/main.js\"{more}}}")), ("src/util.ts", &util), ("src/main.ts", "import './util';\nshow(1);\n")]);
    assert_eq!(with(",\"devDependencies\":{\"electron\":\"^30\"}"), ["neverCalled"]);
    assert!(with("").is_empty());
}

/// Who installs a package without `exports` opens every file that it ships: `require('cart/lib/total')`.
#[test]
fn what_a_published_package_ships_may_be_used_outside() {
    let total = format!("function sumUp(b){LINES}function lost(b){LINES}class Cart {{\n  empty(b){LINES}}}\nmodule.exports = {{ sumUp, Cart }};\n");
    let typed = format!("export function closeBy(b){LINES}export type Row = {{ a: number }};\nexport function byItself(b){LINES}byItself(1);\nfunction inner(b){LINES}");
    let alone = format!("export function alone(b){LINES}");
    let with = |more: &str| {
        let main = "const { Cart } = require('./lib/total');\nrequire('./src/near');\nconsole.log(new Cart());\n";
        let all = run(&[("package.json", &format!("{{\"name\":\"cart\",\"version\":\"1.0.0\"{more}}}")), ("cli.js", main), ("lib/total.js", &total), ("src/near.ts", &typed), ("src/alone.ts", &alone)]).found;
        let of = |sure: bool| { let mut out: Vec<String> = all.iter().filter(|f| matches!(f.group, "unused" | "small" | "local_export") == sure).map(|f| f.name.clone()).collect(); out.sort(); out };
        (of(true), of(false))
    };
    let (sure, doubted) = with(",\"files\":[\"cli.js\",\"lib\",\"src\"]");
    assert_eq!(sure, ["inner", "lost"]);
    assert!(["Cart.empty", "Row", "alone.ts", "byItself", "closeBy", "sumUp"].iter().all(|n| doubted.contains(&(*n).to_owned())), "{doubted:?}");
    // `src` stays at home; an application gives nothing.
    assert_eq!(with(",\"files\":[\"cli.js\",\"lib\"]").0, ["Row", "alone.ts", "byItself", "closeBy", "inner", "lost"]);
    let every = ["Cart.empty", "Row", "alone.ts", "byItself", "closeBy", "inner", "lost", "sumUp"];
    let every = every.map(str::to_owned).to_vec();
    assert_eq!((with("").0, with(",\"files\":[\"lib\",\"src\"],\"private\":true").0), (every.clone(), every.clone()));
    // With a `bin` and no entry, it is a command: nobody imports it. With an entry, it is a library too.
    let command = ",\"bin\":\"cli.js\",\"files\":[\"cli.js\",\"lib\",\"src\"]";
    assert_eq!((with(command).0, with(&format!("{command},\"main\":\"cli.js\"")).0), (every, vec!["inner".to_owned(), "lost".to_owned()]));
}

/// The same words on the line of a file that a published package gives, whatever else speaks for it.
#[test]
fn a_file_of_a_published_package_says_who_could_ask_for_it() {
    let alone = format!("export function alone(b){LINES}");
    let first = "import './below.js';\n".to_owned() + &alone.replace("alone", "firstOne");
    let found = run(&[("package.json", "{\"name\":\"shop\",\"version\":\"1.0.0\",\"main\":\"index.js\"}"), ("README.md", "```sh\nnpm install shop\n```\n"), ("index.js", "console.log(1);\n"), ("lib/first.js", &first), ("lib/below.js", &alone)]).found;
    let said: Vec<_> = found.iter().filter(|f| f.kind == "file").map(|f| (f.name.as_str(), f.safe, f.check.iter().filter(|c| c.starts_with("only code outside could ask for it")).count())).collect();
    assert_eq!(said, [("below.js", false, 1), ("first.js", false, 1)]);
}

/// The folders that a package keeps for itself are those at its top: `tools/dap` is a crate, and `src/tools` a module of one.
#[test]
fn a_crate_that_stands_in_a_folder_of_tools() {
    let cargo = "[package]\nname = \"dap\"\nversion = \"0.1.0\"\n";
    let body = "{\n    let a = 1;\n    let b = a;\n    let c = b;\n    c\n}\n";
    let (root, kit) = (format!("pub mod tools;\npub fn asked() -> u32 {body}"), format!("pub fn given() -> u32 {body}fn lost() -> u32 {body}"));
    assert_eq!(listed(&[("tools/dap/Cargo.toml", cargo), ("tools/dap/src/lib.rs", &root), ("tools/dap/src/tools.rs", &kit)]), ["lost"]);
}
