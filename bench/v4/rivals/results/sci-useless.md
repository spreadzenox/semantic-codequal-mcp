
| Chance announced | read | worth merging | same text | false |
|---|---|---|---|---|
| 0.5–0.6 | 3 | 0 (0%) | 3 | 0 |
| 0.6–0.7 | 5 | 0 (0%) | 5 | 0 |
| 0.7–0.8 | 10 | 3 (30%) | 7 | 0 |
| 0.8–0.9 | 17 | 5 (29%) | 12 | 0 |
| 0.9–1.0 | 76 | 39 (51%) | 36 | 1 |

| Kind | read | worth merging | same text | false |
|---|---|---|---|---|
| exact | 21 | 7 (33%) | 14 | 0 |
| file | 1 | 0 (0%) | 1 | 0 |
| gapped | 16 | 8 (50%) | 8 | 0 |
| region | 27 | 18 (67%) | 8 | 1 |
| renamed | 25 | 5 (20%) | 20 | 0 |
| shape | 21 | 9 (43%) | 12 | 0 |

| Lines of a place | read | worth merging | same text | false |
|---|---|---|---|---|
| a 1–5 | 17 | 4 (24%) | 13 | 0 |
| b 6–10 | 51 | 18 (35%) | 33 | 0 |
| c 11–20 | 26 | 14 (54%) | 11 | 1 |
| d 21 and more | 17 | 11 (65%) | 6 | 0 |

| Place in the report | read | worth merging | same text | false |
|---|---|---|---|---|
| a first 5 | 49 | 29 (59%) | 20 | 0 |
| b 6–20 | 42 | 13 (31%) | 28 | 1 |
| c after 20 | 20 | 5 (25%) | 15 | 0 |

mean chance 0.906 share worth merging 0.423

## Announced, and not worth merging

- same, shape 0.85, 7 lines, c__kovidgoyal__html5-parser: `gumbo/tokenizer.c:958` = `gumbo/tokenizer.c:989`: Two-line tokenizer state handlers imposed by the dispatch table
- same, gapped 0.68, 14 lines, c__kovidgoyal__html5-parser: `gumbo/tokenizer.c:1229` = `gumbo/tokenizer.c:1475`: spec-mirroring tokenizer states kept one function per state
- same, shape 0.87, 6 lines, cpp__ChampSim__ChampSim: `src/cache.cc:696` = `src/cache.cc:730`: One-line collecting accessors with different members
- same, shape 0.83, 10 lines, cpp__ChampSim__ChampSim: `inc/cache.h:427` = `inc/ooo_cpu.h:258`: Template dispatch glue for different module kinds
- same, exact 0.97, 6 lines, cpp__ChampSim__ChampSim: `inc/event_counter.h:23` = `inc/event_counter.h:30`: Const and non-const overloads forced by the language
- same, gapped 0.79, 8 lines, cpp__ChampSim__ChampSim: `src/dram_controller.cc:576` = `src/dram_controller.cc:584`: Short sibling accessors over a shared swizzle helper
- same, renamed 0.5, 13 lines, cpp__GothenburgBitFactory__taskwarrior: `src/commands/CmdNews.cpp:508` = `src/commands/CmdNews.cpp:536`: release news data entries
- same, region 1.0, 6 lines, cpp__GothenburgBitFactory__taskwarrior: `src/Variant.cpp:342` = `src/Variant.cpp:638`: short operand copy and dequote preamble in operators
- same, renamed 0.89, 6 lines, csharp__HMBSbige__NatTypeTester: `src/STUN/Proxy/NoneUdpProxy.cs:30` = `src/STUN/Proxy/Socks5UdpProxy.cs:59`: Tiny interface dispose methods
- same, exact 0.98, 9 lines, csharp__KirillOsenkov__XmlParser: `src/Microsoft.Language.Xml/Syntax/SyntaxNode.Enumerators.cs:246` = `src/Microsoft.Language.Xml/Syntax/SyntaxNode.Enumerators.cs:352`: short method in separate enumerator structs, no inheritance possible
- same, shape 0.89, 14 lines, csharp__KirillOsenkov__XmlParser: `src/Microsoft.Language.Xml/Scanner.cs:1821` = `src/Microsoft.Language.Xml/Scanner.cs:1872`: Tiny wrappers around different parsers and integer widths
- same, renamed 0.98, 33 lines, csharp__KirillOsenkov__XmlParser: `src/Microsoft.Language.Xml/Utilities/StringTable.cs:110` = `src/Microsoft.Language.Xml/Utilities/StringTable.cs:144`: Performance-minded overloads for char array and string
- same, renamed 0.97, 9 lines, csharp__KirillOsenkov__XmlParser: `src/Microsoft.Language.Xml/XmlExtensions.cs:29` = `src/Microsoft.Language.Xml/XmlExtensions.cs:49`: Short fluent overloads for two types without common interface
- same, region 1.0, 7 lines, go__dundee__gdu: `pkg/device/dev_bsd.go:38` = `pkg/device/dev_freebsd_darwin_other.go:41`: tiny platform-specific build variants
- same, renamed 0.97, 4 lines, go__dundee__gdu: `pkg/analyze/dir.go:318` = `pkg/analyze/stored.go:295`: Two-line method imposed on two types
- same, renamed 0.7, 11 lines, go__dundee__gdu: `internal/tui/delete_action.go:12` = `internal/tui/delete_action.go:24`: Label mapping tables
- same, exact 0.78, 3 lines, go__dundee__gdu: `internal/testdev/dev.go:11` = `internal/testdev/dev.go:16`: One-line mock accessors
- same, gapped 0.61, 20 lines, go__maruel__panicparse: `cmd/panic/main.go:198` = `cmd/panic/main.go:280`: deliberately separate crash samples producing distinct stack traces
- same, exact 0.98, 9 lines, go__maruel__panicparse: `cmd/panicweb/internal/internal.go:40` = `cmd/panicweb/internal/internal.go:51`: Identical test handlers kept apart on purpose for distinct stack traces
- same, renamed 0.77, 5 lines, javascript__BrowserSync__browser-sync: `packages/browser-sync/lib/server/utils.js:40` = `packages/browser-sync/lib/server/utils.js:46`: One-line file readers
- same, exact 0.97, 10 lines, javascript__BrowserSync__browser-sync: `packages/browser-sync/lib/lodash.custom.js:1111` = `packages/browser-sync/lib/lodash.custom.js:1228`: Vendored lodash build constructors
- same, exact 0.93, 10 lines, javascript__i18next__react-i18next: `react-i18next.js:478` = `src/TransWithoutContext.js:33`: Built bundle versus its source
- same, gapped 0.88, 69 lines, javascript__i18next__react-i18next: `react-i18next.js:501` = `src/TransWithoutContext.js:66`: Built bundle against its own source
- same, shape 0.96, 21 lines, javascript__i18next__react-i18next: `react-i18next.js:1117` = `src/useTranslation.js:233`: built bundle versus its source
- same, region 1.0, 18 lines, javascript__i18next__react-i18next: `react-i18next.js:1066` = `src/useTranslation.js:161`: Built bundle versus its source
- same, renamed 0.97, 15 lines, php__Ocramius__ProxyManager: `src/ProxyManager/Factory/AccessInterceptorScopeLocalizerFactory.php:63` = `src/ProxyManager/Factory/AccessInterceptorValueHolderFactory.php:65`: Two-call factory methods with different return types
- same, gapped 0.91, 36 lines, php__Ocramius__ProxyManager: `src/ProxyManager/ProxyGenerator/AccessInterceptorValueHolder/MethodGenerator/MagicGet.php:27` = `src/ProxyManager/ProxyGenerator/AccessInterceptorValueHolder/MethodGenerator/MagicSet.php:27`: glue over already shared helpers, operation, arguments and assignment code differ
- same, gapped 0.74, 33 lines, php__Ocramius__ProxyManager: `src/ProxyManager/ProxyGenerator/LazyLoadingGhost/MethodGenerator/MagicIsset.php:86` = `src/ProxyManager/ProxyGenerator/LazyLoadingGhost/MethodGenerator/MagicSet.php:86`: glue over already shared helpers, template placeholders and arguments differ
- same, renamed 0.96, 6 lines, php__webonyx__graphql-php: `src/Executor/Promise/Adapter/ReactPromiseAdapter.php:40` = `src/Executor/Promise/Adapter/SyncPromiseAdapter.php:45`: Interface-imposed adapter method with two lines
- same, exact 0.96, 9 lines, php__webonyx__graphql-php: `src/Type/Definition/EnumType.php:73` = `src/Type/Definition/InterfaceType.php:49`: Constructors that only store configuration
- same, region 1.0, 8 lines, php__webonyx__graphql-php: `src/Type/Definition/QueryPlan.php:208` = `src/Type/Definition/ResolveInfo.php:590`: Short fragment lookup inside different traversals
- same, shape 0.92, 9 lines, php__webonyx__graphql-php: `src/Type/Definition/InterfaceType.php:64` = `src/Type/Definition/ObjectType.php:114`: Tiny type assertions per class with own message
- same, shape 0.64, 5 lines, python__ChiefGyk3D__Clouds-Against-Humanity: `labs/email-security/local/mailauth.py:122` = `labs/email-security/local/mailauth.py:128`: Tiny counters with different limit and message
- same, renamed 0.91, 2 lines, python__Huanshere__VideoLingo: `core/translate_lines.py:30` = `core/translate_lines.py:32`: one-line wrappers with a different key
- same, renamed 0.81, 3 lines, ruby__binarylogic__authlogic: `lib/authlogic/acts_as_authentic/logged_in_status.rb:24` = `lib/authlogic/acts_as_authentic/perishable_token.rb:31`: One-line configuration accessors
- same, exact 0.97, 6 lines, ruby__binarylogic__authlogic: `lib/authlogic/acts_as_authentic/logged_in_status.rb:11` = `lib/authlogic/acts_as_authentic/perishable_token.rb:16`: module inclusion hook imposed by the framework
- same, file 1.0, 10 lines, ruby__binarylogic__authlogic: `gemfiles/rails_7.2.rb:1` = `gemfiles/rails_8.1.rb:1`: per-version dependency lists
- same, renamed 0.96, 4 lines, ruby__rubygems__rubygems.org: `app/controllers/api/v1/activities_controller.rb:27` = `app/controllers/api/v1/versions_controller.rb:38`: tiny framework respond_to glue
- same, shape 0.68, 6 lines, ruby__rubygems__rubygems.org: `app/tasks/maintenance/backfill_user_webauthn_ids_task.rb:28` = `app/tasks/maintenance/revoke_cache_exposed_api_keys_task.rb:32`: Small validations on different attributes of separate one-off tasks
- same, exact 0.98, 7 lines, rust__bensadeh__tailspin: `benches/highlighters.rs:29` = `benches/no_match.rs:20`: Short benchmark declarations in separate suites
- same, renamed 0.83, 11 lines, rust__bensadeh__tailspin: `src/core/span_pipeline/finders/ip_v6.rs:20` = `src/core/span_pipeline/finders/uuid.rs:19`: Constructors compiling a pattern and storing styles
- same, exact 0.98, 7 lines, rust__bensadeh__tailspin: `benches/highlighters.rs:37` = `benches/no_match.rs:28`: Short benchmark declarations in separate suites
- same, shape 0.77, 8 lines, rust__bensadeh__tailspin: `benches/highlighters.rs:20` = `benches/highlighters.rs:69`: Short benchmark declarations with different inputs
- same, exact 0.85, 7 lines, rust__orhun__ratty: `widget/src/lib.rs:27` = `widget/src/lib.rs:48`: enum to string mapping tables
- same, shape 0.97, 8 lines, rust__orhun__ratty: `widget/examples/mobius_chess.rs:39` = `widget/examples/rubiks_cube.rs:38`: Small run glue in separate standalone examples
- same, gapped 0.93, 15 lines, rust__orhun__ratty: `widget/examples/mobius_chess.rs:175` = `widget/examples/rubiks_cube.rs:163`: Standalone examples, short glue around own scene object
- same, region 1.0, 8 lines, typescript__Vanessa219__vditor: `src/ts/util/hasClosest.ts:112` = `src/ts/util/hasClosestByHeadings.ts:3`: Short guard prologue of closest-element helpers
- same, exact 0.95, 5 lines, typescript__paulmillr__chokidar: `src/reconcile.ts:227` = `src/reconcile.ts:1144`: Four-line close-once closure
- same, region 1.0, 12 lines, c__ecewo__ecewo: `src/route-register.c:71` = `src/route-register.c:103`: argument guards with their own messages
- same, region 1.0, 6 lines, c__ecewo__ecewo: `src/route-table.c:250` = `src/route-table.c:297`: Plain field assignments and a counter, little logic
- same, gapped 0.94, 32 lines, cpp__dcleblanc__SafeInt: `safe_math_impl.h:1666` = `safe_math_impl.h:2002`: 32 and 64 bit variants forced by C lacking generics
- same, renamed 0.81, 4 lines, cpp__dcleblanc__SafeInt: `SafeInt.hpp:1165` = `SafeInt.hpp:1195`: one-line range checks with type-specific constants
- same, renamed 0.93, 10 lines, cpp__dcleblanc__SafeInt: `safe_math_impl.h:1708` = `safe_math_impl.h:1791`: trivial per-type division checks in C
- same, renamed 0.88, 8 lines, csharp__SebastianStehle__mjml-net: `Mjml.Net/RenderBuffer.cs:391` = `Mjml.Net/RenderBuffer.cs:400`: tiny flush of two different pending fields
- same, shape 0.91, 12 lines, csharp__SebastianStehle__mjml-net: `Mjml.Net.Benchmark/CiBenchmarks.cs:42` = `Mjml.Net.Benchmark/CiBenchmarks.cs:62`: Benchmark methods, small loop with different options
- false, region 1.0, 11 lines, go__tailscale__gomodfs: `path.go:155` = `tsgo.go:68`: different string formats parsed, only strings.Cut idiom shared
- same, shape 0.52, 6 lines, ruby__Shopify__spoom: `lib/spoom/model/model.rb:271` = `lib/spoom/poset.rb:22`: tiny lookup-or-raise accessors on different classes
- same, renamed 0.63, 5 lines, ruby__Shopify__spoom: `lib/spoom/model/builder.rb:250` = `lib/spoom/sorbet/translate/sorbet_sigs_to_rbs_comments.rb:400`: Three-line take-and-reset accessor in separate classes
- same, region 1.0, 4 lines, rust__mogons__post-quantum-cryptography-rs: `src/cbor/derive/src/lib.rs:161` = `src/cbor/derive/src/lib.rs:457`: Three short partition lines returning several locals
- same, exact 0.98, 6 lines, rust__mogons__post-quantum-cryptography-rs: `src/eddsa/mod.rs:97` = `src/xhpke/mod.rs:154`: Three-line key generation per separate key type
- same, renamed 0.56, 5 lines, typescript__openfoodfacts__openfoodfacts-js: `src/prices.ts:177` = `src/prices.ts:219`: One-line typed API wrappers
- same, exact 0.93, 8 lines, typescript__openfoodfacts__openfoodfacts-js: `src/off-v2.ts:42` = `src/off-v3.ts:200`: Constructors of two API versions storing arguments
- same, renamed 0.78, 6 lines, typescript__openfoodfacts__openfoodfacts-js: `src/prices.ts:149` = `src/prices.ts:352`: One-call typed API wrappers on different endpoints
- same, renamed 0.84, 5 lines, typescript__openfoodfacts__openfoodfacts-js: `src/prices.ts:139` = `src/prices.ts:346`: one-line API endpoint wrappers
