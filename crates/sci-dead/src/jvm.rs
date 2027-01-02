//! What calls code of Java and Kotlin without naming it, and what others may.
use crate::text;
use sci_uast::Lang;
use std::collections::{HashMap, HashSet};

/// Goes through the classes that exist to find those of a kind.
pub const SCANS: [&str; 8] =
    ["getSubTypesOf(", "getTypesAnnotatedWith(", "ClassGraph(", "ClassPathScanningCandidateComponentProvider", "sealedSubclasses", "permittedSubclasses", "FastClasspathScanner", "ClassPath.from("];

/// Asks a class for all that it holds.
const LISTS: [&str; 14] = [
    "getMethods", "getDeclaredMethods", "getFields", "getDeclaredFields", "declaredMethods", "declaredFields", "methods", "fields", "memberFunctions", "declaredFunctions", "declaredMemberFunctions", "memberProperties", "declaredMemberProperties",
    "members",
];

/// `@Preview`: a preview, which shows a part of a page to who writes it.
pub fn preview(mark: &str) -> bool {
    let last = mark.rsplit(['.', ':']).next().unwrap_or(mark);
    last.starts_with("Preview") || last.ends_with("Preview") || last.ends_with("Previews")
}

/// Marks a test, or a preview, which shows a part of a page to who writes it.
pub fn tests(mark: &str) -> bool {
    mark.starts_with("Preview") || mark.ends_with("Preview") || mark.ends_with("Previews")
        || matches!(
            mark,
            "ParameterizedTest" | "RepeatedTest" | "TestFactory" | "TestTemplate" | "BeforeEach" | "AfterEach" | "BeforeAll" | "AfterAll" | "BeforeClass" | "AfterClass" | "Before" | "After" | "Suite" | "BeforeMethod" | "AfterMethod" | "DataProvider"
                | "BeforeTest" | "AfterTest" | "BeforeSuite" | "AfterSuite" | "QuarkusTest" | "SpringBootTest"
        )
}

/// Changes how a declaration behaves, without handing it to anybody.
pub fn passive(mark: &str) -> bool {
    matches!(
        mark,
        "Nullable" | "NonNull" | "NotNull" | "Nonnull" | "CheckForNull" | "Deprecated" | "SuppressWarnings" | "Suppress" | "SuppressLint" | "SuppressFBWarnings" | "SafeVarargs" | "FunctionalInterface" | "JvmStatic" | "JvmField"
            | "JvmOverloads" | "JvmInline" | "JvmSynthetic" | "JvmSuppressWildcards" | "Throws" | "Getter" | "Setter" | "Data" | "Builder" | "SuperBuilder" | "ToString" | "EqualsAndHashCode" | "AllArgsConstructor"
            | "NoArgsConstructor" | "RequiredArgsConstructor" | "Value" | "Slf4j" | "Log4j2" | "Log" | "CommonsLog" | "UtilityClass" | "Accessors" | "SneakyThrows" | "RequiresApi" | "TargetApi" | "RequiresPermission" | "Composable"
            | "ReadOnlyComposable" | "NonRestartableComposable" | "WorkerThread" | "MainThread" | "UiThread" | "AnyThread" | "BinderThread" | "CheckResult" | "CanIgnoreReturnValue" | "VisibleForTesting" | "OptIn" | "Stable" | "Immutable"
            | "Contract" | "Parcelize" | "Serializable" | "Transactional" | "Async" | "Cacheable" | "CacheEvict" | "Synchronized" | "Volatile" | "Transient" | "PublishedApi" | "DslMarker" | "Retention" | "Target" | "Documented"
            | "Inherited" | "HiltViewModel" | "AndroidEntryPoint" | "ThreadSafe" | "NotThreadSafe" | "GuardedBy" | "ColorInt" | "ColorRes" | "StringRes" | "DrawableRes" | "DimenRes" | "Px" | "Dimension" | "JsonIgnoreProperties"
            | "JsonInclude" | "JsonPropertyOrder" | "JsonClass" | "Generated" | "ExcludeFromCodeCoverage" | "Language" | "TestOnly" | "ApiStatus" | "SideOnly" | "Environment" | "OnlyIn" | "NullMarked" | "NonNullApi" | "Pure"
            | "ParametersAreNonnullByDefault" | "MethodsReturnNonnullByDefault" | "FieldsAreNonnullByDefault" | "Beta" | "RestrictTo" | "IntRange" | "FloatRange" | "Size" | "StyleRes" | "LayoutRes" | "IdRes" | "MenuRes" | "AttrRes"
    ) || ["Experimental", "Internal", "Delicate"].iter().any(|p| mark.starts_with(p))
}

/// `void onOrder(@Observes OrderPlaced order)`: the mark that hands the function
/// over stands before what it takes.
pub fn handed(head: &str) -> Option<&'static str> {
    ["@Observes", "@ObservesAsync", "@Disposes"].into_iter().find(|m| head.match_indices(m).any(|(at, _)| !head[at + m.len()..].starts_with(text::is_word)))
}

/// One source for several versions of what it extends: the code of the others
/// waits in comments, `//? if >=1.20 {` (Stonecutter) or `//#if MC>=12000`.
pub fn versions(source: &str) -> bool {
    ["//? if ", "/*? if ", "//?if ", "//#if "].iter().any(|m| source.contains(m))
}

/// Names that the language or its usual interfaces call by themselves.
pub fn by_name(lang: Lang, name: &str) -> Option<&'static str> {
    if matches!(
        name,
        "equals" | "hashCode" | "toString" | "compareTo" | "compare" | "clone" | "finalize" | "readObject" | "writeObject" | "readResolve" | "writeReplace" | "readExternal" | "writeExternal" | "readObjectNoData" | "close" | "iterator"
            | "hasNext" | "next" | "run" | "call" | "accept" | "apply" | "get" | "test" | "invoke" | "getValue" | "setValue" | "provideDelegate" | "serialVersionUID" | "serialPersistentFields" | "CREATOR" | "INSTANCE" | "TYPE" | "values"
            | "valueOf" | "premain" | "agentmain" | "onClick" | "actionPerformed" | "uncaughtException" | "initialize" | "start" | "stop" | "init" | "destroy" | "contextInitialized" | "contextDestroyed" | "doFilter" | "execute"
    ) {
        return Some("called by the language or a usual interface");
    }
    // Jenkins finds `doCheckName` and `doFillNameItems` by their names.
    let jenkins = lang == Lang::Java && ["doCheck", "doFill", "doIndex", "doTest", "doValidate"].iter().any(|p| name.starts_with(p));
    jenkins.then_some("called by its framework")
}

/// Bases of the applications of these languages: a manifest, a page or the code
/// names such a class, nothing else finds it. `Worker` is not one of them: the
/// phone keeps the name of the class of work that an older version asked for.
pub fn plain(base: &str) -> bool {
    matches!(
        base,
        "Runnable" | "Callable" | "Comparator" | "Serializable" | "Cloneable" | "AutoCloseable" | "Closeable" | "Iterable" | "Iterator" | "Parcelable" | "Supplier" | "Consumer" | "Function" | "Predicate" | "BiFunction" | "Activity"
            | "AppCompatActivity" | "ComponentActivity" | "FragmentActivity" | "PreferenceActivity" | "ListActivity" | "Fragment" | "DialogFragment" | "AppCompatDialogFragment" | "BottomSheetDialogFragment" | "PreferenceFragment" | "PreferenceFragmentCompat"
            | "ListFragment" | "Dialog" | "AlertDialog" | "Service" | "IntentService" | "BroadcastReceiver" | "ContentProvider" | "ViewModel" | "AndroidViewModel" | "LinearLayout" | "RelativeLayout" | "FrameLayout" | "ConstraintLayout" | "ViewGroup"
            | "TextView" | "ImageView" | "AppCompatTextView" | "AppCompatImageView" | "Adapter" | "ViewHolder" | "ListAdapter" | "BaseAdapter" | "ArrayAdapter" | "PagerAdapter" | "FragmentPagerAdapter" | "FragmentStateAdapter" | "ItemDecoration"
            | "ItemCallback" | "Callback" | "OnClickListener" | "AsyncTask" | "Handler" | "SQLiteOpenHelper" | "RoomDatabase" | "RuntimeException" | "Throwable" | "HashMap" | "LinkedHashMap" | "ArrayList" | "AbstractList"
            | "HashSet" | "InputStream" | "OutputStream" | "FilterInputStream" | "FilterOutputStream" | "Reader" | "Writer" | "TypeToken" | "TypeReference" | "ThreadLocal" | "TimerTask" | "ThreadFactory" | "InvocationHandler" | "JPanel" | "JFrame"
            | "JDialog" | "JComponent" | "AbstractTableModel" | "AbstractAction" | "ActionListener" | "MouseAdapter" | "KeyAdapter" | "WindowAdapter" | "CharSequence" | "Number" | "Any" | "KSerializer" | "JsonSerializer" | "JsonDeserializer" | "StdSerializer"
            | "StdDeserializer" | "Interceptor" | "Drawable" | "Animation" | "Interpolator" | "Subclass"
    )
}

/// Files that a tool runs by their name or their place.
pub fn by_place(path: &str) -> Option<&'static str> {
    let name = text::file_name(path);
    let within = |names: &[&str]| text::folder(path).split('/').any(|f| names.contains(&f));
    if name.ends_with(".gradle.kts") || name.ends_with(".main.kts") || within(&["buildSrc", "build-logic", "build-plugin", "build-plugins"]) {
        return Some("run by the build");
    }
    within(&["archetype-resources"]).then_some("a model of file")
}

/// `Cart.class.getMethods()`, `Cart::class.memberProperties`, `getClass().getDeclaredFields()`:
/// the class whose members are listed, or nothing for that of the file.
pub fn listed(source: &str) -> Vec<Option<String>> {
    let mut out = Vec::new();
    for mark in [".class.", "::class.", "javaClass.", "getClass().", "this::class."] {
        for (at, _) in source.match_indices(mark) {
            let rest = source[at + mark.len()..].trim_start_matches("java.").trim_start_matches("kotlin.");
            let asked = &rest[..rest.find(|c| !text::is_word(c)).unwrap_or(rest.len())];
            if LISTS.contains(&asked) {
                let owner = source[..at].rsplit(|c| !text::is_word(c)).next().unwrap_or("");
                out.push(owner.starts_with(char::is_uppercase).then(|| owner.to_owned()));
            }
        }
    }
    out
}

/// The build without its comments: texts stand, for the plugin names in them.
fn uncommented(written: &str) -> String {
    let comments = text::comments(written, text::Form::default());
    let mut out = String::with_capacity(written.len());
    let mut at = 0;
    for (from, to) in comments {
        out.push_str(&written[at..from]);
        out.push_str(&written[from..to].chars().map(|c| if c == '\n' { '\n' } else { ' ' }).collect::<String>());
        at = to;
    }
    out.push_str(&written[at..]);
    out
}

/// Where the texts (`'…'`, `"…"`, `"""…"""`, `` `…` ``) of a build stand.
fn strings(written: &str) -> Vec<(usize, usize)> {
    let bytes = written.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let triple = bytes[i..].starts_with(b"\"\"\"") || bytes[i..].starts_with(b"'''");
        if triple || matches!(bytes[i], b'"' | b'\'' | b'`') {
            let (mark, end): (&[u8], usize) = if triple { (&bytes[i..i + 3], i + 3) } else { (&bytes[i..i + 1], i + 1) };
            let mut at = end;
            while at < bytes.len() && !bytes[at..].starts_with(mark) {
                at += 1 + usize::from(bytes[at] == b'\\' && mark.len() == 1 && bytes[i] != b'`');
            }
            let close = (at + mark.len()).min(bytes.len());
            out.push((i, close));
            i = close.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

fn skip_ws(code: &str, mut at: usize) -> usize {
    while code[at..].chars().next().is_some_and(|c| c.is_whitespace()) {
        at += code[at..].chars().next().map_or(1, char::len_utf8);
    }
    at
}

fn word_at(code: &str, at: usize, word: &str) -> bool {
    code[at..].starts_with(word)
        && !code[at + word.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_')
        && (at == 0 || !(code.as_bytes()[at - 1].is_ascii_alphanumeric() || code.as_bytes()[at - 1] == b'_'))
}

fn quoted(code: &str, at: usize) -> Option<(String, usize)> {
    let quote = *code.as_bytes().get(at)?;
    if !matches!(quote, b'"' | b'\'') {
        return None;
    }
    let mut end = at + 1;
    while end < code.len() && code.as_bytes()[end] != quote {
        end += 1 + usize::from(code.as_bytes()[end] == b'\\');
    }
    (end < code.len()).then(|| (code[at + 1..end].to_owned(), end + 1))
}

fn applied_false(code: &str, from: usize) -> bool {
    let to = code[from..].find('\n').map_or(code.len(), |n| from + n);
    code[from..to].contains("apply false")
}

/// Plugin names a build applies: `id("…")`, `` `…` ``, `apply plugin: "…"`.
fn applied_in(code: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |name: String| {
        if !out.contains(&name) {
            out.push(name);
        }
    };
    let mut i = 0;
    while let Some(at) = code[i..].find('`') {
        let at = i + at;
        if let Some(end) = code[at + 1..].find('`') {
            push(code[at + 1..at + 1 + end].to_owned());
            i = at + end + 2;
        } else {
            break;
        }
    }
    for (at, _) in code.match_indices("id").filter(|(at, _)| word_at(code, *at, "id")) {
        let mut next = skip_ws(&code, at + 2);
        if code[next..].starts_with('(') {
            next = skip_ws(&code, next + 1);
        }
        if let Some((name, _)) = quoted(code, next).filter(|(_, end)| !applied_false(code, *end)) {
            push(name);
        }
    }
    for (at, _) in code.match_indices("apply").filter(|(at, _)| word_at(code, *at, "apply")) {
        let mut end = (at + 85).min(code.len());
        while !code.is_char_boundary(end) {
            end -= 1;
        }
        let window = &code[at + 5..end];
        if !window.contains("plugin") {
            continue;
        }
        for (from, _) in window.match_indices(['"', '\'']) {
            if let Some((name, _)) = quoted(window, from).filter(|(_, end)| !applied_false(code, at + 5 + *end)) {
                push(name);
                break;
            }
        }
    }
    out
}

/// Does a block opened at `open` (a `{`) hold `word` outside of its texts?
fn block_holds(code: &str, marks: &[(usize, usize)], open: usize, word: &str) -> bool {
    let inside = |at: usize| marks.iter().any(|(from, to)| *from <= at && at < *to);
    let (mut depth, mut i) = (0i32, open);
    while i < code.len() {
        if let Some(&(_, to)) = marks.iter().find(|(from, _)| *from == i) {
            i = to;
            continue;
        }
        match code.as_bytes()[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return code[open + 1..i].match_indices(word).any(|(at, _)| word_at(code, open + 1 + at, word) && !inside(open + 1 + at));
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

/// Does this Gradle build send what it makes to a repository of packages?
pub fn gradle_publishes(written: &str) -> bool {
    let code = uncommented(written);
    let marks = strings(&code);
    let applied = applied_in(&code);
    if applied.iter().any(|n| matches!(n.as_str(), "maven-publish" | "com.vanniktech.maven.publish")) {
        return true;
    }
    let outside = |at: usize| !marks.iter().any(|(from, to)| *from <= at && at < *to);
    let opens = |word: &str| {
        code.match_indices(word).any(|(at, _)| {
            if !word_at(&code, at, word) || !outside(at) {
                return false;
            }
            let next = skip_ws(&code, at + word.len());
            code[next..].starts_with('{')
        })
    };
    if opens("publishing") || opens("mavenPublishing") {
        return true;
    }
    // `signing { sign(publishing.publications["maven"]) }`.
    code.match_indices("signing").any(|(at, _)| {
        if !word_at(&code, at, "signing") || !outside(at) {
            return false;
        }
        let next = skip_ws(&code, at + 7);
        code[next..].starts_with('{') && block_holds(&code, &marks, next, "publishing")
    }) || code.match_indices("alias").any(|(at, _)| {
        if !word_at(&code, at, "alias") || applied_false(&code, at) {
            return false;
        }
        let next = skip_ws(&code, at + 5);
        code[next..].starts_with('(')
            && code[next..].split(')').next().is_some_and(|inside| {
                (inside.contains("vanniktech") && inside.contains("publish")) || inside.trim().ends_with("maven.publish") || inside.trim().ends_with("plugins.publish")
            })
    })
}

/// Plugin names this build applies.
pub fn applied(written: &str) -> Vec<String> {
    applied_in(&uncommented(written))
}

/// Does the root build publish what its `subprojects` or `allprojects` make?
pub fn subprojects_publish(written: &str) -> bool {
    let code = uncommented(written);
    let marks = strings(&code);
    ["subprojects", "allprojects"].iter().any(|word| {
        code.match_indices(word).any(|(at, _)| {
            if !word_at(&code, at, word) || marks.iter().any(|(from, to)| *from <= at && at < *to) {
                return false;
            }
            let next = skip_ws(&code, at + word.len());
            if !code[next..].starts_with('{') {
                return false;
            }
            let (mut depth, mut i) = (0i32, next);
            let mut close = code.len();
            while i < code.len() {
                if let Some(&(_, to)) = marks.iter().find(|(from, _)| *from == i) {
                    i = to;
                    continue;
                }
                match code.as_bytes()[i] {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            close = i + 1;
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            gradle_publishes(&code[next..close])
        })
    })
}

/// Makes a program, or an application for a phone: what it holds is for itself.
fn application(written: &str) -> bool {
    let marks = ["com.android.application", "android.application", "androidApplication", "compose.desktop", "org.springframework.boot", "spring.boot", "<packaging>war", "spring-boot-maven-plugin", "io.quarkus", "quarkus-maven-plugin"];
    let code = uncommented(written);
    let lines: Vec<&str> = code.lines().map(str::trim).filter(|l| !l.contains("apply false")).collect();
    !written.contains("<packaging>pom") && lines.iter().any(|l| marks.iter().any(|m| l.contains(m))) && !lines.iter().any(|l| l.contains("java-library"))
}

/// Does this build send what it makes to a repository of packages?
pub fn published(written: &str) -> Option<String> {
    if application(written) {
        return None;
    }
    if written.contains("<project") {
        let marks = ["central-publishing", "nexus-staging", "<distributionManagement>", "maven-gpg-plugin", "maven-source-plugin", "<packaging>maven-plugin", "<packaging>hpi"];
        return marks.iter().any(|m| written.contains(m)).then(|| "pom.xml prepares it for a repository".to_owned());
    }
    gradle_publishes(written).then(|| "its build publishes it".to_owned())
}

/// Does the page of the project say how to depend on it?
pub fn asked_for(written: &str, readme: &str, jitpack: bool, paths: &[String]) -> Option<String> {
    if application(written) {
        return None;
    }
    if jitpack {
        return Some("jitpack.yml builds it for others".into());
    }
    if offers(readme, paths) {
        return Some("the README says how to depend on it".into());
    }
    // `<artifactId>` of the project itself, after that of its parent.
    let own = written.contains("<project").then(|| written.split("</parent>").last().unwrap_or("").split("<artifactId>").nth(1).and_then(|r| r.split('<').next())).flatten();
    let own = own.filter(|o| readme.contains(&format!("<artifactId>{}</artifactId>", o.trim())));
    own.map(|o| format!("the README says how to depend on `{}`", o.trim()))
}

/// Turns the objects of the project into JSON or into a page, by their getters.
pub fn reads_beans(module: &str) -> bool {
    ["org.springframework", "com.fasterxml.jackson", "tools.jackson", "jakarta.", "javax.ws", "javax.persistence", "javax.faces", "io.micronaut", "io.quarkus", "org.thymeleaf", "freemarker", "org.mapstruct", "com.alibaba.fastjson", "org.yaml.snakeyaml"]
        .iter()
        .any(|m| module.starts_with(m))
}

/// The mark of a class that a container makes once: nothing writes it as JSON.
pub fn serves(root: &str) -> bool {
    ["Service", "Component", "Repository", "Controller", "RestController", "Configuration", "ApplicationScoped", "Singleton", "RequestScoped", "Stateless", "Path", "ControllerAdvice", "RestControllerAdvice", "SpringBootApplication", "Aspect", "Mapper"]
        .iter()
        .any(|m| root.strip_prefix("marked `").and_then(|r| r.strip_suffix('`')).is_some_and(|r| r.rsplit('.').next() == Some(m)))
}

/// Imports of a mod of Minecraft: such a project replaces classes of the game
/// and of its libraries, and what calls them is nowhere to be read.
pub fn game(module: &str) -> bool {
    ["net.minecraft.", "com.mojang.", "net.minecraftforge.", "net.neoforged.", "net.fabricmc."].iter().any(|m| module.starts_with(m))
}

/// `getTotal`, `isPaid`: what a bean answers to.
pub fn getter(name: &str) -> bool {
    ["get", "is"].iter().any(|p| name.strip_prefix(p).is_some_and(|r| r.starts_with(char::is_uppercase)))
}

/// `setTotal`: what fills a bean from JSON, a form or the settings.
pub fn setter(name: &str) -> bool {
    name.strip_prefix("set").is_some_and(|r| r.starts_with(char::is_uppercase))
}

/// Does something start here: a program, an application, a mod, a plugin?
pub fn runs(path: &str, source: &str) -> bool {
    let name = text::file_name(path);
    match name.rsplit('.').next() {
        Some("java" | "kt") => ["void main(", "fun main(", "@SpringBootApplication", "@QuarkusMain", "@Mod(", "extends Application", "@RestController", "@Controller", "@Service", "@WebServlet", "@Path(", "@ApplicationScoped", "@HiltAndroidApp"].iter().any(|m| source.contains(m)),
        // A jar that holds all that it needs is run, or given to a program that runs it.
        _ if matches!(name, "build.gradle" | "build.gradle.kts" | "pom.xml") => ["shadowJar", "gradleup.shadow", "johnrengelman.shadow", "maven-shade-plugin", "maven-assembly-plugin", "mainClass"].iter().any(|m| source.contains(m)),
        Some("xml") => name == "web.xml" || name == "plugin.xml" || name == "AndroidManifest.xml" && source.contains("<activity"),
        Some("json") => matches!(name, "fabric.mod.json" | "quilt.mod.json" | "velocity-plugin.json"),
        Some("toml") => name.ends_with("mods.toml"),
        Some("yml") => matches!(name, "plugin.yml" | "paper-plugin.yml" | "bungee.yml"),
        _ => matches!(name, "mcmod.info" | "xposed_init" | "java_init.list"),
    }
}

/// `implementation("com.shop:rates:1.0")` in the page of a project whose
/// packages are `com.shop`: it tells how to depend on itself.
pub fn offers(readme: &str, paths: &[String]) -> bool {
    let asks = |l: &&str| ["implementation", "api(", "api ", "compileOnly", "modApi", "modCompileOnly"].iter().any(|w| l.trim_start().trim_start_matches("include(").to_ascii_lowercase().starts_with(&w.to_ascii_lowercase())) || l.contains("modImplementation");
    readme.lines().filter(asks).filter_map(|l| l.split(['"', '\'']).nth(1)).filter(|d| d.matches(':').count() > 0).filter_map(|d| d.split(':').next()).any(|group| {
        let folder = format!("/{}/", group.replace('.', "/"));
        group.contains('.') && paths.iter().any(|p| p.contains(&folder) && (p.ends_with(".java") || p.ends_with(".kt")))
    })
}

/// Who wrote the package of this file: `com.shop`, `io.github.someone`.
fn owner(path: &str) -> Option<String> {
    if !(path.ends_with(".java") || path.ends_with(".kt")) {
        return None;
    }
    let at = ["/java/", "/kotlin/"].iter().filter_map(|m| path.rfind(m).map(|at| at + m.len())).max()?;
    let folders: Vec<&str> = text::folder(&path[at.min(path.len())..]).split('/').collect();
    let flat = folders.first()?.split('.').chain(folders.iter().skip(1).copied()).collect::<Vec<_>>();
    let hosted = matches!(flat.get(1), Some(&("github" | "gitlab" | "gitee" | "codeberg" | "sourceforge")));
    let take = if hosted { 3 } else { 2 };
    (flat.len() > take - 1).then(|| flat[..take].join("."))
}

/// `"org.lwjgl:lwjgl:3.3"`, `<groupId>org.lwjgl</groupId>`, `module = "org.lwjgl:lwjgl"`:
/// who makes what this build asks for.
pub fn makers(path: &str, written: &str) -> Vec<String> {
    let name = text::file_name(path);
    let quoted = || written.split(['"', '\'']).skip(1).step_by(2).filter_map(|q| q.split_once(':')).map(|q| q.0);
    let found: Vec<&str> = match name {
        "pom.xml" => written.split("<groupId>").skip(1).filter_map(|r| r.split('<').next()).collect(),
        "build.gradle" | "build.gradle.kts" => quoted().collect(),
        _ if name.ends_with(".versions.toml") => quoted().chain(written.split("group = \"").skip(1).filter_map(|r| r.split('"').next())).collect(),
        _ => Vec::new(),
    };
    found.into_iter().map(str::trim).filter(|g| g.contains('.') && g.chars().all(|c| text::is_word(c) || c == '.' || c == '-')).map(str::to_owned).collect()
}

/// Files whose package is that of somebody else, in a project that has one of
/// its own: copied from another one and kept as they came, or put in its place.
pub fn copied<'a>(paths: impl Iterator<Item = &'a str>, makers: &HashSet<String>) -> Vec<bool> {
    let paths: Vec<&str> = paths.collect();
    let owners: Vec<Option<String>> = paths.iter().map(|p| owner(p)).collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for owner in owners.iter().flatten() {
        *counts.entry(owner).or_default() += 1;
    }
    let all: usize = counts.values().sum();
    let most = counts.values().copied().max().unwrap_or(0);
    let theirs: Vec<String> = makers.iter().filter(|m| owner(&format!("/java/{}/a/A.java", m.replace('.', "/"))).is_some_and(|o| counts.get(o.as_str()).is_some_and(|n| *n < most))).map(|m| format!("/{}/", m.replace('.', "/"))).collect();
    let copied = |(path, owner): (&&str, &Option<String>)| owner.as_deref().is_some_and(|o| most * 10 >= all * 7 && counts[o] * 10 < most || theirs.iter().any(|t| path.contains(t)));
    paths.iter().zip(&owners).map(copied).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_whose_members_are_listed() {
        assert_eq!(listed("for (Method m : Cart.class.getDeclaredMethods()) {}"), [Some("Cart".into())]);
        assert_eq!(listed("Cart::class.java.declaredMethods; Cart::class.memberProperties"), [Some("Cart".into()), Some("Cart".into())]);
        assert_eq!(listed("getClass().getFields()"), [None]);
        assert!(listed("Cart.class.getName(); Cart::class.java").is_empty());
    }

    #[test]
    fn a_package_of_somebody_else() {
        let ours: Vec<String> = (0..20).map(|n| format!("app/src/main/java/com/shop/a/F{n}.kt")).collect();
        let paths = ours.iter().map(String::as_str).chain(["app/src/main/java/com/other/onnx/Vad.kt"]);
        let none = HashSet::new();
        assert_eq!(copied(paths, &none).iter().filter(|c| **c).count(), 1);
        let two = ["src/main/java/com/shop/A.java", "src/main/java/com/shop/C.java", "src/main/java/org/lwjgl/opengl/GL11.java"];
        assert!(!copied(two.into_iter(), &none).contains(&true));
        let asked: HashSet<String> = makers("build.gradle", "dependencies {\n    implementation 'org.lwjgl:lwjgl:3.3'\n    api project(\":core\")\n    api 'com.shop:core:1'\n}").into_iter().collect();
        assert_eq!(asked.len(), 2);
        assert_eq!(copied(two.into_iter(), &asked), [false, false, true]);
        assert_eq!(makers("gradle/libs.versions.toml", "a = { module = \"org.a:b\" }\nc = { group = \"org.c\", name = \"d\" }"), ["org.a", "org.c"]);
        assert_eq!(makers("pom.xml", "<groupId>org.a</groupId><groupId>${project.groupId}</groupId>"), ["org.a"]);
        assert_eq!(owner("a/src/main/kotlin/io/github/me/app/A.kt").as_deref(), Some("io.github.me"));
    }

    #[test]
    fn a_library_or_an_application() {
        assert!(published("plugins {\n    `maven-publish`\n}\n").is_some() && published("mavenPublishing {\n}\n").is_some() && published("plugins {\n    alias(libs.plugins.vanniktech.publish)\n}").is_some());
        for app in ["plugins {\n    id(\"com.android.application\")\n    `maven-publish`\n}\n", "compose.desktop {\n    // what is published\n    publishTo = 1\n}\n", "plugins {\n    id(\"maven-publish\") apply false\n}\n", "val a = publishNotes()\n"] {
            assert!(published(app).is_none(), "{app}");
        }
        assert!(published("/* Checks that `publishToMavenLocal` and maven-publish and publishing { work. */\nplugins {\n    kotlin(\"jvm\")\n}\n").is_none());
        assert!(published("val s = \"maven-publish\"\nval t = \"publishing {\"\n").is_none());
        assert!(published("signing {\n    sign(publishing.publications[\"maven\"])\n}\n").is_some());
        assert!(subprojects_publish("subprojects {\n    apply(plugin = \"maven-publish\")\n}\n") && !subprojects_publish("subprojects {\n    // maven-publish\n}\n"));
        let pom = "<project><parent><artifactId>up</artifactId></parent><artifactId>rates</artifactId></project>";
        assert!(published(pom).is_none() && asked_for(pom, "Add `<artifactId>rates</artifactId>`.", false, &[]).is_some() && asked_for(pom, "<artifactId>up</artifactId>", false, &[]).is_none());
        assert!(asked_for("plugins {}", "", true, &[]).is_some());
        let ours = ["core/src/main/java/com/shop/Rates.java".to_owned()];
        assert!(offers("```\n    implementation(\"com.shop:rates:1.0\")\n```", &ours) && offers("implementation 'com.shop:rates:1.0'", &ours));
        assert!(!offers("implementation 'com.google.code.gson:gson:2.0'", &ours) && !offers("the implementation of \"com.shop:a\"", &ours));
    }

    #[test]
    fn what_a_page_or_a_serializer_reads() {
        assert!(setter("setTotal") && !setter("setup") && getter("getTotal") && getter("isPaid") && !getter("get") && !getter("issue"));
        assert!(serves("marked `Service`") && !serves("marked `Entity`") && !serves("Service"));
    }
}
