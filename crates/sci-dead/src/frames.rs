//! What calls a declaration without naming it: languages, frameworks, runners.
use crate::{jvm, read, text};
use sci_uast::Lang;

/// Functions of the C library that a program may bring its own version of.
const C_LIBRARY: [&str; 60] = [
    "malloc", "calloc", "realloc", "free", "memalign", "posix_memalign", "aligned_alloc", "valloc", "cfree", "memcpy", "memmove", "memset", "memcmp", "memchr", "strlen", "strcpy", "strncpy", "strcat", "strncat",
    "strcmp", "strncmp", "strcasecmp", "strncasecmp", "strchr", "strrchr", "strstr", "strdup", "strndup", "strlcpy", "strlcat", "strsep", "strtok_r", "printf", "fprintf", "snprintf", "vsnprintf", "puts", "putchar",
    "getline", "getdelim", "open", "close", "read", "write", "lseek", "fstat", "isatty", "sbrk", "abort", "exit", "assert", "atexit", "getenv", "setenv", "unsetenv", "gettimeofday", "clock_gettime", "nanosleep", "usleep", "fork",
];

/// Marks a test.
pub fn tests(mark: &str) -> bool {
    let last = mark.rsplit(['.', ':']).next().unwrap_or(mark);
    matches!(last, "test" | "rstest" | "bench" | "Test" | "Fact" | "Theory" | "TestMethod" | "TestCase" | "parametrize" | "test_case" | "proptest" | "quickcheck" | "fixture" | "case")
        || jvm::tests(last)
}

/// Changes how a declaration behaves, without handing it to anybody.
pub fn passive(lang: Lang, mark: &str) -> bool {
    let last = mark.rsplit(['.', ':']).next().unwrap_or(mark);
    match lang {
        Lang::Python => matches!(
            last,
            "staticmethod" | "classmethod" | "property" | "cached_property" | "lru_cache" | "cache" | "wraps" | "contextmanager" | "asynccontextmanager"
                | "abstractmethod" | "dataclass" | "total_ordering" | "overload" | "final" | "deprecated" | "no_type_check" | "runtime_checkable"
                | "unique" | "njit" | "jit" | "setter" | "getter" | "deleter" | "inject_now" | "retry" | "timed" | "timeit" | "singledispatch"
                | "define" | "frozen" | "attrs" | "no_grad" | "inference_mode" | "beartype" | "typechecked"
        ),
        Lang::Rust => matches!(
            last,
            "derive" | "allow" | "warn" | "deny" | "inline" | "must_use" | "doc" | "cfg" | "cfg_attr" | "repr" | "serde" | "default" | "non_exhaustive"
                | "track_caller" | "deprecated" | "cold" | "instrument" | "async_trait" | "error" | "from" | "expect" | "async_recursion"
                | "target_feature" | "macro_use" | "path" | "macro_export" | "const_trait" | "serde_as" | "skip_serializing_none" | "bon" | "builder"
        ),
        Lang::CSharp => matches!(
            last.trim_end_matches("Attribute"),
            "Obsolete" | "MethodImpl" | "DebuggerStepThrough" | "DebuggerDisplay" | "SuppressMessage" | "Flags" | "StructLayout" | "Pure" | "SupportedOSPlatform"
                | "UnsupportedOSPlatform" | "NotNull" | "return" | "EditorBrowsable" | "DllImport" | "LibraryImport" | "UnmanagedFunctionPointer" | "ExcludeFromCodeCoverage"
        ),
        Lang::Php => matches!(last, "Deprecated" | "Pure" | "SensitiveParameter" | "ArrayShape" | "Computed"),
        Lang::C | Lang::Cpp => !matches!(last, "constructor" | "destructor" | "used" | "interrupt" | "dllexport" | "visibility"),
        Lang::JavaScript | Lang::TypeScript => matches!(last, "deprecated" | "sealed" | "memoize" | "bind" | "autobind" | "observable" | "computed"),
        Lang::Java | Lang::Kotlin => jvm::passive(last),
        Lang::Swift => matches!(
            last,
            "State" | "StateObject" | "ObservedObject" | "Published" | "Binding" | "Bindable" | "Environment" | "EnvironmentObject" | "AppStorage" | "SceneStorage" | "FocusState" | "GestureState" | "Namespace" | "MainActor" | "discardableResult"
                | "available" | "inlinable" | "inline" | "escaping" | "autoclosure" | "frozen" | "Observable" | "ViewBuilder" | "ToolbarContentBuilder" | "SceneBuilder" | "ViewModifierBuilder" | "Sendable" | "preconcurrency" | "unchecked"
                | "usableFromInline" | "warn_unqualified_access" | "nonobjc" | "resultBuilder" | "propertyWrapper" | "dynamicMemberLookup" | "dynamicCallable" | "Model" | "Generable" | "objcMembers" | "concurrent" | "retroactive" | "unknown"
                | "TableColumnBuilder" | "CommandsBuilder" | "WidgetBundleBuilder" | "ChartContentBuilder" | "globalActor" | "Injected" | "Dependency" | "Reducer" | "ObservableState" | "DependencyClient" | "CasePathable" | "Presents" | "Shared"
        ) || last.ends_with("Actor") || last.ends_with("Builder"),
        _ => true,
    }
}

/// Names that a language or its usual libraries call by themselves.
pub fn by_name(lang: Lang, name: &str, kind: &str, member: bool) -> Option<&'static str> {
    const LANGUAGE: Option<&str> = Some("called by the language");
    // `Java_com_shop_Cart_total`: the native method `total` of a class of Java or Kotlin.
    if name.starts_with("Java_") || name.starts_with("JNI_On") {
        return Some("called by Java");
    }
    if name == "main" || name == "_" {
        return Some("entry of the program");
    }
    match lang {
        Lang::Python if name.starts_with("__") && name.ends_with("__") || name.len() > 2 && !name.starts_with("__") && name.starts_with('_') && name.ends_with('_') => LANGUAGE,
        Lang::Python if kind == "function" && matches!(name, "define_env" | "lambda_handler" | "handler" | "upgrade" | "downgrade" | "setup" | "application" | "app") => Some("entry known to its tools"),
        Lang::Python if member && matches!(name, "setUp" | "tearDown" | "setUpClass" | "tearDownClass" | "setUpTestData" | "asyncSetUp" | "asyncTearDown" | "model_post_init" | "emit" | "run" | "default" | "forward" | "model_config") => Some("called by its base class"),
        Lang::Python if kind == "constant" && matches!(name, "revision" | "down_revision" | "branch_labels" | "depends_on" | "pytest_plugins" | "pytestmark" | "app" | "application" | "urlpatterns" | "default_app_config" | "logger" | "DOCUMENTATION" | "EXAMPLES" | "RETURN" | "ANSIBLE_METADATA") => {
            Some("read by its tools")
        }
        // The program that loads them asks for these names.
        Lang::Python if !member && kind == "function" && ["async_setup", "async_unload", "async_remove", "async_migrate", "async_get", "async_register", "async_step", "async_reload"].iter().any(|p| name.starts_with(p)) => Some("asked for by the program that loads this module"),
        Lang::JavaScript | Lang::TypeScript if member && matches!(
            name,
            "constructor" | "toString" | "toJSON" | "valueOf" | "render" | "componentDidMount" | "componentDidUpdate" | "componentWillUnmount" | "componentDidCatch"
                | "getDerivedStateFromError" | "getDerivedStateFromProps" | "shouldComponentUpdate" | "getSnapshotBeforeUpdate" | "connectedCallback"
                | "disconnectedCallback" | "attributeChangedCallback" | "adoptedCallback" | "handleEvent" | "then" | "next" | "return" | "throw" | "dispose" | "asyncDispose" | "apply" | "install" | "ngOnInit" | "ngOnDestroy" | "ngOnChanges" | "ngAfterViewInit"
                | "getTreeItem" | "getChildren" | "getParent" | "resolveTreeItem" | "resolveWebviewView" | "deserializeWebviewPanel"
        ) || member && name.strip_prefix("provide").is_some_and(|r| r.starts_with(char::is_uppercase)) => Some("called by the language or its framework"),
        // A function of CloudFront or Lambda, a script of Google: the host asks for the name.
        Lang::JavaScript | Lang::TypeScript if !member && kind == "function" && matches!(name, "handler" | "doGet" | "doPost" | "onOpen" | "onEdit" | "onInstall" | "onFormSubmit") => Some("called by what hosts it"),
        Lang::Ruby if matches!(name, "lambda_handler" | "handler") => Some("called by what hosts it"),
        Lang::CSharp if name == "FunctionHandler" => Some("called by what hosts it"),
        // `onerror = report` at the top of a worker or a page.
        Lang::JavaScript | Lang::TypeScript if !member && matches!(
            name,
            "onmessage" | "onmessageerror" | "onerror" | "onunhandledrejection" | "onrejectionhandled" | "onconnect" | "oninstall" | "onactivate" | "onfetch" | "onpush" | "onsync" | "onnotificationclick" | "onnotificationclose" | "onload"
                | "onunload" | "onbeforeunload" | "onhashchange" | "onpopstate" | "onresize" | "onscroll" | "onoffline" | "ononline" | "onlanguagechange" | "onstorage"
        ) => Some("called by the browser"),
        Lang::Go if name == "init" => LANGUAGE,
        Lang::Go if member && matches!(
            name,
            "String" | "Error" | "Unwrap" | "Is" | "As" | "Read" | "Write" | "Close" | "Seek" | "ReadAt" | "WriteTo" | "ReadFrom" | "ServeHTTP" | "RoundTrip" | "Len" | "Less" | "Swap"
                | "Push" | "Pop" | "Scan" | "Value" | "Format" | "GoString" | "Open" | "Stat" | "Name" | "Size" | "Mode" | "ModTime" | "IsDir" | "Sys" | "Readdir" | "ReadDir" | "Info" | "Type"
                | "Set" | "Get" | "Lock" | "Unlock" | "Timeout" | "Temporary" | "Deadline" | "Done" | "Err" | "Handle" | "Enabled" | "WithAttrs" | "WithGroup" | "Validate" | "Header" | "WriteHeader"
                | "Flush" | "Hijack" | "TableName" | "BeforeCreate" | "BeforeSave" | "AfterFind" | "Init" | "Update" | "View" | "Start" | "Stop" | "Run"
                | "Cause" | "LogValue" | "IsZero" | "Reset" | "Sum" | "BlockSize" | "WriteByte" | "WriteString" | "WriteRune" | "WriteAt" | "ReadByte" | "UnreadByte" | "ReadRune" | "UnreadRune" | "ReadString" | "Sync"
                | "Network" | "Addr" | "LocalAddr" | "RemoteAddr" | "SetDeadline" | "SetReadDeadline" | "SetWriteDeadline" | "Accept" | "IsBoolFlag" | "CloseWrite" | "CloseRead" | "CloseIdleConnections"
        ) => Some("may answer an interface"),
        Lang::Go if member && ["Marshal", "Unmarshal", "Encode", "Decode"].iter().any(|p| name.starts_with(p)) => Some("may answer an interface"),
        Lang::Go if ["Test", "Benchmark", "Example", "Fuzz"].iter().any(|p| name.starts_with(p)) => Some("called by the test runner"),
        Lang::Rust if member && matches!(name, "drop" | "fmt" | "from" | "next" | "poll" | "deref") => LANGUAGE,
        // The compiler says nothing of these: whoever wrote it so knows that nothing uses it.
        Lang::Rust if name.starts_with('_') => Some("written with `_`: unused on purpose"),
        // `#[serde(with = "seconds")]` calls both in the module `seconds`.
        Lang::Rust if kind == "function" && matches!(name, "serialize" | "deserialize") => LANGUAGE,
        Lang::C | Lang::Cpp if matches!(name, "wmain" | "WinMain" | "wWinMain" | "DllMain" | "LLVMFuzzerTestOneInput" | "LLVMFuzzerInitialize" | "setup" | "loop" | "app_main") => Some("entry of the program"),
        Lang::C | Lang::Cpp if name.starts_with("__") || C_LIBRARY.contains(&name) => Some("takes the place of a function of the C library"),
        Lang::Cpp if name.starts_with(['~']) || name.starts_with("operator") || !name.starts_with(|c: char| c.is_alphabetic() || c == '_') => LANGUAGE,
        Lang::Cpp if member && matches!(name, "begin" | "end" | "cbegin" | "cend" | "size" | "what" | "swap" | "value_type" | "iterator" | "const_iterator" | "type" | "parse" | "format"
            // What the templates of the standard library ask for: locks, containers, iterators, allocators, engines, coroutines.
            | "lock" | "unlock" | "try_lock" | "try_lock_for" | "try_lock_until" | "lock_shared" | "unlock_shared" | "try_lock_shared" | "try_lock_shared_for" | "try_lock_shared_until"
            | "rbegin" | "rend" | "crbegin" | "crend" | "data" | "empty" | "push_back" | "push_front" | "insert" | "front" | "back" | "pop_back" | "pop_front" | "max_size" | "clear"
            | "allocate" | "deallocate" | "construct" | "destroy" | "rebind" | "min" | "max" | "seed" | "discard" | "now" | "count" | "value" | "get"
            | "reference" | "const_reference" | "pointer" | "const_pointer" | "difference_type" | "size_type" | "iterator_category" | "key_type" | "mapped_type" | "result_type" | "argument_type" | "is_transparent" | "propagate_on_container_move_assignment"
            | "await_ready" | "await_suspend" | "await_resume" | "await_transform" | "initial_suspend" | "final_suspend" | "get_return_object" | "get_return_object_on_initial_suspend" | "return_void" | "return_value" | "yield_value" | "unhandled_exception" | "promise_type"
            | "SetUp" | "TearDown" | "SetUpTestSuite" | "TearDownTestSuite") => LANGUAGE,
        // Qt ties `on_button_clicked` to the button by its name.
        Lang::Cpp if member && name.starts_with("on_") && name.matches('_').count() > 1 => Some("tied to a widget by its name"),
        // `void AShip::Fire_Implementation()`: called by what the tool of Unreal writes from `UFUNCTION`.
        Lang::Cpp if member && (name.ends_with("_Implementation") || name.ends_with("_Validate")) => Some("called by what Unreal writes"),
        Lang::Cpp if member && matches!(name, "_bind_methods" | "_notification" | "_get_property_list" | "_validate_property" | "_property_can_revert" | "_property_get_revert" | "_to_string") => Some("called by a macro of Godot"),
        Lang::C | Lang::Cpp if matches!(name, "serialEvent" | "serialEvent1" | "serialEvent2" | "serialEvent3" | "serialEventRun" | "initVariant" | "vApplicationIdleHook" | "vApplicationTickHook" | "vApplicationStackOverflowHook" | "vApplicationMallocFailedHook" | "vApplicationDaemonTaskStartupHook") => Some("called by the board"),
        Lang::Cpp if matches!(name, "PrintTo" | "from_json" | "to_json" | "hash_value" | "qHash" | "tag_invoke") => LANGUAGE,
        Lang::CSharp if matches!(
            name,
            "Main" | "ToString" | "Equals" | "GetHashCode" | "Dispose" | "DisposeAsync" | "CompareTo" | "GetEnumerator" | "Current" | "Deconstruct" | "ConfigureServices" | "Configure" | "InitializeComponent"
                | "PrintMembers" | "MoveNext" | "MoveNextAsync" | "GetAsyncEnumerator" | "GetAwaiter" | "GetResult" | "OnCompleted" | "UnsafeOnCompleted" | "GetPinnableReference" | "AppendLiteral" | "AppendFormatted" | "Slice" | "Add"
        ) || name.contains('.') || name.starts_with("operator") || member && name.starts_with("ShouldSerialize") => Some("called by the language or its framework"),
        Lang::Ruby if name.ends_with('=') || !name.starts_with(|c: char| c.is_alphabetic() || c == '_') => LANGUAGE,
        // The steps of a record of Rails: `Order.after_commit Mailer` asks `Mailer` for `after_commit`.
        Lang::Ruby if member && ["before_", "after_", "around_"].iter().any(|p| name.strip_prefix(p).is_some_and(|r| {
            ["save", "create", "update", "destroy", "commit", "rollback", "validation", "initialize", "find", "touch", "action", "perform", "enqueue"].contains(&r.split('_').next().unwrap_or(""))
        })) => Some("called by its framework"),
        Lang::Ruby if member && (name.starts_with("to_") || matches!(
            name,
            "initialize" | "method_missing" | "respond_to_missing?" | "inspect" | "hash" | "eql?" | "coerce" | "each" | "call" | "perform" | "inherited" | "included" | "extended" | "prepended"
                | "method_added" | "const_missing" | "as_json" | "up" | "down" | "change" | "validate_each" | "marshal_dump" | "marshal_load" | "initialize_copy" | "deliver!" | "persisted?" | "default_url_options"
                | "encode_with" | "pretty_print" | "pretty_print_cycle" | "pretty_print_inspect" | "init_with" | "committed!" | "rolledback!" | "before_committed!" | "trigger_transactional_callbacks?" | "add_to_transaction" | "<=>" | "respond_to?" | "deconstruct" | "deconstruct_keys"
        )) => Some("called by the language or its framework"),
        Lang::Php if name.starts_with("__") => LANGUAGE,
        // Laravel calls `bootHasHost` for a trait `HasHost`.
        Lang::Php if member && ["boot", "initialize"].iter().any(|p| name.strip_prefix(p).is_some_and(|r| r.starts_with(char::is_uppercase))) => Some("called by its framework"),
        Lang::Php if member && (matches!(
            name,
            "getDefaultPriority" | "getDefaultName" | "getDefaultIndexName" | "getSubscribedEvents" | "getSubscribedServices" | "getExtendedTypes" | "loadValidatorMetadata" | "compose" | "handle" | "boot" | "register" | "up" | "down" | "run" | "rules" | "authorize" | "messages" | "attributes" | "definition" | "via" | "toMail" | "toArray" | "toDatabase" | "toHtml" | "broadcastOn"
                | "envelope" | "content" | "attachments" | "build" | "failed" | "schedule" | "commands" | "configure" | "render" | "jsonSerialize" | "count" | "getIterator" | "offsetGet" | "offsetSet" | "offsetExists"
                | "offsetUnset" | "current" | "key" | "next" | "rewind" | "valid" | "serialize" | "unserialize" | "prepareForValidation" | "withValidator" | "passedValidation" | "middleware" | "uniqueId" | "passes" | "message" | "validate"
        ) || name.starts_with("scope") && name.len() > 5 || name.len() > 12 && (name.starts_with("get") || name.starts_with("set")) && name.ends_with("Attribute")) => Some("called by its framework"),
        // Livewire: `updatedTotal` once `total` has changed.
        Lang::Php if member && (matches!(name, "mount" | "hydrate" | "dehydrate" | "booted" | "updating" | "updated" | "rendering" | "rendered" | "paginationView")
            || ["updated", "updating", "hydrate", "dehydrate", "mount"].iter().any(|p| name.strip_prefix(p).is_some_and(|r| r.starts_with(char::is_uppercase)))
            || name.starts_with("get") && name.len() > 11 && name.ends_with("Property")) => Some("called by its framework"),
        Lang::Java | Lang::Kotlin if member => jvm::by_name(lang, name),
        Lang::Swift if matches!(name, "init" | "deinit" | "subscript" | "CodingKeys") || !name.starts_with(|c: char| c.is_alphabetic() || c == '_') => LANGUAGE,
        Lang::Swift if member && matches!(
            name,
            "body" | "makeBody" | "encode" | "hash" | "path" | "description" | "debugDescription" | "errorDescription" | "recoverySuggestion" | "failureReason" | "helpAnchor" | "localizedDescription" | "errorCode" | "errorDomain" | "errorUserInfo"
                | "id" | "rawValue" | "allCases" | "makeUIView" | "updateUIView" | "makeNSView" | "updateNSView" | "makeUIViewController" | "updateUIViewController" | "makeNSViewController" | "updateNSViewController" | "makeCoordinator"
                | "dismantleUIView" | "dismantleNSView" | "dismantleUIViewController" | "dismantleNSViewController" | "sizeThatFits" | "placeSubviews" | "makeCache" | "updateCache" | "reduce" | "defaultValue" | "wrappedValue" | "projectedValue" | "callAsFunction" | "dynamicallyCall" | "makeIterator" | "next" | "index" | "startIndex"
                | "endIndex" | "count" | "animatableData" | "perform" | "timeline" | "placeholder" | "snapshot" | "getSnapshot" | "getTimeline" | "recommendations" | "stringValue" | "intValue" | "previews" | "_body" | "main" | "run" | "configuration" | "title"
                | "subtitle" | "parameterSummary" | "displayRepresentation" | "caseDisplayRepresentations" | "typeDisplayRepresentation" | "defaultQuery" | "appShortcuts" | "entities" | "suggestedEntities" | "defaultResult" | "transferRepresentation"
                | "fileWrapper" | "validate" | "commands" | "application" | "applicationDidFinishLaunching" | "scene" | "userNotificationCenter" | "photoLibraryDidChange" | "observeValue" | "copy" | "isEqual" | "supportsSecureCoding" | "customMirror"
                | "playgroundDescription" | "liveValue" | "testValue" | "previewValue" | "schema" | "models" | "stages" | "advanced" | "distance" | "formIndex" | "requestDisposition" | "elementsEqual" | "insert" | "contains" | "remove" | "formUnion"
        ) || member && name.starts_with("build") => Some("asked for by a usual protocol"),
        _ => None,
    }
}

/// The word a method is named for: `onCheckout`, `handleCheckout`, `checkout_handler`.
/// Six letters at least, or the word is written everywhere.
pub fn handler_word(name: &str) -> Option<&str> {
    let word = name.strip_suffix("_handler").filter(|w| !w.is_empty()).or_else(|| {
        ["handle", "Handle", "on", "On"].iter().find_map(|p| name.strip_prefix(p).filter(|r| r.starts_with(|c: char| c.is_uppercase() || c == '_')))
    })?;
    let word = word.trim_start_matches('_');
    (word.starts_with(|c: char| c.is_alphabetic()) && word.chars().filter(|c| c.is_alphabetic()).count() >= 6).then_some(word)
}

/// What makes the values of an enumeration of Rust from a text or a number.
pub fn variants(marks: &str) -> Option<&'static str> {
    ["Deserialize", "EnumString", "ValueEnum", "FromPrimitive", "FromRepr", "EnumIter", "sqlx::Type", "DbEnum", "Subcommand", "DeriveActiveEnum", "Display", "TryFromPrimitive", "Arbitrary", "FromForm", "Enum"].into_iter().find(|m| text::words(marks).any(|(_, w)| w == m.rsplit(':').next().unwrap_or(m)))
}

/// Keeps what it is given, to call it later.
pub fn keeps(callee: &str) -> bool {
    ["register", "add", "attach", "install", "subscribe", "serve", "run", "mount", "use", "set", "start", "listen", "schedule", "observe", "append"].iter().any(|v| callee.strip_prefix(v).is_some_and(|r| !r.starts_with(char::is_lowercase)))
}

/// Asks something of a class without keeping it.
pub fn asks_only(callee: &str) -> bool {
    matches!(callee, "isinstance" | "issubclass" | "cast" | "query" | "select" | "get" | "delete" | "insert" | "update" | "exists" | "count" | "filter" | "where" | "join" | "memo" | "forwardRef" | "createElement" | "expect")
}

/// What Harmony looks for, by name, in a class that changes a game.
pub fn patches(name: &str) -> bool {
    matches!(name, "Prefix" | "Postfix" | "Transpiler" | "Finalizer" | "TargetMethod" | "TargetMethods" | "Prepare" | "Cleanup")
}

/// Keeps or shows what it is given, and calls nothing of it.
pub fn holds(callee: &str) -> bool {
    asks_only(callee) || matches!(callee, "append" | "push" | "add" | "set" | "put" | "extend" | "unshift" | "setdefault" | "pop" | "index" | "remove" | "has" | "concat" | "log" | "print" | "info" | "warn" | "warning" | "error" | "debug" | "format" | "resolve" | "reject" | "dumps" | "stringify" | "send" | "emit")
}

/// The macro, among the words before a function of C, that gives it to someone:
/// `HOOK("update")`, `PLUGIN_EXPORT`. Those that only tell the compiler how to
/// read it do not count.
pub fn registers(before: &str) -> Option<&str> {
    let gives = ["EXPORT", "HOOK", "CALLBACK", "ENTRY", "HANDLER", "REGISTER", "VISIBLE", "PUBLIC", "SLOT", "COMMAND"];
    let tells = ["PRINTF", "FORMAT", "ATTR", "NONNULL", "ALLOC", "DEPRECATED", "UNUSED", "INLINE", "NORETURN", "CONST", "PURE", "LIKELY", "WARN", "SENTINEL", "ALIGN", "STATIC", "GUARDED", "REQUIRES", "EXCLUDES", "ACQUIRE", "RELEASE", "NOEXCEPT", "TARGET", "GCC", "GNUC"];
    text::words(before).find(|(at, w)| {
        let loud = w.len() > 2 && !w.contains(|c: char| c.is_lowercase()) && w.contains(|c: char| c.is_uppercase());
        loud && !tells.iter().any(|t| w.contains(t)) && (gives.iter().any(|g| w.contains(g)) || before[at + w.len()..].trim_start().starts_with('('))
    }).map(|(_, w)| w)
}

fn snake(name: &str) -> String {
    name.char_indices().flat_map(|(i, c)| (c.is_uppercase() && i > 0).then_some('_').into_iter().chain(c.to_lowercase())).collect()
}

/// Other names by which a method is reached: `getLimit()` by `->limit`,
/// `get_total()` by a field called `total`.
pub fn reached_as(lang: Lang, name: &str) -> Vec<String> {
    let rest = match lang {
        // `gomobile bind`: Kotlin and Swift write `Total()` as `total()`.
        Lang::Go => return name.chars().next().filter(|c| c.is_ascii_uppercase()).map(|c| format!("{}{}", c.to_ascii_lowercase(), &name[1..])).into_iter().collect(),
        // `cart.total` in a page, in Kotlin or in Groovy.
        Lang::Java => ["get", "set", "is"].iter().find_map(|p| name.strip_prefix(p)).filter(|r| r.starts_with(|c: char| c.is_ascii_uppercase())),
        Lang::Php => ["get", "set", "is", "has"].iter().find_map(|p| name.strip_prefix(p)).filter(|r| r.starts_with(char::is_uppercase)),
        // `has_one :notice_maker` makes a `NoticeMaker`.
        Lang::Ruby if name.starts_with(char::is_uppercase) => {
            let snake = snake(name);
            let many = if let Some(stem) = snake.strip_suffix('y') { format!("{stem}ies") } else if snake.ends_with(['s', 'x', 'h']) { format!("{snake}es") } else { format!("{snake}s") };
            return vec![snake, many];
        }
        Lang::Python => ["get_", "validate_", "clean_", "resolve_", "do_"].iter().find_map(|p| name.strip_prefix(p)),
        _ => None,
    };
    let Some(rest) = rest else { return Vec::new() };
    let rest = rest.strip_suffix("Attribute").filter(|r| !r.is_empty()).unwrap_or(rest);
    let mut lower = rest[..1].to_ascii_lowercase();
    lower.push_str(rest.get(1..).unwrap_or(""));
    let snake = snake(rest);
    let mut out = vec![lower];
    if snake != out[0] {
        out.push(snake);
    }
    out
}

/// Goes through the classes that exist to find those of a kind.
pub fn scans(lang: Lang, source: &str) -> bool {
    let marks: &[&str] = match lang {
        Lang::CSharp => &[".GetTypes()", "GetExportedTypes", ".DefinedTypes", "ExportedTypes", "Activator.CreateInstance", "Type.GetType(", "AddClasses(", "RegisterAssemblyTypes", "TypeCache."],
        Lang::Python => &["__subclasses__", "__init_subclass__", "iter_modules(", "walk_packages(", "getmembers(", "import_module("],
        Lang::Ruby => &[".descendants", ".subclasses", "def self.inherited", "constantize", "const_get("],
        Lang::Php => &["new $", "get_declared_classes", "is_subclass_of", "app($", "->make($", "resolve($"],
        Lang::Java | Lang::Kotlin => &jvm::SCANS,
        Lang::Swift => &["objc_getClassList", "objc_copyClassList"],
        Lang::C | Lang::Cpp => &["dlsym(", "g_module_symbol(", "GetProcAddress("],
        _ => &[],
    };
    marks.iter().any(|m| source.contains(m))
}

/// Namespaces of libraries that take functions of the program.
pub fn library_space(name: &str) -> bool {
    matches!(name.split(['.', ':']).next().unwrap_or(name), "std" | "boost" | "fmt" | "testing" | "Catch" | "doctest" | "nlohmann" | "absl" | "Eigen" | "ranges" | "QTest" | "sf" | "YAML" | "cereal" | "magic_enum")
}

/// `class Net::HTTP`: a class of a library, opened again.
pub fn reopened(head: &str) -> bool {
    let name = head.trim_start().strip_prefix("class ").or(head.trim_start().strip_prefix("module ")).unwrap_or("").trim_start();
    let first = name.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("");
    if name.starts_with("::") || matches!(first, "String" | "Array" | "Hash" | "Integer" | "Float" | "Numeric" | "Object" | "Kernel" | "Symbol" | "NilClass" | "Time" | "Date" | "DateTime" | "Regexp" | "MatchData" | "Range" | "Struct" | "Proc" | "Module" | "Enumerable") {
        return true;
    }
    name.split_once("::").is_some_and(|(first, _)| matches!(first, "Net" | "ActiveRecord" | "ActiveSupport" | "ActionView" | "ActionController" | "ActionDispatch" | "ActionMailer" | "ActiveJob" | "ActiveModel" | "Rack" | "Rails" | "Sidekiq" | "Devise" | "OpenSSL"))
}

/// Modules of Ruby and Rails that call nothing of the class that takes them,
/// or only names that are known.
pub fn plain_mixin(name: &str) -> bool {
    let name = name.trim_start_matches("::");
    matches!(name, "Comparable" | "Enumerable" | "Singleton" | "Kernel" | "FileUtils" | "Sidekiq::Worker" | "Sidekiq::Job" | "GlobalID::Identification" | "Forwardable" | "ERB::Util")
        || ["Rails.", "ActionView::", "ActiveModel::", "ActiveSupport::", "ActiveRecord::", "ActionController::", "ActionDispatch::", "AbstractController::"].iter().any(|p| name.starts_with(p))
}

/// Modules that come with Go, as the tree writes them: `encoding.json`.
pub fn go_standard(module: &str) -> bool {
    let mut parts = module.split('.');
    let first = parts.next().unwrap_or("");
    let second = parts.next().unwrap_or("");
    matches!(
        first,
        "archive" | "bufio" | "bytes" | "cmp" | "compress" | "container" | "context" | "crypto" | "database" | "debug" | "embed" | "encoding" | "errors" | "expvar" | "flag" | "fmt" | "hash" | "html" | "image" | "index" | "io"
            | "iter" | "log" | "maps" | "math" | "mime" | "net" | "os" | "path" | "plugin" | "reflect" | "regexp" | "runtime" | "slices" | "sort" | "strconv" | "strings" | "sync" | "syscall" | "testing" | "text" | "time" | "unicode" | "unsafe"
    ) || first == "go" && matches!(second, "ast" | "build" | "constant" | "doc" | "format" | "importer" | "parser" | "printer" | "scanner" | "token" | "types" | "version")
}

/// Finds something by a name given as text.
pub fn looks_up(lang: Lang, callee: &str) -> bool {
    match lang {
        Lang::Python => matches!(callee, "getattr" | "hasattr" | "setattr" | "attrgetter" | "methodcaller"),
        Lang::Ruby => matches!(callee, "send" | "public_send" | "__send__" | "method" | "try" | "public_method" | "respond_to?"),
        Lang::Php => matches!(callee, "call_user_func" | "call_user_func_array" | "method_exists" | "is_callable"),
        Lang::CSharp => matches!(callee, "GetMethod" | "GetMethods" | "GetProperty" | "GetProperties" | "GetField" | "GetFields"),
        _ => false,
    }
}

/// What makes the value of a constant: `new Phaser.Game`, `app.listen`.
pub fn maker(written: &str) -> &str {
    let value = written.split_once('=').map_or("", |v| v.1.trim_start());
    let end = value.find(|c: char| !text::is_word(c) && !matches!(c, '.' | ' ' | '$')).unwrap_or(value.len());
    value[..end].trim_end()
}

/// Does this call start something, or only make a value?
pub fn starts(maker: &str) -> bool {
    let bare = maker.strip_prefix("await ").unwrap_or(maker);
    let last = bare.rsplit(['.', ' ']).next().unwrap_or("");
    let verb = last[..last.find(|c: char| c.is_uppercase() || c == '_').filter(|at| *at > 0).unwrap_or(last.len())].to_ascii_lowercase();
    bare.starts_with("new ")
        || matches!(
            verb.as_str(),
            "listen" | "start" | "run" | "serve" | "launch" | "boot" | "bootstrap" | "init" | "initialize" | "setup" | "install" | "register" | "subscribe" | "mount" | "render" | "hydrate" | "connect" | "attach" | "watch" | "observe" | "schedule" | "spawn"
                | "hook" | "patch" | "on" | "add" | "bind" | "load" | "enable" | "activate"
        )
        || last == "setInterval" || last == "setTimeout"
}

/// Calls whose only result is their value.
pub fn pure(callee: &str) -> bool {
    matches!(
        callee,
        "compile" | "set" | "frozenset" | "dict" | "list" | "tuple" | "Path" | "getLogger" | "namedtuple" | "TypeVar" | "freeze" | "Set" | "Map" | "WeakMap" | "RegExp" | "Symbol" | "join" | "keys" | "values"
            | "entries" | "fromEntries" | "createContext" | "memo" | "forwardRef" | "assign" | "map" | "filter" | "split" | "from" | "of" | "Date" | "Number" | "String" | "parseInt" | "object" | "array" | "string" | "number"
            | "int" | "str" | "float" | "range" | "sorted" | "max" | "min" | "round" | "Decimal" | "timedelta" | "dirname" | "resolve" | "abspath" | "freeze!" | "new" | "format" | "len" | "sum" | "lazy" | "styled" | "dedent" | "Errorf" | "New"
            | "create" | "enum" | "union" | "MappingProxyType" | "MustCompile" | "Color" | "sizeof" | "fromFile" | "fileURLToPath" | "basename"
    )
}

/// The same, with what only the applications of one language extend: a
/// manifest, a page or the code names such a class, nothing else finds it.
pub fn plain_for(lang: Lang, base: &str) -> bool {
    // An `Enum` or a `Component` of a gem does call its own.
    if lang == Lang::Ruby {
        return matches!(base, "Object" | "BasicObject" | "Struct" | "Hash" | "Array" | "Set") || base.ends_with("Error") || base.ends_with("Exception");
    }
    plain_base(base) || match lang {
        Lang::Java | Lang::Kotlin => jvm::plain(base),
        Lang::Swift => {
            matches!(
                base,
                "View" | "Codable" | "Decodable" | "Encodable" | "Identifiable" | "Hashable" | "Equatable" | "Sendable" | "ObservableObject" | "NSObject" | "CaseIterable" | "String" | "Int" | "Int8" | "Int16" | "Int32" | "Int64" | "UInt" | "UInt8" | "UInt16"
                    | "UInt32" | "UInt64" | "Double" | "Float" | "Character" | "RawRepresentable" | "OptionSet" | "ViewModifier" | "Shape" | "InsettableShape" | "ButtonStyle" | "PrimitiveButtonStyle" | "ToggleStyle" | "LabelStyle" | "TextFieldStyle" | "ProgressViewStyle"
                    | "GroupBoxStyle" | "CustomStringConvertible" | "CustomDebugStringConvertible" | "UIView" | "UIViewController" | "UITableViewCell" | "UICollectionViewCell" | "UITableViewController" | "UINavigationController" | "UITabBarController" | "UIControl"
                    | "UIButton" | "UILabel" | "UIImageView" | "UITextField" | "UITextView" | "UIScrollView" | "UIStackView" | "UIWindow" | "NSView" | "NSViewController" | "NSWindowController" | "NSWindow" | "NSPanel" | "NSTextView" | "NSTextField" | "NSButton"
                    | "UIViewRepresentable" | "UIViewControllerRepresentable" | "NSViewRepresentable" | "NSViewControllerRepresentable" | "PreferenceKey" | "EnvironmentKey" | "LocalizedError" | "CodingKey" | "AnyObject" | "Actor" | "Operation" | "CALayer" | "NSCache"
                    | "Sequence" | "IteratorProtocol" | "Collection" | "ExpressibleByStringLiteral" | "ParseableFormatStyle" | "FormatStyle" | "Layout" | "ToolbarContent" | "AnimatableModifier" | "Animatable" | "DynamicProperty" | "Formatter" | "UIBezierPath"
            )
        }
        _ => false,
    }
}

/// What a usual protocol of Swift asks for, or lets a type answer: it has an answer of its own when the type gives none.
pub fn asked_by(base: &str, name: &str) -> bool {
    match base {
        "Layout" => matches!(name, "explicitAlignment" | "spacing" | "layoutProperties"),
        "Shape" | "InsettableShape" => matches!(name, "inset" | "role" | "layoutDirectionBehavior"),
        "UIViewRepresentable" | "UIViewControllerRepresentable" | "NSViewRepresentable" | "NSViewControllerRepresentable" => name == "_overrideSizeThatFits",
        "DynamicProperty" => name == "update",
        "ObservableObject" => name == "objectWillChange",
        "Actor" => name == "unownedExecutor",
        "Hashable" => name == "hashValue",
        "FormatStyle" | "ParseableFormatStyle" => matches!(name, "format" | "locale" | "attributed" | "parseStrategy"),
        "Sequence" | "Collection" => matches!(name, "underestimatedCount" | "withContiguousStorageIfAvailable" | "indices" | "isEmpty" | "first"),
        "OptionSet" => matches!(name, "union" | "intersection" | "symmetricDifference" | "formIntersection" | "formSymmetricDifference" | "update" | "subtract" | "subtracting" | "isSubset" | "isSuperset" | "isDisjoint" | "isEmpty"),
        _ => false,
    }
}

/// Is this plain base the one that everybody knows by this name?
pub fn at_home(base: &str, module: &str) -> bool {
    let homes: &[&str] = match base {
        "Protocol" | "Generic" | "NamedTuple" | "TypedDict" => &["typing", "typing_extensions"],
        "Component" | "PureComponent" => &["react", "preact", "inferno", "React"],
        "EventEmitter" => &["events", "node:events", "eventemitter3", "tiny-emitter"],
        "Thread" => &["threading"],
        _ => return true,
    };
    homes.iter().any(|h| module.trim_start_matches("::") == *h || module.starts_with(&format!("{h}/")))
}

/// Bases whose subclasses nobody goes looking for.
pub fn plain_base(base: &str) -> bool {
    matches!(
        base,
        "object" | "Object" | "ABC" | "Enum" | "IntEnum" | "StrEnum" | "Flag" | "Protocol" | "NamedTuple" | "TypedDict" | "Generic" | "BaseModel" | "dict" | "list" | "str" | "int" | "tuple" | "set" | "Thread" | "Struct"
            | "EventEmitter" | "Component" | "PureComponent" | "Array" | "Map" | "Set" | "Event" | "IDisposable" | "IAsyncDisposable" | "IEquatable" | "IComparable" | "Attribute" | "JsonSerializable" | "Countable"
            | "Comparable" | "Enumerable" | "Record" | "Partial" | "Omit" | "Pick" | "Readonly" | "deque" | "OrderedDict" | "defaultdict" | "UserDict"
    ) || base.ends_with("Exception") || base.ends_with("Error") || base.ends_with("Warning") || base.starts_with("HTML") && base.ends_with("Attributes") || base.ends_with("Props") || base.ends_with("PropsWithoutRef")
}

/// Does this foreign base leave the method alone? True for the usual models,
/// whose methods are those of the application, a known list apart.
pub fn known_base(lang: Lang, base: &str, name: &str, path: &str) -> bool {
    let calls: &[&str] = match (lang, base) {
        (Lang::Ruby, "Base") if path.contains("models/") => &["find_first_by_auth_conditions", "find_for_authentication", "find_for_database_authentication", "active_for_authentication?", "inactive_message", "send_devise_notification", "password_required?", "email_required?", "to_param", "as_json", "serializable_hash", "readonly?", "destroy", "save", "save!", "reload", "attributes", "cache_key", "touch", "new_record?"],
        (Lang::Python, "Model") => &["save", "delete", "clean", "full_clean", "get_absolute_url", "natural_key", "clean_fields", "validate_unique", "refresh_from_db", "forward"],
        (Lang::Php, "Model" | "Pivot") => &["newCollection", "newEloquentBuilder", "getRouteKeyName", "getRouteKey", "resolveRouteBinding", "getTable", "getKeyName", "casts", "booted", "booting", "toSearchableArray", "newFactory", "prunable", "getMorphClass", "save", "delete"],
        _ => return false,
    };
    !calls.contains(&name) && !name.starts_with("clean_")
}

/// A Python file that holds nothing but assignments of names: a tool may execute it and read those names.
pub fn executed(facts: &read::Facts) -> bool {
    facts.lang == Some(Lang::Python) && !facts.test && facts.only_names && !facts.decls.is_empty()
        && facts.decls.iter().all(|d| d.parent == read::NONE && d.kind == "constant")
}

/// Files that a tool opens by their name or their place: everything they offer is used.
pub fn by_place(path: &str, lang: Lang) -> Option<&'static str> {
    let name = text::file_name(path);
    let stem = text::stem(path);
    let folders: Vec<&str> = text::folder(path).split('/').collect();
    let within = |names: &[&str]| folders.iter().any(|f| names.contains(f));
    if name.contains(".config.") || name.starts_with('.') || within(&[".github", ".storybook", ".husky", "scripts-hooks"]) {
        return Some("settings of a tool");
    }
    if within(&["migrations", "migrate", "alembic", "seeders", "seeds", "seed", "factories"]) || path.contains("db/migrate") {
        return Some("run by the migrations");
    }
    match lang {
        Lang::Python => {
            if within(&["management"]) && within(&["commands"]) || matches!(name, "admin.py" | "apps.py" | "urls.py" | "wsgi.py" | "asgi.py" | "manage.py" | "setup.py" | "conf.py" | "noxfile.py" | "fabfile.py" | "tasks.py" | "gunicorn.conf.py" | "gunicorn_conf.py" | "hubconf.py" | "sitecustomize.py" | "conftest.py")
                || stem.starts_with("settings") || within(&["settings"])
            {
                return Some("read by its framework");
            }
        }
        Lang::JavaScript | Lang::TypeScript => {
            let routed = within(&["app", "pages", "routes", "api"]);
            let special = matches!(
                stem,
                "page" | "layout" | "route" | "loading" | "error" | "not-found" | "template" | "default" | "global-error" | "sitemap" | "robots" | "manifest" | "opengraph-image" | "icon" | "apple-icon" | "middleware" | "proxy" | "instrumentation"
                    | "instrumentation-client" | "root" | "entry" | "forbidden" | "unauthorized" | "twitter-image" | "mdx-components" | "_app" | "_document" | "_layout" | "_error" | "+page" | "+layout" | "+server" | "+error" | "hooks"
            );
            if special && (routed || matches!(stem, "middleware" | "proxy" | "instrumentation" | "instrumentation-client" | "hooks" | "mdx-components")) || name.starts_with('+') {
                return Some("opened by the router");
            }
            // `pages/` is a router for some, a plain folder for others: see `Project::routed`.
            if matches!(stem, "sw" | "service-worker" | "serviceWorker" | "gulpfile" | "Gruntfile" | "webpack" | "setupTests" | "setupProxy" | "preload" | "vite-env") || within(&["composables", "netlify", "functions", "edge-functions", "plasmoid"]) {
                return Some("opened by its tool");
            }
        }
        Lang::Ruby => {
            if within(&["controllers", "mailers", "channels", "initializers", "previews", "components", "policies", "serializers", "generators", "dashboards", "tasks"]) || within(&["config"]) || matches!(name, "Rakefile" | "Gemfile") || name.ends_with(".rake") {
                return Some("called by the framework");
            }
        }
        Lang::Php => {
            if within(&["Controllers", "Providers", "Middleware", "Policies", "Listeners", "Observers", "Console", "Requests", "Notifications", "Mail", "Rules", "Exceptions", "config", "routes", "database", "Casts", "Livewire", "Filament", "Subscribers", "EventSubscriber", "Command", "Controller", "Repository"]) {
                return Some("called by the framework");
            }
        }
        Lang::CSharp => {
            if within(&["Controllers", "Migrations", "Hubs", "Pages"]) || name.ends_with(".Designer.cs") || name == "Startup.cs" {
                return Some("called by the framework");
            }
        }
        Lang::Java | Lang::Kotlin => return jvm::by_place(path),
        Lang::Swift if name == "Package.swift" || folders.iter().any(|f| f.ends_with(".playground") || f.ends_with(".swiftpm")) || within(&["fastlane", "Tuist", "ProjectDescriptionHelpers"]) => return Some("read by its tool"),
        _ => {}
    }
    None
}

/// The words before a name in C++ say a class of the project, made without a
/// value: `static BlitterFactory`, not `static int`, `extern Thing` nor `Thing *`.
pub fn makes(led: &str) -> bool {
    let plain = |w: &str| w.starts_with(char::is_uppercase) && w.contains(char::is_lowercase);
    !led.contains(['*', '&']) && !led.contains("extern") && led.split_whitespace().next_back().is_some_and(|w| plain(w.split('<').next().unwrap_or(w).rsplit("::").next().unwrap_or(w)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frameworks_call_by_name_or_place() {
        assert!(by_place("app/blog/page.tsx", Lang::TypeScript).is_some());
        assert!(by_place("src/components/page.tsx", Lang::TypeScript).is_none());
        assert!(by_place("shop/management/commands/clean.py", Lang::Python).is_some());
        assert!(by_place("src/load.py", Lang::Python).is_none());
        assert!(passive(Lang::Python, "functools.wraps") && !passive(Lang::Python, "app.route"));
        assert!(by_name(Lang::Php, "scopeActive", "function", true).is_some());
        assert!(by_name(Lang::CSharp, "Current", "function", true).is_some() && by_name(Lang::CSharp, "LostOne", "function", true).is_none());
        assert!(by_name(Lang::Go, "Write", "function", true).is_some() && by_name(Lang::Go, "Write", "function", false).is_none());
    }
}
