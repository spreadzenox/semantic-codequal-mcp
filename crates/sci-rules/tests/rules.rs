use sci_rules::{facts, find, File, Finding, What};

fn files(list: &[(&str, &str)]) -> Vec<File> {
    list.iter().map(|(path, source)| File { path: (*path).into(), facts: facts(path, source).expect("a known format") }).collect()
}

fn found(list: &[(&str, &str)]) -> Vec<Finding> {
    find(&files(list)).into_iter().filter(|f| f.chance >= 0.5).collect()
}

fn one(list: &[(&str, &str)], what: What) -> Finding {
    let all = found(list);
    assert_eq!(all.iter().map(|f| f.what).collect::<Vec<_>>(), [what], "{all:#?}");
    all.into_iter().next().expect("one")
}

const LABELS_PY: &str = "KINDS = {\n    'send_mail': 'Envoi du courriel',\n    'call_back': 'Rappel du client',\n    'write_quote': 'Devis à écrire',\n    'close_deal': 'Vente conclue',\n}\n";

#[test]
fn one_table_in_two_languages_and_where_it_drifts() {
    let js = "export const KINDS = {\n  send_mail: 'Envoi du courriel',\n  call_back: \"Rappel du client\",\n  write_quote: 'Devis à rédiger',\n  close_deal: 'Vente conclue',\n  ask_review: 'Avis demandé',\n};\n";
    let f = one(&[("app/labels.py", LABELS_PY), ("app/static/labels.js", js)], What::Table);
    assert_eq!(f.places.iter().map(|p| p.lines).collect::<Vec<_>>(), [(1, 6), (1, 7)]);
    assert!(f.drift.iter().any(|d| d.contains("`write_quote` is `Devis à")), "{:?}", f.drift);
    assert!(f.drift.iter().any(|d| d.starts_with("only in app/static/labels.js:1: `ask_review`")), "{:?}", f.drift);
    assert_eq!(f.home.as_deref(), Some("the same value in two languages: change them together"));
}

#[test]
fn constants_in_languages_without_a_shared_build_are_not_imported() {
    let js = "const WAV_RATE = 22050;\nconst WAV_HEADER = 44;\nconst WAV_MAX_S = 10;\nconst NAME_MAX = 32;\n";
    let hpp = "#pragma once\nconstexpr unsigned WAV_RATE = 22050;\nconstexpr unsigned WAV_HEADER = 44;\nconstexpr unsigned WAV_MAX_S = 10;\nconstexpr unsigned NAME_MAX = 32;\n";
    let f = one(&[("data/web/app.js", js), ("include/wav.hpp", hpp)], What::Constant);
    assert_eq!(f.home.as_deref(), Some("the same value in two languages: change them together"), "{f:#?}");
    // One language: importing elsewhere is still the advice.
    let py = "WAV_RATE = 22050\nWAV_HEADER = 44\nWAV_MAX_S = 10\nNAME_MAX = 32\n";
    let f = one(&[("app/constants.py", py), ("app/b.py", py)], What::Constant);
    assert!(f.home.as_deref().is_some_and(|h| h.contains("app/constants.py")), "{f:#?}");
}

#[test]
fn with_inputs_of_two_actions_are_not_one_table() {
    let workflow = "jobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/upload-artifact@v4\n        with:\n          name: my-app\n          path: dist/\n          if-no-files-found: error\n          retention-days: 30\n  release:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/download-artifact@v4\n        with:\n          name: my-app\n          path: dist\n";
    let all = find(&files(&[(".github/workflows/build.yml", workflow)]));
    assert!(all.iter().all(|f| f.what != What::Table), "{all:#?}");
    // The inputs of one action, in two workflows, are still one table.
    let inputs = "jobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: acme/deploy-site@v4\n        with:\n          region-name: europe-west-nine\n          bucket-path: dist/site/assets\n          retention-policy: thirty-days\n          failure-channel: ops-alerts\n          release-track: canary-first\n";
    let all = find(&files(&[(".github/workflows/build.yml", inputs), (".github/workflows/nightly.yml", &inputs.replace("build:", "nightly:"))]));
    assert!(all.iter().any(|f| f.what == What::Table), "{all:#?}");
}

#[test]
fn a_table_is_seen_in_every_language() {
    let others = [
        ("a.ts", "const KINDS: Record<string, string> = { 'send_mail': 'Envoi du courriel', 'call_back': 'Rappel du client', write_quote: `Devis à écrire`, close_deal: 'Vente conclue' } as const;"),
        ("a.js", "function label(k) { switch (k) { case 'send_mail': return 'Envoi du courriel'; case 'call_back': return 'Rappel du client'; case 'write_quote': return 'Devis à écrire'; case 'close_deal': return 'Vente conclue'; } }"),
        ("b.js", "function label(k) {\n  if (k === 'send_mail') return 'Envoi du courriel';\n  if (k === 'call_back') { return 'Rappel du client'; }\n  if (k === 'write_quote') return 'Devis à écrire';\n  if (k === 'close_deal') return 'Vente conclue';\n  return k;\n}"),
        ("a.go", "package a\nvar kinds = map[string]string{\"send_mail\": \"Envoi du courriel\", \"call_back\": \"Rappel du client\", \"write_quote\": \"Devis à écrire\", \"close_deal\": \"Vente conclue\"}"),
        ("a.rs", "const KINDS: &[(&str, &str)] = &[(\"send_mail\", \"Envoi du courriel\"), (\"call_back\", \"Rappel du client\"), (\"write_quote\", \"Devis à écrire\"), (\"close_deal\", \"Vente conclue\")];"),
        ("b.rs", "fn label(k: &str) -> &str { match k { \"send_mail\" => \"Envoi du courriel\", \"call_back\" => \"Rappel du client\", \"write_quote\" => \"Devis à écrire\", \"close_deal\" => \"Vente conclue\", _ => k } }"),
        ("a.rb", "KINDS = { 'send_mail' => 'Envoi du courriel', call_back: 'Rappel du client', write_quote: 'Devis à écrire', close_deal: 'Vente conclue' }.freeze"),
        ("a.php", "<?php\nclass A { const KINDS = ['send_mail' => 'Envoi du courriel', 'call_back' => 'Rappel du client', 'write_quote' => 'Devis à écrire', 'close_deal' => 'Vente conclue']; }"),
        ("a.cs", "class A { static readonly Dictionary<string, string> Kinds = new() { [\"send_mail\"] = \"Envoi du courriel\", [\"call_back\"] = \"Rappel du client\", [\"write_quote\"] = \"Devis à écrire\", [\"close_deal\"] = \"Vente conclue\" }; }"),
        ("a.c", "struct kind { const char *a, *b; };\nstatic const struct kind kinds[] = { {\"send_mail\", \"Envoi du courriel\"}, {\"call_back\", \"Rappel du client\"}, {\"write_quote\", \"Devis à écrire\"}, {\"close_deal\", \"Vente conclue\"} };"),
        ("a.json", "{\"kinds\": {\"send_mail\": \"Envoi du courriel\", \"call_back\": \"Rappel du client\", \"write_quote\": \"Devis à écrire\", \"close_deal\": \"Vente conclue\"}}"),
        ("a.yaml", "kinds:\n  send_mail: Envoi du courriel\n  call_back: 'Rappel du client'\n  write_quote: \"Devis à écrire\"\n  close_deal: Vente conclue\n"),
        ("a.toml", "[kinds]\nsend_mail = \"Envoi du courriel\"\ncall_back = \"Rappel du client\"\nwrite_quote = \"Devis à écrire\"\nclose_deal = \"Vente conclue\"\n"),
    ];
    for other in others {
        let all = found(&[("labels.py", LABELS_PY), other]);
        assert!(all.iter().any(|f| f.what == What::Table && f.places.len() == 2 && f.drift.is_empty()), "{}: {all:#?}", other.0);
    }
}

#[test]
fn a_set_of_states_written_again() {
    let a = "OPEN = frozenset({'DRAFTED', 'QUALIFIED', 'CONTACTED', 'ENGAGED', 'MEETING_SET'})\n";
    let b = "def move(conn, c):\n    if c.state in ('CONTACTED', 'DRAFTED', 'ENGAGED', 'MEETING_SET', 'QUALIFIED'):\n        return conn\n";
    let sql = "def rows(conn):\n    return conn.execute(\"SELECT id FROM contacts WHERE state IN ('DRAFTED','QUALIFIED','CONTACTED','ENGAGED','MEETING_SET')\")\n";
    let f = one(&[("a/states.py", a), ("a/move.py", b), ("a/rows.py", sql)], What::Table);
    assert_eq!(f.places.len(), 3);
    assert!(f.home.as_deref().unwrap_or("").contains("`OPEN` in a/states.py:1"), "{:?}", f.home);
}

#[test]
fn what_everybody_writes_is_not_told() {
    let quiet = [
        ("a.js", "fetch(u, { method: 'POST', headers: { 'Content-Type': 'application/json', Accept: 'application/json' } });\nconst s = { display: 'flex', alignItems: 'center', gap: 8 };\nconst t = d.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' });\nconst r = /\\s+/g;\nconst n = 3600;\nexport const TIMEOUT = 30;\n"),
        ("b.js", "fetch(v, { method: 'POST', headers: { 'Content-Type': 'application/json', Accept: 'application/json' } });\nconst s = { display: 'flex', alignItems: 'center', gap: 8 };\nconst t = d.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' });\nconst r = /\\s+/g;\nconst n = 3600;\nexport const TIMEOUT = 30;\n"),
    ];
    assert!(found(&quiet).is_empty(), "{:#?}", found(&quiet));
    // Tests say again what they expect.
    assert!(found(&[("app/labels.py", LABELS_PY), ("tests/test_labels.py", LABELS_PY)]).is_empty());
}

#[test]
fn patterns_of_one_name_that_disagree() {
    let f = one(
        &[
            ("a/mail.py", "import re\nEMAIL_RE = re.compile(r'^[^@\\s]+@[^@\\s]+\\.[^@\\s]+$')\n"),
            ("a/form.py", "import re\nEMAIL_RE = re.compile(r'^[^@\\s]+@[^@\\s]+\\.[^@\\s]+$')\n"),
            ("a/static/form.js", "const emailRe = /^[\\w.]+@[\\w.]+\\.[a-z]{2,}$/;\n"),
        ],
        What::Pattern,
    );
    assert_eq!((f.places.len(), f.drift.len()), (3, 2), "{f:#?}");
}

#[test]
fn a_setting_read_in_every_module_and_who_already_reads_it() {
    let own = "import os, tomllib\ndef read_instance():\n    return tomllib.loads(open(os.environ['ACME_INSTANCE_FILE']).read())\n";
    let user = "from acme.paths import read_instance\n\ndef start():\n    return read_instance()\n";
    let long = |name: &str| format!("import os, tomllib\ndef {name}(kind):\n    path = os.environ.get('ACME_INSTANCE_FILE', '')\n    if not path:\n        raise ValueError(kind)\n    data = tomllib.loads(open(path).read())\n    return data.get(kind, {{}}).get('{name}')\n");
    let f = one(&[("acme/paths.py", own), ("acme/mail.py", &long("sender")), ("acme/voice.py", &long("number")), ("acme/web.py", &long("route")), ("acme/main.py", user)], What::Resource);
    assert_eq!(f.places.len(), 4);
    assert!(f.home.as_deref().unwrap_or("").starts_with("`read_instance` in acme/paths.py:2 already does it"), "{:?}", f.home);
}

#[test]
fn one_rule_in_sql_and_in_code() {
    let sql = "def urgent(conn, now):\n    soon, later = after(now, minutes=15), after(now, minutes=60)\n    return conn.execute(\"SELECT id FROM tickets WHERE state='WAITING' AND ((type='COUNTER' AND expiry_at<?) OR (type='UPSTREAM_VETO' AND expiry_at<?) OR type='ALERTED')\", (soon, later))\n";
    let code = "def is_urgent(ticket, now):\n    if ticket.state != 'WAITING':\n        return False\n    if ticket.type == 'ALERTED':\n        return True\n    if ticket.type == 'COUNTER':\n        return ticket.expiry_at < after(now, minutes=15)\n    return ticket.type == 'UPSTREAM_VETO' and ticket.expiry_at < after(now, minutes=60)\n";
    let f = one(&[("a/live.py", sql), ("a/tickets.py", code)], What::Rule);
    assert_eq!(f.places.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["urgent", "is_urgent"]);
}

#[test]
fn a_query_asked_twice_in_two_ways() {
    let a = "def sent(conn, day):\n    return conn.execute(\"SELECT COUNT(*) FROM touches WHERE channel='email'\"\n        \" AND status='delivered' AND created_at LIKE ?\", (day,)).fetchone()\n";
    let b = "async function touched(db, channel, day) {\n  return db.get(`SELECT COUNT(*) FROM touches WHERE channel = ${channel} AND status = 'delivered' AND created_at LIKE ${day}`);\n}\n";
    assert_eq!(one(&[("a.py", a), ("b.js", b)], What::Query).places.len(), 2);
}

#[test]
fn a_stored_key_typed_again_or_under_another_name() {
    let one_side = "export const ENTITLEMENT_KEY = 'acme_entitlement_v2';\nexport const read = () => localStorage.getItem(ENTITLEMENT_KEY);\n";
    let other = "const STORAGE_NAME = 'acme_entitlement_v2';\nexport function clear() { localStorage.removeItem(STORAGE_NAME); }\n";
    let f = one(&[("src/entitlement.js", one_side), ("src/capture.js", other)], What::Constant);
    assert_eq!(f.shares, ["ENTITLEMENT_KEY = acme_entitlement_v2"]);
    let typed = "export function reset() { localStorage.removeItem('acme_entitlement_v2'); }\n";
    // Held once and typed straight to a call elsewhere: no constant is
    // shared yet, so nothing is told.
    let held_once = found(&[("src/entitlement.js", one_side), ("src/reset.js", typed), ("src/other.js", typed)]);
    assert!(held_once.iter().all(|f| f.what != What::Constant), "{held_once:#?}");
    // Held under two names, and typed straight to a call besides: the
    // constant is the two bound places, the typed ones told apart.
    let f = one(&[("src/entitlement.js", one_side), ("src/capture.js", other), ("src/reset.js", typed), ("src/other.js", typed)], What::Constant);
    assert_eq!(f.places.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(), ["src/entitlement.js", "src/capture.js"], "{f:#?}");
    assert!(f.shares[0].contains("the same text stands in 2 other places"), "{:?}", f.shares);
}

#[test]
fn one_word_held_under_unrelated_names_is_not_a_constant() {
    let all = find(&files(&[
        ("src/marketplace.py", "PLUGIN_MARKETPLACE = \"acme\"\n"),
        ("src/viewer.py", "DEFAULT_TAB = \"acme\"\n"),
        ("scripts/check_tree.py", "def check_repo(name: str) -> bool:\n    return name == \"acme\"\n"),
    ]));
    assert!(all.iter().all(|f| f.what != What::Constant || !f.shares.iter().any(|s| s.contains("acme"))), "{all:#?}");
    // The same word under two names of one kind of setting is told.
    let all = find(&files(&[("src/a.py", "API_URL = \"qqzelkova\"\n"), ("src/b.py", "SITE_URL = \"qqzelkova\"\n")]));
    assert!(all.iter().any(|f| f.what == What::Constant && f.shares.iter().any(|s| s.contains("qqzelkova"))), "{all:#?}");
    // A text compared with a name joins a constant of that same name only,
    // and one word in a list of fields joins none.
    let held = "MODE = \"acme_store_v2\"\nOTHER_MODE = \"acme_store_v2\"\n";
    let compared = "def pick(mode):\n    return mode == \"acme_store_v2\"\n";
    let other = "def pick(name):\n    return name == \"acme_store_v2\"\n";
    let listed = "FIELDS = [\"qqzelkova\", \"other_field\"]\n";
    let all = find(&files(&[("a.py", held), ("b.py", compared)]));
    let f = all.iter().find(|f| f.what == What::Constant && f.shares.iter().any(|s| s.contains("acme_store_v2"))).expect("one constant");
    assert!(f.places.iter().any(|p| p.path == "b.py" && p.name == "mode"), "{f:#?}");
    let all = find(&files(&[("a.py", "MODE_KEY = \"acme_store_v2\"\n"), ("b.py", other)]));
    assert!(all.iter().all(|f| f.what != What::Constant || !f.shares.iter().any(|s| s.contains("acme_store_v2"))), "{all:#?}");
    let all = find(&files(&[("a.py", "MODE_KEY = \"qqzelkova\"\n"), ("c.py", listed)]));
    assert!(all.iter().all(|f| f.what != What::Constant || !f.shares.iter().any(|s| s.contains("qqzelkova"))), "{all:#?}");
}

#[test]
fn the_name_of_the_project_is_not_a_constant() {
    let manifest = "[package]\nname = \"acme\"\nversion = \"0.1.0\"\n";
    let a = "PLUGIN_MARKETPLACE = \"acme\"\n";
    let b = "OTHER_MARKETPLACE = \"acme\"\n";
    let all = find(&files(&[("acme/Cargo.toml", manifest), ("src/a.py", a), ("src/b.py", b)]));
    assert!(all.iter().all(|f| f.what != What::Constant || !f.shares.iter().any(|s| s.contains("= acme"))), "{all:#?}");
    // Another word under names that share one is still told.
    let all = find(&files(&[("acme/Cargo.toml", manifest), ("src/a.py", &a.replace("acme", "globex")), ("src/b.py", &b.replace("acme", "globex"))]));
    assert!(all.iter().any(|f| f.what == What::Constant && f.shares.iter().any(|s| s.contains("globex"))), "{all:#?}");
}

#[test]
fn a_condition_for_the_compiler_is_not_a_constant() {
    let name = "pub const HELPER: &str = \"screen-capture\";\n";
    let used = "#[cfg(feature = \"screen-capture\")]\npub fn start() {}\n#[cfg(not(feature = \"screen-capture\"))]\npub fn start() {}\n";
    assert!(found(&[("src/names.rs", name), ("src/start.rs", used), ("src/stop.rs", used)]).is_empty());
}

#[test]
fn a_place_is_named_only_when_others_already_go_there() {
    let table = "KINDS = {'send_mail': 'Envoi du courriel', 'call_back': 'Rappel du client', 'write_quote': 'Devis à écrire', 'close_deal': 'Vente conclue'}\n";
    let home = |list: &[(&str, &str)]| one(list, What::Table).home;
    assert_eq!(home(&[("app/a.py", table), ("app/b.py", table)]), None);
    let user = "from app.b import KINDS\n\ndef label(kind):\n    return KINDS[kind]\n";
    assert_eq!(home(&[("app/a.py", table), ("app/b.py", table), ("app/page.py", user)]).as_deref(), Some("keep `KINDS` in app/b.py:1, and import it elsewhere"));
}

#[test]
fn what_a_library_asks_for_is_not_a_table() {
    let page = |at: &str| format!("$(function () {{\n  new TomSelect('{at}', {{ refreshThrottle: 0, createOnBlur: true, hideSelected: true, searchField: ['value'], labelField: 'value', plugins: ['remove_button'] }});\n}});\n");
    assert!(found(&[("js/checks.js", &page("#checks")), ("js/details.js", &page("#details"))]).is_empty());
}

#[test]
fn a_list_of_what_others_hold_is_told_once() {
    let one_key = |name: &str| format!("export const STORE_KEY = 'acme_{name}_state';\nexport const read = () => localStorage.getItem(STORE_KEY);\n");
    let all = "const DELETED = ['acme_habits_state', 'acme_watch_state', 'acme_links_state', 'acme_evening_state'];\nexport const wipe = () => DELETED.forEach((k) => localStorage.removeItem(k));\n";
    let f = one(&[("src/habits.js", &one_key("habits")), ("src/watch.js", &one_key("watch")), ("src/links.js", &one_key("links")), ("src/evening.js", &one_key("evening")), ("src/wipe.js", all)], What::Constant);
    assert_eq!(f.shared, 4);
    assert_eq!(f.home, None);
}

/// A screen that types what five others hold, each about its own matter.
#[test]
fn texts_that_have_nothing_in_common_are_not_one_answer() {
    let holds = |name: &str, text: &str| format!("export const {name} = '{text}';\nexport const show = () => draw({name});\n");
    let list = [("DEFAULT_TITLE", "Nouvelle recette du soir"), ("EXTRA_BASKET", "basket_to_open"), ("TOOL", "ask_the_cook"), ("CHANNEL", "oven-is-ready-alerts"), ("TABLE", "pantry_shelves_v3")];
    let each: Vec<(String, String)> = list.iter().map(|(n, t)| (format!("src/{}.js", n.to_lowercase()), holds(n, t))).collect();
    let screen = format!("const SAID = [{}];\nexport const screen = (ui) => SAID.forEach((k) => ui.add(k));\n", list.map(|(_, t)| format!("'{t}'")).join(", "));
    let mut all: Vec<(&str, &str)> = each.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    all.push(("src/screen.js", &screen));
    let found = find(&files(&all));
    assert!(!found.is_empty());
    assert!(found.iter().all(|f| f.joined == 1 && f.shares.len() == 1), "{:?}", found.iter().map(|f| &f.shares).collect::<Vec<_>>());
}

/// Tables kept in the same files are told by their names.
#[test]
fn tables_told_together_are_named() {
    let kinds = "KINDS = {'send_mail': 'Envoi du courriel', 'call_back': 'Rappel du client', 'write_quote': 'Devis à écrire', 'close_deal': 'Vente conclue'}\n";
    let rooms = "ROOMS = {'blue_room': 'Salle bleue du fond', 'big_barn': 'Grande grange', 'old_mill': 'Moulin rénové', 'glass_hut': 'Cabane de verre'}\n";
    let both = format!("{kinds}\n{rooms}");
    let f = one(&[("app/a.py", &both), ("app/b.py", &both)], What::Table);
    assert_eq!((f.joined, &f.shares[..]), (2, &["KINDS".to_owned(), "ROOMS".to_owned()][..]));
}

#[test]
fn constants_of_the_same_names_in_two_languages_are_one_thing() {
    let python = "SESSION_IDLE_MINUTES = 30\nMAX_UPLOAD_BYTES = 5 * 1024 * 1024\nRETRY_DELAY_SECONDS = 90\nHISTORY_KEPT_DAYS = 45\n";
    let script = "export const sessionIdleMinutes = 30;\nexport const maxUploadBytes = 5_242_880;\nexport const retryDelaySeconds = 90;\nexport const historyKeptDays = 60;\n";
    let f = one(&[("server/limits.py", python), ("web/limits.ts", script)], What::Constant);
    assert_eq!((f.places.len(), f.shared, f.drift.len()), (2, 3, 1));
    assert_eq!(f.places[0].lines, (1, 4));
    assert!(f.drift[0].contains("45") && f.drift[0].contains("60"), "{:?}", f.drift);
    // Two of them happen by chance.
    let found = found(&[("server/limits.py", "SESSION_IDLE_MINUTES = 30\nHISTORY_KEPT_DAYS = 45\n"), ("web/limits.ts", "export const sessionIdleMinutes = 30;\nexport const historyKeptDays = 45;\n")]);
    assert!(found.iter().all(|f| f.chance < 0.5));
}

/// A key in both with another value, or with a value sci cannot read as a
/// constant, is told in the drift: keeping one table would lose that apart.
#[test]
fn a_table_apart_on_a_key_is_not_told_to_keep_one() {
    let a = "export const DEFAULT_FILTERS = () => ({\n  search: '',\n  status: 'waiting_for_review',\n  order: 'newest_first',\n  favoritesOnly: false,\n  showArchived: null,\n  tags: []\n});\n";
    let b = "let showArchived = false;\ncontroller.filters = {\n  search: '',\n  status: 'waiting_for_review',\n  order: 'newest_first',\n  favoritesOnly: false,\n  tags: [],\n  showArchived\n};\n";
    let f = one(&[("a.js", a), ("b.js", b)], What::Table);
    assert!(f.drift.iter().any(|d| d.contains("`showArchived` is `null`") && d.contains("`not a constant here`")), "{f:?}");
    assert_eq!(f.home.as_deref(), Some("they are already apart on `showArchived`: decide whether it is meant before keeping one"), "{f:?}");
    // The same table in both is still told to keep one and import it elsewhere.
    let same = "let showArchived = false;\ncontroller.filters = {\n  search: '',\n  status: 'waiting_for_review',\n  order: 'newest_first',\n  favoritesOnly: false,\n  showArchived: null,\n  tags: []\n};\n";
    let f = one(&[("a.js", a), ("b.js", same)], What::Table);
    assert!(f.drift.is_empty(), "{f:?}");
    assert!(f.home.as_deref().is_none_or(|h| !h.contains("already apart")), "{f:?}");
}

#[test]
fn a_file_kept_twice_is_told_once() {
    let page = "const KINDS = { send_mail: 'Mail to send', call_back: 'Customer to call', write_quote: 'Quote to write' };\nconst STORE = 'acme_orders_state';\nexport const SLUG = /^[a-z0-9]+(?:-[a-z0-9]+)*(?:_v[0-9]+)?$/;\nexport const KEEP_ORDER_DAYS = 45;\nexport const LABELS = ['late order', 'paid order', 'lost order', 'order sent back'];\nsave('https://api.acme-orders.io/v2/orders/send', STORE, KINDS);\n";
    let found = found(&[("web/orders.js", page), ("desktop/app/orders.js", page), ("web/main.js", "export const start = () => 1;\n")]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].what, found[0].places.len(), found[0].places[0].lines), (What::File, 2, (1, 6)));
}

#[test]
fn patterns_that_look_for_other_words_are_two_rules() {
    let list = "import re\nROW_RE = re.compile(r'<li class=\"row row_task[^\"]*\" id=\"([^\"]*)\" data-ref=\"task_([^\"]+)\"')\nNOTE_RE = re.compile(r'<li class=\"row row_note[^\"]*\" id=\"([^\"]*)\" data-ref=\"note_([^\"]+)\"')\n";
    let other = "import re\nROW = re.compile(r'<li class=\"row row_task[^\"]*\" id=\"([^\"]*)\" data-ref=\"task_([^\"]+)\"')\n";
    let f = one(&[("core.py", list), ("other.py", other)], What::Pattern);
    assert_eq!(f.places.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["ROW_RE", "ROW"]);
    assert!(f.drift.is_empty());
    // The same rule but for one sign: told, without a word on which one to keep.
    let f = one(&[("app.go", "var sessionName = regexp.MustCompile(`^[a-zA-Z0-9_./-]+$`)\n"), ("tmux/client.go", "var sessionName = regexp.MustCompile(`^[a-zA-Z0-9_-]+$`)\n")], What::Pattern);
    assert_eq!((f.places.len(), f.drift.len(), f.home), (2, 2, None));
}

#[test]
fn patterns_whose_literal_parts_differ_are_two_rules() {
    let audio = "import java.util.regex.Pattern;\npublic class AudioJack {\n    private static final Pattern SJ_AUDIO_PATTERN = Pattern.compile(\"^SJ([0-9]+)-([0-9]+)([A-Z]+)?$\");\n    public boolean match(String s) { return SJ_AUDIO_PATTERN.matcher(s).matches(); }\n}\n";
    let board = "import java.util.regex.Pattern;\npublic class BoardConn {\n    private static final Pattern DX40_PATTERN = Pattern.compile(\"DX40-([0-9]+)([A-Z]+)-([A-Z0-9]+)?\");\n    public boolean match(String s) { return DX40_PATTERN.matcher(s).matches(); }\n}\n";
    let all = find(&files(&[("AudioJack.java", audio), ("BoardConn.java", board)]));
    assert!(all.iter().all(|f| f.what != What::Pattern), "{all:#?}");
    // The same shape, another literal part, under one name: two rules too.
    let chip = |part: &str| format!("import re\nCHIP_RE = re.compile(r'^{part}([0-9]+)$')\n");
    let all = find(&files(&[("at32.py", &chip("AT32")), ("gd32.py", &chip("GD32"))]));
    assert!(all.iter().all(|f| f.what != What::Pattern), "{all:#?}");
    // Each member is like the first: the third is not grouped through the second.
    let digits = |n: &str| format!("import re\nPATTERN = re.compile(r'^{n}([0-9]+)$')\n");
    let all = find(&files(&[("one.py", &digits("11111111")), ("two.py", &digits("11111112")), ("three.py", &digits("11111122"))]));
    let patterns: Vec<&Finding> = all.iter().filter(|f| f.what == What::Pattern).collect();
    assert_eq!(patterns.len(), 1, "{all:#?}");
    assert_eq!(patterns[0].places.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(), ["one.py", "two.py"], "{patterns:#?}");
}

#[test]
fn a_full_match_pattern_is_anchored_like_a_written_one() {
    // `re.fullmatch` anchors its pattern: no difference is only that.
    let py = "import re\n\n\ndef parse(s):\n    return re.fullmatch(r'(\\d{3,4})-(\\d{3,4})', s)\n";
    let ts = "const RE = /^(\\d{3,4})-(\\d{3,4})$/;\n";
    let f = one(&[("parse.py", py), ("parse.ts", ts)], What::Pattern);
    assert_eq!((f.places.len(), f.drift.len()), (2, 0), "{f:#?}");
    // The same for Java `matches()` against an anchored pattern.
    let java = "public class Parse {\n    public boolean parse(String s) { return s.matches(\"(\\\\d{3,4})-(\\\\d{3,4})\"); }\n}\n";
    let f = one(&[("Parse.java", java), ("parse.ts", ts)], What::Pattern);
    assert_eq!((f.places.len(), f.drift.len()), (2, 0), "{f:#?}");
    // More than anchors differ: the difference is still told.
    let other = "import re\n\n\ndef parse(s):\n    return re.fullmatch(r'(\\d{2,4})-(\\d{3,4})', s)\n";
    let f = one(&[("parse.py", other), ("parse.ts", ts)], What::Pattern);
    assert!(!f.drift.is_empty(), "{f:#?}");
}

#[test]
fn patterns_sharing_their_literal_parts_are_one_rule() {
    // The same literals, one small piece more.
    let short = "import re\nORDER_RE = re.compile(r'^order-([0-9]+)$')\n";
    let long = "import re\nORDER_RE = re.compile(r'^order-([0-9]+)(-[a-z]+)?$')\n";
    let f = one(&[("a.py", short), ("b.py", long)], What::Pattern);
    assert_eq!(f.places.len(), 2, "{f:#?}");
}

#[test]
fn a_run_block_is_no_table_but_settings_are() {
    let workflow = "name: check\non: [push]\njobs:\n  verify:\n    runs-on: ubuntu-latest\n    steps:\n      - name: Check directives\n        run: |\n          set -e\n          fail=0\n          if grep -RnE '^@alpha$|^@alpha[[:space:]]*$' GUIDE.md .ai/skills/ 2>/dev/null; then\n            echo \"FAIL: alpha\"\n            fail=1\n          fi\n          if grep -RnE '^@beta|^@endbeta' GUIDE.md .ai/skills/ 2>/dev/null; then\n            echo \"FAIL: beta\"\n            fail=1\n          fi\n          exit $fail\n";
    let all = find(&files(&[(".github/workflows/check.yml", workflow)]));
    assert!(all.iter().all(|f| f.what != What::Table), "{all:#?}");
    // A table of settings in two files is still told.
    let settings = "kinds:\n  send_mail: Envoi du courriel\n  call_back: 'Rappel du client'\n  write_quote: \"Devis à écrire\"\n  close_deal: Vente conclue\n";
    let all = find(&files(&[("a.yaml", settings), ("b.yaml", settings)]));
    assert!(all.iter().any(|f| f.what == What::Table && f.places.len() == 2), "{all:#?}");
    // One command on its own in a file of shell is no table: shell is not
    // read as code. The same command in a run block still is.
    let command = "qqzelkova check src/qqzelkova_alpha.py src/qqzelkova_beta.py src/qqzelkova_gamma.py src/qqzelkova_delta.py\n";
    let all = find(&files(&[("a.sh", command), ("b.sh", command)]));
    assert!(all.iter().all(|f| f.what != What::Table), "{all:#?}");
    let block = format!("run: |\n  {command}");
    let all = find(&files(&[("a.yaml", &block), ("b.yaml", &block)]));
    assert!(all.iter().any(|f| f.what == What::Table && f.places.len() == 2), "{all:#?}");
    // A value made by a command substitution is no table either.
    let made = "#!/usr/bin/env bash\nROOT=\"$(cd \"$(dirname \"$0\")/..\" && pwd)\"\necho \"$ROOT\"\n";
    let all = find(&files(&[("a.sh", made), ("b.sh", made)]));
    assert!(all.iter().all(|f| f.what != What::Table && f.what != What::Constant), "{all:#?}");
}

#[test]
fn an_extension_and_a_package_name_are_text_not_addresses() {
    let a = "<?php\nclass A {\n    public function isBlade1(string $p): bool { return str_ends_with($p, '.blade.php'); }\n    public function isBlade2(string $p): string { return str_ends_with($p, '.blade.php') ? 'b' : 'm'; }\n    public function isBlade3(string $p): int { return str_ends_with($p, '.blade.php') ? 1 : 0; }\n    public function isBlade4(string $p): array { return [str_ends_with($p, '.blade.php')]; }\n}\n";
    let b = "<?php\nclass B {\n    public function check(string $p): bool { return str_ends_with($p, '.blade.php'); }\n}\n";
    let all = find(&files(&[("A.php", a), ("B.php", b)]));
    let f = all.iter().find(|f| f.shares.iter().any(|s| s.contains(".blade.php"))).expect("one text");
    assert_eq!((f.what, f.places.len()), (What::Text, 5), "{f:#?}");
    // A package name is a text too.
    let pkg = |name: &str| format!("def {name}(p):\n    return p == 'laravel/boost'\n");
    let all = find(&files(&[("a.py", &pkg("first")), ("b.py", &pkg("second"))]));
    let f = all.iter().find(|f| f.shares.iter().any(|s| s.contains("laravel/boost"))).expect("one text");
    assert_eq!(f.what, What::Text, "{f:#?}");
    // A URL, a host and a path with an extension stay addresses.
    let held = |text: &str| format!("def held(p):\n    return p == '{text}'\n");
    for text in ["https://api.acme.io/v2/orders", "api.acme.io", "src/store.js"] {
        let all = find(&files(&[("a.py", &held(text)), ("b.py", &held(text))]));
        let f = all.iter().find(|f| f.shares.iter().any(|s| s.contains(text))).expect("one address");
        assert_eq!(f.what, What::Address, "{text}: {f:#?}");
    }
}

#[test]
fn one_word_that_means_two_things() {
    let folder = "class Paths { public const string AppFolder = \"Switcher\"; }\n";
    let verb = "class Shell { public const string Verb = \"Switcher\"; }\n";
    assert!(found(&[("Paths.cs", folder), ("Shell.cs", verb)]).iter().all(|f| f.chance < 0.3 && f.home.is_none()));
}

#[test]
fn lists_in_another_order_are_not_the_same_table() {
    let all = "export type Tier = \"standard\" | \"fast\" | \"flex\" | \"ultrafast\";\nconst BY_CODE: Tier[] = [\"standard\", \"fast\", \"flex\", \"ultrafast\"];\nexport function pick(a: Tier, b: Tier): Tier {\n  const PRECEDENCE: Tier[] = [\"standard\", \"ultrafast\", \"fast\", \"flex\"];\n  return PRECEDENCE.find((t) => a === t || b === t) ?? a;\n}\nexport const code = BY_CODE[2];\n";
    let found = find(&files(&[("a.ts", all)]));
    let f = found.iter().find(|f| f.what == What::Table).expect("one table");
    assert_eq!(f.places.len(), 3, "{f:#?}");
    assert!(f.drift.iter().any(|d| d == "same values, not in the same order: the order may mean something"), "{:?}", f.drift);
    assert_eq!(f.home, None);
    // The same values in the same order, of one kind: a home may be named.
    let list = "BY_CODE = ['standard', 'fast', 'flex', 'ultrafast']\n";
    let user = "from app.b import BY_CODE\n\ndef pick():\n    return BY_CODE[2]\n";
    let all = find(&files(&[("app/a.py", list), ("app/b.py", list), ("app/page.py", user)]));
    let f = all.iter().find(|f| f.what == What::Table).expect("one table");
    assert!(f.drift.iter().all(|d| !d.contains("not in the same order")), "{:?}", f.drift);
    assert_eq!(f.home.as_deref(), Some("keep `BY_CODE` in app/b.py:1, and import it elsewhere"), "{f:#?}");
}

#[test]
fn a_type_is_not_a_list_to_import() {
    let all = "export type Tier = \"standard\" | \"fast\" | \"flex\" | \"ultrafast\";\nconst BY_CODE: Tier[] = [\"standard\", \"fast\", \"flex\", \"ultrafast\"];\nexport const code = BY_CODE[2];\n";
    let found = find(&files(&[("a.ts", all)]));
    let f = found.iter().find(|f| f.what == What::Table).expect("one table");
    assert_eq!(f.home, None, "{f:#?}");
    assert!(f.drift.iter().all(|d| !d.contains("not in the same order")), "{:?}", f.drift);
}

#[test]
fn a_key_is_not_a_constant() {
    let query = "export const NET_WORTH_KEY = [\"net-worth\"] as const;\nexport function refresh(q: { invalidateQueries: (o: unknown) => void }) {\n  q.invalidateQueries({ queryKey: [\"net-worth\"] });\n}\n";
    let icons = "declare const TrendingUp: string;\ndeclare const Landmark: string;\nexport const ICONS = {\n  \"net-worth\": TrendingUp,\n  accounts: Landmark,\n};\n";
    let labels = "export const ICON_LABELS: Record<string, string> = {\n  \"net-worth\": \"Net Worth\",\n  accounts: \"Accounts\",\n};\n";
    let settings = "export const HASH_TO_SECTION: Record<string, string> = {\n  \"net-worth\": \"net_worth\",\n  accounts: \"accounts\",\n};\n";
    let found = find(&files(&[
        ("src/lib/net-worth-queries.ts", query),
        ("src/components/icons/icon-set.ts", icons),
        ("src/components/icons/labels.ts", labels),
        ("src/components/settings/settings-page.tsx", settings),
    ]));
    assert!(found.iter().all(|f| f.what != What::Constant || !f.shares.iter().any(|s| s.contains("net-worth"))), "{found:#?}");
    // The same word as a value: held once, typed straight to a call
    // elsewhere: no constant is shared yet, so nothing is told.
    let held = "export const NET_WORTH_KEY = \"net-worth\";\n";
    let typed = "export function clear() { localStorage.removeItem(\"net-worth\"); }\n";
    let again = "export function reset() { localStorage.removeItem(\"net-worth\"); }\n";
    let all = find(&files(&[("src/key.ts", held), ("src/clear.ts", typed), ("src/reset.ts", again)]));
    assert!(all.iter().all(|f| f.what != What::Constant || !f.shares.iter().any(|s| s.contains("NET_WORTH_KEY"))), "{all:#?}");
    // Held under two names that share a word, and typed besides: the
    // constant is the two bound places, the typed ones told apart.
    let held_again = "export const NET_WORTH_NAME = \"net-worth\";\n";
    let all = find(&files(&[("src/key.ts", held), ("src/name.ts", held_again), ("src/clear.ts", typed), ("src/reset.ts", again)]));
    let f = all.iter().find(|f| f.what == What::Constant && f.shares.iter().any(|s| s.contains("NET_WORTH_KEY"))).expect("one constant");
    assert_eq!(f.places.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(), ["src/key.ts", "src/name.ts"], "{f:#?}");
    assert!(f.shares[0].contains("the same text stands in 2 other places"), "{:?}", f.shares);
}

#[test]
fn an_enum_case_is_not_a_plain_constant() {
    let entry = "<?php\ndeclare(strict_types=1);\nnamespace App\\Application;\nenum EntryKind: string {\n\tcase Email = 'email';\n\tcase Domain = 'domain';\n}\n";
    let stash = "<?php\ndeclare(strict_types=1);\nnamespace App\\Persistence;\nclass StashRepo {\n\tprivate const string EMAIL_FIELD = 'email';\n\tprivate const string HASH_FIELD = 'hash';\n}\n";
    let all = find(&files(&[("EntryKind.php", entry), ("StashRepo.php", stash)]));
    assert!(all.iter().all(|f| !(f.places.iter().any(|p| p.name == "Email") && f.places.iter().any(|p| p.name == "EMAIL_FIELD"))), "{all:#?}");
    // The same case of a Python enumeration, beside a plain constant of the same value.
    let kind = "from enum import Enum\n\n\nclass Kind(Enum):\n    Email = 'email'\n    Domain = 'domain'\n";
    let plain = "EMAIL = 'email'\nDOMAIN = 'domain'\n";
    let all = find(&files(&[("kind.py", kind), ("plain.py", plain)]));
    assert!(all.iter().all(|f| !(f.places.iter().any(|p| p.name == "Email") && f.places.iter().any(|p| p.name == "EMAIL"))), "{all:#?}");
    // Two enumerations with the same cases and values are still told together.
    let other = entry.replace("EntryKind", "Kind");
    let all = find(&files(&[("EntryKind.php", entry), ("Kind.php", other.as_str())]));
    assert!(all.iter().any(|f| f.places.len() == 2), "{all:#?}");
}

#[test]
fn matches_on_two_enums_are_not_one_table() {
    let action = "pub enum ActionKind {\n    Click,\n    Type,\n    SetValue,\n    Key,\n    Done,\n    Blocked,\n    Wait,\n}\n\nimpl ActionKind {\n    pub const fn as_str(self) -> &'static str {\n        match self {\n            Self::Click => \"CLICK\",\n            Self::Type => \"TYPE\",\n            Self::SetValue => \"SET_VALUE\",\n            Self::Key => \"KEY\",\n            Self::Done => \"DONE\",\n            Self::Blocked => \"BLOCKED\",\n            Self::Wait => \"WAIT\",\n        }\n    }\n}\n";
    let evidence = "pub enum OperationKind {\n    Click,\n    TypeText,\n    Select,\n    SetValue,\n    Key,\n    Done,\n    Blocked,\n    Wait,\n}\n\nimpl OperationKind {\n    pub const fn as_str(self) -> &'static str {\n        match self {\n            Self::Click => \"click\",\n            Self::TypeText => \"type_text\",\n            Self::Select => \"select\",\n            Self::SetValue => \"set_value\",\n            Self::Key => \"key\",\n            Self::Done => \"done\",\n            Self::Blocked => \"blocked\",\n            Self::Wait => \"wait\",\n        }\n    }\n}\n";
    // Values apart by capitals alone: not told at all.
    let all = find(&files(&[("src/action.rs", action), ("src/evidence.rs", evidence)]));
    assert!(all.iter().all(|f| f.what != What::Table), "{all:#?}");
    // Values equal as written: told, as matches on two enums, shown as written.
    let same = evidence.replace("\"click\"", "\"CLICK\"").replace("\"type_text\"", "\"TYPE\"").replace("\"select\"", "\"SELECT\"").replace("\"set_value\"", "\"SET_VALUE\"").replace("\"key\"", "\"KEY\"").replace("\"done\"", "\"DONE\"").replace("\"blocked\"", "\"BLOCKED\"").replace("\"wait\"", "\"WAIT\"");
    let all = find(&files(&[("src/action.rs", action), ("src/evidence.rs", &same)]));
    let f = all.iter().find(|f| f.what == What::Table && f.shares.iter().any(|s| s.contains("Self::Click"))).expect("one table");
    assert!(f.variants, "{f:#?}");
    assert!(f.drift.iter().any(|d| d.contains("`Self::Select`")), "{:?}", f.drift);
    // The same enum twice, values as written: one table, not two enums.
    let again = action.replace("ActionKind", "OtherKind");
    let all = find(&files(&[("src/action.rs", action), ("src/other.rs", &again)]));
    let f = all.iter().find(|f| f.what == What::Table).expect("one table");
    assert!(!f.variants, "{f:#?}");
}

/// Two functions hold the same table but treat it otherwise: told for the
/// table only, never told to make one of them visible and use it.
#[test]
fn two_functions_holding_one_table_but_treating_it_otherwise_are_told_for_the_table_only() {
    let a = "function escapeHtml(s) { return String(s || \"\").replace(/[&<>\"']/g, (c) => ({ \"&\": \"&amp;\", \"<\": \"&lt;\", \">\": \"&gt;\", '\"': \"&quot;\", \"'\": \"&#39;\" }[c])); }\nfunction show(v) { return escapeHtml(v); }\n";
    let b = "function esc(s) { return String(s ?? \"\").replace(/[&<>\"']/g, (c) => ({ \"&\": \"&amp;\", \"<\": \"&lt;\", \">\": \"&gt;\", '\"': \"&quot;\", \"'\": \"&#39;\" }[c])); }\nfunction showB(v) { return esc(v); }\n";
    let all = find(&files(&[("a.js", a), ("b.js", b)]));
    let f = all.iter().find(|f| f.what == What::Table && f.places.len() == 2).expect("one table");
    assert_eq!(f.home.as_deref(), Some("the table is the same; the functions around it differ: `s || \"\"` / `s ?? \"\"`"), "{:?}", f.home);
    // The same functions with the same treatment: the table they hold is given a name.
    let same = b.replace("s ?? \"\"", "s || \"\"");
    let all = find(&files(&[("a.js", a), ("b.js", &same)]));
    let f = all.iter().find(|f| f.what == What::Table && f.places.len() == 2).expect("one table");
    let home = f.home.as_deref().unwrap_or("");
    assert_eq!(home, "give it a name in b.js and use it in both");
}

#[test]
fn a_constant_is_not_advised_where_the_others_cannot_import_it() {
    let root = "[workspace]\nmembers = [\"crates/engine\", \"crates/app-core\"]\nresolver = \"2\"\n";
    let core = "[package]\nname = \"app-core\"\nversion = \"0.1.0\"\n\n[dependencies]\nengine = { path = \"../engine\" }\n";
    let engine = "[package]\nname = \"engine\"\nversion = \"0.1.0\"\n";
    let kept = "pub const KEY_QUIT: &str = \"app.quit\";\n\npub fn check(cmd: &str) -> bool {\n    engine::is_quit(cmd)\n}\n";
    let typed = "pub fn is_quit(cmd: &str) -> bool {\n    let s = cmd.trim().to_ascii_lowercase();\n    s == \"quit\" || s == \"app.quit\"\n}\n";
    let base = [
        ("Cargo.toml", root),
        ("crates/app-core/Cargo.toml", core),
        ("crates/engine/Cargo.toml", engine),
        ("crates/app-core/src/lib.rs", kept),
        ("crates/engine/src/lib.rs", typed),
    ];
    let f = find(&files(&base)).into_iter().find(|f| f.shares.iter().any(|s| s.contains("app.quit"))).expect("one text");
    assert_eq!(f.home.as_deref(), Some("write it once where both can read it"), "{f:#?}");
    // Turned around: engine depends on app-core, so the constant may stay there.
    let turned = "[package]\nname = \"engine\"\nversion = \"0.1.0\"\n\n[dependencies]\napp-core = { path = \"../app-core\" }\n";
    let plain = "[package]\nname = \"app-core\"\nversion = \"0.1.0\"\n";
    let all = find(&files(&[
        ("Cargo.toml", root),
        ("crates/app-core/Cargo.toml", plain),
        ("crates/engine/Cargo.toml", turned),
        ("crates/app-core/src/lib.rs", kept),
        ("crates/engine/src/lib.rs", typed),
    ]));
    let f = all.into_iter().find(|f| f.shares.iter().any(|s| s.contains("app.quit"))).expect("one text");
    assert_eq!(f.home.as_deref(), Some("keep `KEY_QUIT` in crates/app-core/src/lib.rs:1, and import it elsewhere"), "{f:#?}");
}

#[test]
fn a_name_is_given_in_the_source_not_in_a_script() {
    let body = |name: &str, pad: usize| format!("import re\n{}def {name}(name, text):\n    return re.findall(rf\"(?<![\\w.-]){{re.escape(name)}}(?!\\w-)\", text)\n", "\n".repeat(pad));
    let tool = body("tool", 0);
    let app = body("app", 5);
    let all = find(&files(&[("scripts/tool.py", &tool), ("src/app.py", &app)]));
    let f = all.iter().find(|f| f.what == What::Pattern).expect("one pattern");
    let home = f.home.as_deref().unwrap_or("");
    assert!(home.contains("src/app.py") && !home.contains("scripts/"), "{home}");
    // Nowhere else to say it: a script is named, as before.
    let other = body("other", 0);
    let all = find(&files(&[("scripts/tool.py", &tool), ("scripts/other.py", &other)]));
    let f = all.iter().find(|f| f.what == What::Pattern).expect("one pattern");
    assert!(f.home.as_deref().unwrap_or("").contains("scripts/"), "{:?}", f.home);
}

#[test]
fn a_private_constant_is_not_told_to_import() {
    let a = "_STORE_FILE = 'acme_store_v2'\n";
    let b = "_STORE_PATH = 'acme_store_v2'\n";
    let all = find(&files(&[("a.py", a), ("b.py", b)]));
    let f = all.iter().find(|f| f.what == What::Constant && f.shares.iter().any(|s| s.contains("acme_store_v2"))).expect("one constant");
    let home = f.home.as_deref().unwrap_or("");
    assert!(home.starts_with("make `") && home.contains("visible in b.py:1 and use it there") && !home.contains("import it elsewhere"), "{home}");
    // A visible one beside a private one: the visible one is kept, as before.
    let kept = "STORE_KEY = 'acme_store_v2'\n";
    let all = find(&files(&[("a.py", a), ("app/constants.py", kept)]));
    let f = all.iter().find(|x| x.what == What::Constant && x.shares.iter().any(|s| s.contains("acme_store_v2"))).expect("one constant");
    assert_eq!(f.home.as_deref(), Some("keep `STORE_KEY` in app/constants.py:1, and import it elsewhere"), "{:?}", f.home);
}

/// A value held by a function has no name of its own: the function is not said.
#[test]
fn a_value_held_by_a_function_is_given_a_name_not_the_function() {
    let a = "def archive_chunk(chunk_id: str) -> dict:\n    if not chunk_id:\n        return {\"status\": \"error\", \"message\": f\"Invalid chunk ID format: {chunk_id}\"}\n    return {\"status\": \"archived\", \"chunk_id\": chunk_id}\n\ndef restore_chunk(chunk_id: str) -> dict:\n    if not chunk_id:\n        return {\"status\": \"error\", \"message\": f\"Invalid chunk ID format: {chunk_id}\"}\n    return {\"status\": \"restored\", \"chunk_id\": chunk_id}\n";
    let b = "def purge_chunk(chunk_id: str) -> dict:\n    if not chunk_id:\n        return {\"status\": \"error\", \"message\": f\"Invalid chunk ID format: {chunk_id}\"}\n    return {\"status\": \"purged\", \"chunk_id\": chunk_id}\n";
    let all = find(&files(&[("a.py", a), ("sub/b.py", b)]));
    let f = all.iter().find(|f| f.what == What::Table && f.places.len() == 3).expect("one table");
    let home = f.home.as_deref().unwrap_or("");
    assert!(home.starts_with("give it a name in ") && home.ends_with(" and use it in each") && !home.contains("purge_chunk"), "{home}");
    // The same value under a name of its own: that name is said.
    let kept = "ERRORS = {\"status\": \"error\", \"message\": \"Invalid chunk ID format\"}\n";
    let all = find(&files(&[("a.py", kept), ("constants/errors.py", kept)]));
    let f = all.iter().find(|f| f.what == What::Table).expect("one table");
    let home = f.home.as_deref().unwrap_or("");
    assert!(home.contains("`ERRORS` in constants/errors.py:1"), "{home}");
}

#[test]
fn a_returned_error_dict_is_no_table() {
    let a = "def first(ok):\n    return {\"ok\": False, \"error\": \"qqzelkova failed\"}\n";
    let b = "def second(ok):\n    return {\"ok\": False, \"error\": \"qqzelkova failed\"}\n";
    let all = find(&files(&[("a.py", a), ("b.py", b)]));
    assert!(all.iter().all(|f| f.what != What::Table || !f.shares.iter().any(|s| s.contains("ok"))), "{all:#?}");
    // The same dict held by a name is still a table.
    let held = "ERR = {\"ok\": False, \"error\": \"qqzelkova failed\"}\n";
    let all = find(&files(&[("a.py", held), ("b.py", held)]));
    assert!(all.iter().any(|f| f.what == What::Table && f.shares.iter().any(|s| s.contains("ok"))), "{all:#?}");
}

/// A local name cannot be imported: the value is given a name, as for a
/// function that holds it. A name at the top of a file is made visible.
#[test]
fn a_local_name_is_given_a_name_not_made_visible() {
    let p1 = "package p1\n\nfunc run(args ...string) ([]byte, error) { return []byte(args[0]), nil }\nfunc isAnc(ref, target string) (bool, error) { return len(ref) > 0 && len(target) > 0, nil }\nfunc exists(ref string) (bool, error) { return len(ref) > 0, nil }\n\nfunc BranchMerged(branch, target string) (bool, error) {\n branchRef := \"refs/heads/\" + branch\n return isAnc(branchRef, target)\n}\n\nfunc DeleteBranch(branch, head string) error {\n out, err := run(\"refs/heads/\" + branch)\n if err != nil {\n  return err\n }\n _ = out\n return nil\n}\n\nfunc LocalExists(branch string) bool {\n localExists, _ := exists(\"refs/heads/\" + branch)\n return localExists\n}\n";
    let p2 = "package p2\n\nfunc exists(ref string) (bool, error) { return len(ref) > 0, nil }\n\nfunc RemoteExists(branch string) bool {\n localExists, _ := exists(\"refs/heads/\" + branch)\n return localExists\n}\n";
    let all = find(&files(&[("p1/p1.go", p1), ("p2/p2.go", p2)]));
    let f = all.iter().find(|f| f.what == What::Address && f.shares.iter().any(|s| s.contains("refs/heads"))).expect("one address");
    assert_eq!(f.home.as_deref(), Some("give it a name in p2/p2.go and use it in each"), "{:?}", f.home);
    // A local table in Python: the same.
    let one = "def first():\n    errs = {'status': 'error', 'message': 'Invalid chunk ID format'}\n    return errs\n";
    let other = one.replace("first", "second");
    let all = find(&files(&[("a.py", one), ("b.py", &other)]));
    let f = all.iter().find(|f| f.what == What::Table && f.places.len() == 2).expect("one table");
    assert_eq!(f.home.as_deref(), Some("give it a name in b.py and use it in both"), "{:?}", f.home);
    // At the top of a file, the name is made visible as before.
    let a = "_BRANCH_REF = \"refs/heads/\" + suffix\n";
    let b = "_REMOTE_REF = \"refs/heads/\" + suffix\n";
    let all = find(&files(&[("a.py", a), ("b.py", b)]));
    let f = all.iter().find(|f| f.what == What::Address && f.shares == ["refs/heads/{}"]).expect("one address");
    assert_eq!(f.home.as_deref(), Some("make `_REMOTE_REF` visible in b.py:1 and use it there"), "{:?}", f.home);
}

/// A test kit and a program entry are never the home told to production:
/// another place is chosen, or no place is named.
#[test]
fn a_test_kit_or_an_entry_is_never_the_home_from_production() {
    let one = "def first():\n    errs = {'status': 'error', 'message': 'Invalid chunk ID format'}\n    return errs\n";
    let kit = "def second():\n    errs = {'status': 'error', 'message': 'Invalid chunk ID format'}\n    return errs\n";
    let all = find(&files(&[("app/a.py", one), ("testkit/b.py", kit)]));
    let f = all.iter().find(|f| f.what == What::Table && f.places.len() == 2).expect("one table");
    assert_eq!(f.home.as_deref(), Some("give it a name in app/a.py and use it in both"), "{:?}", f.home);
    // Nowhere else to say it: no place is named.
    let all = find(&files(&[("testkit/a.py", one), ("testkit/b.py", kit)]));
    let f = all.iter().find(|f| f.what == What::Table && f.places.len() == 2).expect("one table");
    assert_eq!(f.home.as_deref(), Some("give it a name in one place"), "{:?}", f.home);
    // Nor is a name made visible in an entry.
    let a = "_STORE_FILE = 'acme_store_v2'\n";
    let main = "_STORE_PATH = 'acme_store_v2'\n";
    let all = find(&files(&[("app/a.py", a), ("main.py", main)]));
    let f = all.iter().find(|f| f.what == What::Constant && f.shares.iter().any(|s| s.contains("acme_store_v2"))).expect("one constant");
    assert_eq!(f.home.as_deref(), Some("make `_STORE_FILE` visible in app/a.py:1 and use it there"), "{:?}", f.home);
    // Nor is a shared name kept in a binary to import from there.
    let app = "pub const STORE_FILE: &str = \"acme_store_v2\";\n";
    let bin = "pub const STORE_PATH: &str = \"acme_store_v2\";\n";
    let all = find(&files(&[("app/store.rs", app), ("src/bin/tool.rs", bin)]));
    let f = all.iter().find(|f| f.what == What::Constant && f.shares.iter().any(|s| s.contains("acme_store_v2"))).expect("one constant");
    assert_eq!(f.home.as_deref(), Some("keep `STORE_FILE` in app/store.rs:1, and import it elsewhere"), "{:?}", f.home);
}

#[test]
fn what_only_the_two_copies_of_a_file_hold_is_one_answer() {
    let page = "export const KINDS = { send_mail: 'Mail to send', call_back: 'Customer to call', write_quote: 'Quote to write' };\nexport const STORE = 'acme_orders_state';\nexport const LABELS = ['late order', 'paid order', 'lost order', 'order sent back'];\nexport const TITLE = 'All the orders of the day';\n";
    let found = found(&[("lib/orders.js", page), ("lib/orders.cjs", page), ("archive/orders.js", page)]);
    assert_eq!(found.iter().map(|f| (f.what, f.places.len())).collect::<Vec<_>>(), [(What::File, 2)]);
}
