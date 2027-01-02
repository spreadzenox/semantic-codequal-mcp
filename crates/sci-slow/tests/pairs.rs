//! Each piece of work with what repeats it and the calls that lead there.
use sci_slow::whole::{facts, link::Web, pairs};

fn told(files: &[(&str, &str)]) -> Vec<String> {
    let read = files.iter().map(|(p, s)| facts::read(&sci_langs::read(p, s).unwrap(), s, p)).collect();
    pairs::pairs(&Web::new(read), &|_| true).iter().map(|p| {
        let way: Vec<String> = p.chain.iter().map(|s| format!("{} {}:{}", s.place.function, s.place.path, s.place.line)).collect();
        format!("{}: {} {} | {} {}:{}", p.when, p.kind, p.text, way.join(" → "), p.places[0].path, p.places[0].line)
    }).collect()
}

const RUN: &str = "import time\nfrom store import load\ndef serve():\n    while True:\n        for job in load():\n            print(job)\n        time.sleep(2)\n";
const STORE: &str = "import json\nfrom pathlib import Path\nJOBS = Path('jobs.json')\ndef load():\n    return json.loads(JOBS.read_text())\n";

#[test]
fn work_is_told_with_its_trigger_and_its_way() {
    let all = told(&[("run.py", RUN), ("store.py", STORE)]);
    assert!(all.iter().any(|p| p.starts_with("every 2 s: read") && p.contains("serve run.py:5 → load store.py:5")), "{all:?}");
    assert_eq!(all, told(&[("run.py", RUN), ("store.py", STORE)]));
}

#[test]
fn what_is_kept_or_runs_once_is_left_out() {
    let kept = STORE.replace("def load", "@lru_cache\ndef load");
    assert!(told(&[("run.py", RUN), ("store.py", &kept)]).iter().all(|p| !p.contains(": read ")));
    assert!(told(&[("a.py", "import json\nprint(json.loads(open('a.json').read()))\n")]).is_empty());
}

/// A function handed over runs where the one that takes it calls it, and a
/// call to a parameter runs what stands for it.
#[test]
fn who_is_handed_over_is_followed() {
    let make = "export function createLoop({ render, fps }) {\n  const tick = (t) => {\n    render(t)\n    requestAnimationFrame(tick)\n  }\n  requestAnimationFrame(tick)\n}\n";
    let page = "import { createLoop } from './loop'\nimport { all } from './all'\nexport function start() {\n  createLoop({\n    render: (t) => {\n      for (const a of all()) a.draw(JSON.parse(a.text))\n    },\n    fps: 30,\n  })\n}\n";
    let text: String = told(&[("loop.js", make), ("page.js", page)]).join("\n");
    assert!(text.contains("at each frame") && text.contains(": parse ") && text.contains("page.js:6"), "{text}");
    let store = "export const listEntries = async () => {\n  return db.objectStore('entries').getAll()\n}\n";
    let days = "import { listEntries } from './store'\nexport async function days({ list = listEntries } = {}) {\n  const read = async () => list()\n  return read()\n}\nwindow.addEventListener('scroll', () => days())\n";
    let text: String = told(&[("store.js", store), ("days.js", days)]).join("\n");
    assert!(text.contains("at each `scroll`") && text.contains("→ listEntries store.js:2"), "{text}");
}

/// The same handover, given at the module itself rather than in a function.
#[test]
fn a_closure_given_at_the_module_is_followed() {
    let make = "export function createLoop({ render, fps }) {\n  const tick = (t) => {\n    render(t)\n    requestAnimationFrame(tick)\n  }\n  requestAnimationFrame(tick)\n}\n";
    let page = "import { createLoop } from './loop'\nimport { all } from './all'\ncreateLoop({\n  render: (t) => {\n    for (const a of all()) a.draw(JSON.parse(a.text))\n  },\n  fps: 30,\n})\n";
    let text: String = told(&[("loop.js", make), ("page.js", page)]).join("\n");
    assert!(text.contains("at each frame") && text.contains(": parse ") && text.contains("page.js:5"), "{text}");
}

#[test]
fn one_at_a_time_is_not_kept() {
    let sync = "let inFlight = null\nexport async function sync() {\n  if (inFlight) return inFlight\n  inFlight = (async () => {\n    try {\n      return await db.objectStore('entries').getAll()\n    } finally {\n      inFlight = null\n    }\n  })()\n  return inFlight\n}\nwindow.addEventListener('scroll', () => sync())\n";
    assert!(told(&[("sync.js", sync)]).iter().any(|c| c.contains("getAll()")));
    let kept = sync.replace("    } finally {\n      inFlight = null\n    }\n", "    } finally {\n    }\n");
    assert!(told(&[("sync.js", &kept)]).iter().all(|c| !c.contains("getAll()")));
}

/// The same work on a screen that few people open comes after.
#[test]
fn what_is_done_by_hand_comes_after() {
    let page = |n: &str| format!("export function {n}({{ rows }}) {{\n  const all = JSON.parse(localStorage.getItem('rows'))\n  return <ul>{{all.map((a) => rows.filter((r) => r.id === a.id).map((r) => <li>{{r.name}}</li>))}}</ul>\n}}\n");
    let all = told(&[("DebugPanel.jsx", &page("DebugPanel")), ("Home.jsx", &page("Home"))]);
    let at = |n: &str| all.iter().position(|p| p.contains(n)).unwrap_or_else(|| panic!("nothing for {n}"));
    assert!(at("Home") < at("DebugPanel"), "{all:?}");
}
