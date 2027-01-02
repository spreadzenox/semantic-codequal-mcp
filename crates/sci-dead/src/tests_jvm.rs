//! Java and Kotlin: who calls without naming, and what nobody calls.
use crate::tests::{names, run};
use crate::Report;

/// The group of each answer, by its name.
fn group<'r>(report: &'r Report, name: &str) -> &'r str {
    report.found.iter().find(|f| f.name == name).map_or("-", |f| f.group)
}

#[test]
fn java_is_called_by_its_frameworks() {
    let report = run(&[
        ("src/main/java/shop/Cart.java", "package shop;\nimport org.springframework.stereotype.Service;\n@Service\npublic class Cart extends Base implements Runnable {\n    @Override\n    public void run() {\n        int size = size();\n        helper(size);\n    }\n    private int helper(int a) {\n        return a;\n    }\n    int size() {\n        return 1;\n    }\n    public int getTotal() {\n        return 2;\n    }\n    @Bean\n    public Store store() {\n        return new Store();\n    }\n    public int abandoned(int a) {\n        int b = a + 1;\n        int c = b * 2;\n        return c;\n    }\n    private static final int LIMIT = 3;\n}\n"),
        ("src/main/java/shop/Base.java", "package shop;\npublic abstract class Base {\n    public void shared() {}\n}\n"),
        ("src/main/java/shop/target/Store.java", "package shop.target;\npublic class Store {\n    public Store() {}\n    public void page() {}\n}\n"),
        ("src/main/java/shop/Old.java", "package shop;\nclass Old {\n    Old() {}\n    void go() {\n        System.out.println(\"\"\"\n            it's // here\n            \"\"\");\n    }\n}\n"),
        ("src/main/resources/templates/cart.html", "<p th:text=\"${store.page()}\"></p>\n"),
        ("src/test/java/shop/CartTest.java", "package shop;\nclass CartTest {\n    @Test void adds() { new Cart().shared(); }\n}\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["Cart.LIMIT", "Cart.abandoned", "Old"]);
    assert_eq!(names(&report, "test_only"), ["Base.shared"]);
}

#[test]
fn kotlin_says_what_it_replaces() {
    let report = run(&[
        ("app/build.gradle.kts", "plugins { id(\"com.android.application\") }\nfun signing() = 1\n"),
        ("app/src/main/AndroidManifest.xml", "<activity android:name=\".MainActivity\"/>\n"),
        ("app/src/main/java/shop/MainActivity.kt", "package shop\n\nclass MainActivity : ComponentActivity() {\n    override fun onCreate(state: Bundle?) {\n        setContent { Screen(Model.make().total) }\n    }\n\n    fun forgotten(a: Int): Int {\n        val b = a + 1\n        val c = b * 2\n        return c\n    }\n}\n"),
        ("app/src/main/java/shop/Model.kt", "package shop\n\nclass Model {\n    companion object {\n        const val KEY = \"k\"\n        fun make() = Money()\n        fun unmade() = Model()\n    }\n}\n\nprivate val lost = 1\n\n@Serializable\nclass Sent : Event()\n\nabstract class Event\n"),
        ("app/src/main/java/shop/Money.java", "package shop;\nclass Money {\n    int getTotal() {\n        int a = 1;\n        return a;\n    }\n}\n"),
        ("app/src/main/java/shop/Screen.kt", "package shop\n\n@Composable\nfun Screen(total: Int) {\n    Text(\"$total\")\n}\n\n@Composable\nfun OldScreen(total: Int) {\n    Text(\"$total\")\n    Text(\"$total\")\n    Text(\"$total\")\n}\n\n@Preview(showBackground = true)\n@Composable\nprivate fun OldScreenPreview() {\n    OldScreen(1)\n}\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["MainActivity.forgotten", "Model.KEY", "Model.unmade", "OldScreen", "lost"]);
    assert_eq!(names(&report, "doubtful"), ["OldScreen"]);
    let old = report.found.iter().find(|f| f.name == "OldScreen").unwrap();
    assert!(old.why.starts_with("only a preview reaches it"), "{old:?}");
    assert!(!old.safe);
}

#[test]
fn functions_inside_functions() {
    let report = run(&[(
        "app/src/main/java/shop/Send.kt",
        "package shop\n\ninternal suspend fun execute(all: List<Int>): List<Int> = coroutineScope {\n    suspend fun runOne(a: Int): Int {\n        val b = a + 1\n        return b\n    }\n    fun List<Int>.last2(): Int? = this.last()\n    fun speed() = 1\n    fun lost() {\n        val a = 1\n        val b = 2\n        print(a + b)\n    }\n    Card(onClick = ::speed)\n    if (all.isEmpty()) {\n        all.map { p -> async { runOne(p) } }\n    } else {\n        listOf(runOne(1), all.last2())\n    }\n}\n\nfun main() {\n    execute(listOf(1))\n}\n",
    )]);
    assert_eq!(names(&report, "unused"), ["execute.lost"]);
}

#[test]
fn properties_with_a_getter() {
    let report = run(&[(
        "app/src/main/java/shop/View.kt",
        "package shop\n\ndata class View(val w: Int) : Clipped {\n    /** Never read. */\n    val isTablet: Boolean\n        get() {\n            val a = w\n            val b = 8\n            return a > b\n        }\n    override val clip get() = w\n    val key: String get() = \"a\"\n    private val twice get() = w * 2\n}\n\nprivate fun stored(p: Prefs, item: View) = from(p[key(item.key)])\n\nfun main() {\n    stored(Prefs(), View(1))\n}\n",
    )]);
    assert_eq!(names(&report, "unused"), ["View.isTablet", "View.twice"]);
    assert_eq!((group(&report, "View.isTablet"), group(&report, "View.twice")), ("unused", "small"));
}

#[test]
fn types_and_members_that_only_an_import_or_a_field_names() {
    let report = run(&[
        ("src/main/java/shop/Rates.java", "package shop;\nfinal class Rates {\n    static int vat(int a) {\n        return a;\n    }\n    static final class Line {\n        int a;\n    }\n}\n"),
        ("src/main/java/shop/Args.java", "package shop;\nfinal class Args {\n    static int parse(int a) {\n        return a;\n    }\n}\n"),
        ("src/main/java/shop/Main.java", "package shop;\nimport static shop.Rates.vat;\nimport static shop.Args.*;\nimport shop.Rates.Line;\nclass Main {\n    public static void main(String[] a) {\n        vat(parse(new Line().a));\n    }\n}\n"),
        ("app/src/main/java/shop/Rule.kt", "package shop\n\n@Serializable\ndata class Rule(\n    @SerialName(\"Image\") val image: RuleImage? = null,\n    private val render: Edited? = null,\n)\n\n@Serializable\ndata class RuleImage(val id: String)\n\ntypealias Edited = suspend (Int) -> String\n\nfun open(text: String) = Json.decodeFromString<Rule>(text)\n\nfun main() { open(\"\") }\n"),
    ]);
    assert!(names(&report, "unused").is_empty(), "{:?}", names(&report, "unused"));
}

#[test]
fn getters_that_a_serializer_reads() {
    let bean = "package shop;\npublic class Order {\n    public String getLabel() {\n        String a = \"a\";\n        String b = a + 1;\n        return b;\n    }\n    public String label(int a) {\n        String b = \"a\" + a;\n        String c = b + 1;\n        return c;\n    }\n}\n";
    let page = |with: &str| format!("package shop;\n{with}\nclass Page {{\n    public static void main(String[] a) {{\n        new Order();\n    }}\n}}\n");
    let spring = run(&[("src/main/java/shop/Order.java", bean), ("src/main/java/shop/Page.java", &page("import com.fasterxml.jackson.databind.ObjectMapper;"))]);
    assert_eq!(names(&spring, "unused"), ["Order.label"]);
    let plain = run(&[("src/main/java/shop/Order.java", bean), ("src/main/java/shop/Page.java", &page(""))]);
    assert_eq!(names(&plain, "unused"), ["Order.getLabel", "Order.label"]);
}

#[test]
fn what_the_phone_or_reflection_remembers() {
    let report = run(&[
        ("app/src/main/java/shop/Old.kt", "package shop\n\nclass OldWork(c: Context) : CoroutineWorker(c) {\n    override suspend fun doWork() = Result.success()\n}\n\nclass Listed {\n    fun one(a: Int): Int {\n        val b = a\n        return b\n    }\n}\n\nfun main() { print(Listed::class.memberFunctions) }\n"),
        ("app/src/main/java/shop/compat/Kept.kt", "package shop.compat\n\nfun lostHere(a: Int): Int {\n    val b = a\n    val c = b\n    return c\n}\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["lostHere"]);
}

#[test]
fn functions_given_by_their_name_and_imports_that_nothing_uses() {
    let report = run(&[
        (
            "app/src/main/java/shop/Player.kt",
            "package shop\n\nclass Player(private val focus: Focus) {\n    internal var size: () -> Int = ::screen\n\n    init {\n        focus.onChange = ::changed\n    }\n\n    private fun changed(a: Int) {\n        val b = a\n        val c = b\n        println(c)\n    }\n\n    private fun screen(): Int {\n        val b = 1\n        val c = b\n        return c\n    }\n}\n\nfun main() { Player(Focus()).size() }\n",
        ),
        ("app/src/main/java/shop/ui/Label.kt", "package shop.ui\n\nfun SectionLabel(a: Int): Int {\n    val b = a\n    val c = b\n    return c\n}\n"),
        ("app/src/main/java/shop/Page.kt", "package shop\n\nimport shop.ui.SectionLabel\n\nfun main() { println(1) }\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["SectionLabel"]);
    assert!(names(&report, "doubtful").is_empty() && names(&report, "small").is_empty());
    let label = report.found.iter().find(|f| f.name == "SectionLabel").unwrap();
    assert!(label.check.iter().any(|c| c.starts_with("imported without use by")), "{:?}", label.check);
}

#[test]
fn what_hands_a_function_over_without_naming_it() {
    let body = "        int a = 1;\n        int b = a;\n        System.out.println(b);\n    }\n";
    let report = run(&[
        ("src/main/java/shop/Warm.java", &format!("package shop;\n@ApplicationScoped\nclass Warm {{\n    void onStart(@Observes StartupEvent e) {{\n{body}    void cold(@Nullable Object e) {{\n{body}    /** Test hook: warms by hand. */\n    void byHand() {{\n{body}}}\n")),
        ("src/main/java/shop/Hooks.java", &format!("package shop;\nclass Hooks {{\n    static void onUse() {{\n{body}    static void onDrop() {{\n{body}}}\n")),
        ("src/main/java/shop/ChangesLast.java", "package shop;\nclass ChangesLast {\n    public static void main(String[] a) {\n        Hooks.onDrop();\n    }\n}\n"),
        ("patches/Item.java.patch", "+        shop.Hooks.onUse();\n"),
        ("upstream/lib/src/main/java/lib/Rates.java", &format!("package lib;\npublic class Rates {{\n    public static void limit() {{\n{body}}}\n")),
    ]);
    let shown: Vec<_> = report.found.iter().filter(|f| f.group == "unused").map(|f| f.name.as_str()).collect();
    assert_eq!(shown, ["Warm.cold"]);
}

#[test]
fn code_of_another_version_waits_in_comments() {
    let body = "        int a = 1;\n        int b = a;\n        System.out.println(b);\n    }\n";
    let game = |mark: &str| {
        let report = run(&[
            ("src/main/java/shop/Old.java", &format!("package shop;\nclass Old {{\n    static void line() {{\n{body}}}\n")),
            ("src/main/java/shop/Main.java", &format!("package shop;\nclass Main {{\n    public static void main(String[] a) {{\n        {mark}\n        /*Old.line();*/\n    }}\n}}\n")),
        ]);
        report.found.iter().any(|f| f.group == "unused")
    };
    assert!(game("// before") && !game("//? if <1.20 {"));
}

#[test]
fn what_others_come_for() {
    let body = "        int a = 1;\n        int b = a;\n        return b;\n    }\n";
    let shown = |files: &[(&str, &str)]| run(files).found.iter().filter(|f| f.group == "unused").map(|f| f.name.clone()).collect::<Vec<_>>();
    let rates = format!("package shop;\npublic class Rates {{\n    public static int vat() {{\n{body}    private static int old() {{\n{body}}}\n");
    let main = "package shop;\nclass Main {\n    public static void main(String[] a) {\n        new Rates();\n    }\n}\n";
    assert!(shown(&[("src/main/java/shop/Rates.java", &rates)]).is_empty());
    assert_eq!(shown(&[("src/main/java/shop/Rates.java", &rates), ("src/main/java/shop/Main.java", main)]), ["Rates.vat", "Rates.old"]);
    let items = "package shop;\nclass Main {\n    static final Item TEA = Items.register(\n        \"tea\",\n        1,\n        2,\n        3);\n    public static void main(String[] a) {}\n}\n";
    assert!(shown(&[("src/main/java/shop/Main.java", items)]).is_empty());
    let game = main.replace("class Main", "import net.minecraft.client.Minecraft;\nclass Main");
    assert_eq!(shown(&[("src/main/java/shop/Rates.java", &rates), ("src/main/java/shop/Main.java", &game)]), ["Rates.old"]);
    let mapper = format!("package shop;\nimport org.mapstruct.Mapper;\n@Mapper\ninterface Cards {{\n    default int cents() {{\n{body}}}\n");
    assert!(shown(&[("src/main/java/shop/Cards.java", &mapper), ("src/main/java/shop/Main.java", &main.replace("new Rates()", "Cards.class.getName()"))]).is_empty());
}

#[test]
fn what_stands_in_for_a_library_or_is_read_by_a_script() {
    let body = "        int a = 1;\n        int b = a;\n        return b;\n    }\n";
    let shown = |files: &[(&str, &str)]| run(files).found.iter().filter(|f| f.group == "unused").map(|f| f.name.clone()).collect::<Vec<_>>();
    let main = "package shop;\nclass Main {\n    public static void main(String[] a) {}\n}\n";
    let class = |package: &str| format!("package {package};\npublic class Gl {{\n    public static int clear() {{\n{body}}}\n");
    let (ours, lib) = (class("shop.gl"), class("org.lwjgl.gl"));
    let build = ("build.gradle", "dependencies {\n    implementation 'org.lwjgl:lwjgl:3.3'\n}\n");
    let start = ("src/main/java/shop/till/Main.java", main);
    let at = |path: &str, text: &str| shown(&[(path, text), start, ("src/main/java/shop/till/Other.java", "package shop.till;\nclass Other {}\n"), build]).iter().any(|n| n.starts_with("Gl"));
    assert!(at("src/main/java/shop/gl/Gl.java", &ours) && !at("src/main/java/org/lwjgl/gl/Gl.java", &lib) && !at("src/main/java/shop/shim/Gl.java", &ours));

    let table = "package shop;\nclass Table {\n    private static final Set<String> HANDLES = Set.of(\n        \"a\",\n        \"b\",\n        \"c\",\n        \"d\");\n}\n";
    let used = main.replace("{}", "{ new Table(); }");
    let with = |script: &str| shown(&[("src/main/java/shop/Table.java", table), ("src/main/java/shop/Main.java", &used), ("tools/census.py", script)]);
    assert_eq!(with("print(1)\n"), ["Table.HANDLES"]);
    assert!(with("read(\"Table.java\", \"HANDLES = Set.of\")\n").is_empty());
    let lines = |path: &str, text: &str| shown(&[("src/main/java/shop/Table.java", &table.replace("HANDLES", "OLD_ONES")), ("src/main/java/shop/Main.java", &used), (path, text)]).len();
    assert_eq!((lines("tools/a.py", "read(TABLE, \"OLD_ONES =\")\n"), lines("tools/a.py", "read(OLD_ONES)\n")), (0, 1));
    assert!(shown(&[("src/main/java/shop/Table.java", &table.replace("Set.of(", "Set.of( // reserved")), ("src/main/java/shop/Main.java", &used)]).is_empty());
}
