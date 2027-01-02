//! Swift: what makes a function of an app run, and which calls cost.
use super::starts::{again, seconds, start, Passed, Start, When};
use super::work::{own_name, Work};
use crate::facts::{Called, Cx};
use sci_uast::{Kind, NodeId, Op, Role};

/// What the system runs by the name of a method.
pub fn starts(cx: &Cx, f: NodeId, name: &str, class: &str, bases: &str) -> Vec<Start> {
    let t = cx.t;
    let params: Vec<&str> = t.with_role(f, Role::Param).map(|p| t.child(p, Role::Key).map_or(t.name(p), |k| t.name(k))).collect();
    let says = |w: &str| t.with_role(f, Role::Param).any(|p| cx.text(p).contains(w));
    let is = |w: &str| bases.split(|c: char| !c.is_alphanumeric()).any(|b| b == w);
    let who = |n: &str| if class.is_empty() { n.to_owned() } else { class.to_owned() };
    let out = match name {
        "body" if is("App") || is("Scene") => start(When::Once, who(name)),
        "body" if is("Widget") || is("WidgetBundle") => start(When::Open, who(name)),
        // Any other `some View` is drawn by the body that names it.
        "body" if is("View") || is("ViewModifier") || cx.text(f).contains("some View") => start(When::Render, who(name)),
        "makeBody" | "updateUIView" | "updateNSView" | "updateUIViewController" | "updateNSViewController" | "layoutSubviews" | "viewDidLayoutSubviews" => start(When::Render, who(name)),
        "draw" if says("CGRect") => start(When::Render, who(name)),
        "draw" if says("MTKView") => start(When::Frame, name),
        "update" if is("SKScene") || says("TimeInterval") && says("_ currentTime") => start(When::Frame, name),
        "renderer" if says("updateAtTime") || says("TimeInterval") => start(When::Frame, name),
        "captureOutput" => start(When::Frame, "each image of the camera"),
        "scrollViewDidScroll" | "scrollViewDidZoom" | "touchesMoved" | "textViewDidChange" | "textFieldDidChange" | "updateSearchResults" | "mouseMoved" | "mouseDragged" => start(When::Input, name),
        "searchBar" if params.contains(&"textDidChange") => start(When::Input, "key typed"),
        "tableView" | "collectionView" if params.iter().any(|p| matches!(*p, "cellForRowAt" | "cellForItemAt" | "heightForRowAt" | "willDisplay" | "sizeForItemAt")) => start(When::Input, "each row that scrolls into view"),
        "locationManager" | "peripheral" | "workoutBuilder" | "workoutSession" | "userNotificationCenter" | "webSocket" | "session" if params.len() > 1 => start(When::Message, format!("`{name}`")),
        "getTimeline" | "timeline" | "getSnapshot" | "snapshot" if bases.contains("TimelineProvider") => start(When::Job, "a refresh of the widget"),
        "viewDidLoad" | "viewWillAppear" | "viewDidAppear" => start(When::Open, who(name)),
        _ if t.with_role(f, Role::Decorator).any(|d| t.name(d) == "IBAction") => start(When::Act, name),
        _ => return Vec::new(),
    };
    vec![out]
}

/// `every: 1`, `withTimeInterval: 1`: the argument of that name.
fn named(cx: &Cx, call: NodeId, names: &[&str]) -> Option<NodeId> {
    let t = cx.t;
    t.with_role(call, Role::Arg).find(|a| cx.kind(*a) == Kind::NamedArg && names.contains(&t.name(*a))).and_then(|a| t.child(a, Role::Value))
}

/// `Timer.publish(every: 1, …)`, written there or held by a name.
fn published(cx: &Cx, id: NodeId) -> Option<f64> {
    let t = cx.t;
    let within = |id: NodeId| t.subtree(id).find(|n| cx.called(*n).is_some_and(|c| c.name == "publish" && c.recv.is_some_and(|r| cx.text(r).ends_with("Timer"))));
    let field = |name: &str| t.subtree(0).find(|n| cx.kind(*n) == Kind::Let && t.with_role(*n, Role::Target).any(|x| t.name(x) == name)).and_then(|l| t.child(l, Role::Value));
    let call = within(id).or_else(|| within(field(t.name(id))?))?;
    Some(named(cx, call, &["every"]).map_or(0.0, |v| seconds(cx, v, 1.0)))
}

/// The pause of `Task.sleep(for: .seconds(1))`, `Task.sleep(nanoseconds: 1_000_000_000)`.
pub fn pause(cx: &Cx, c: &Called) -> f64 {
    c.args.iter().map(|a| {
        let inner = cx.called(*a).filter(|i| i.args.len() == 1);
        let unit = match inner.as_ref().map_or_else(|| cx.t.name(cx.up[*a as usize]), |i| i.name) {
            "nanoseconds" => 1e-9,
            "microseconds" => 1e-6,
            "milliseconds" => 1e-3,
            "minutes" => 60.0,
            _ => 1.0,
        };
        seconds(cx, inner.map_or(*a, |i| i.args[0]), unit)
    }).find(|s| *s > 0.0).unwrap_or(0.0)
}

/// A notice of the application comes when something was done, unless it is one of those that follow
/// a finger, a scroll or the text typed.
fn heard(cx: &Cx, call: NodeId, name: &str) -> Option<Passed> {
    const OFTEN: &[&str] = &["textDidChange", "boundsDidChange", "didLiveScroll", "selectionDidChange", "contentOffset", "didMoveNotification", "didResizeNotification"];
    let text = cx.text(call);
    let head = text.split('{').next().unwrap_or(text);
    let when = if OFTEN.iter().any(|w| head.contains(w)) { When::Input } else { When::Act };
    Some(Passed::Start(start(when, name)))
}

/// What the call around does with the function that `id` is or names; `None`: nothing of its own.
pub fn passed(cx: &Cx, id: NodeId) -> Option<Passed> {
    let t = cx.t;
    let above = |n: NodeId| cx.up.get(n as usize).copied().filter(|p| *p != sci_uast::NONE);
    let (mut at, mut up, mut label) = (id, above(id)?, "");
    // `#selector(tick)`
    if cx.kind(up) == Kind::Unary {
        (at, up) = (up, above(up)?);
    }
    if cx.kind(up) == Kind::NamedArg {
        label = t.name(up);
        (at, up) = (up, above(up)?);
    }
    let c = cx.called(up).filter(|_| t.node(at).role == Role::Arg)?;
    let recv = c.recv.map_or("", |r| cx.text(r));
    let lambda = cx.kind(id) == Kind::Function;
    let run = |when: When, said: &str| Some(Passed::Start(start(when, said)));
    match c.name {
        "scheduledTimer" | "Timer" => {
            let again = named(cx, up, &["repeats"]).is_some_and(|r| cx.text(r) == "true");
            let every = named(cx, up, &["withTimeInterval", "timeInterval"]).map_or(0.0, |s| seconds(cx, s, 1.0));
            if again { run(When::Timer(every), "Timer") } else { None }
        }
        "onReceive" | "sink" => match c.recv.filter(|_| c.name == "sink").or(c.args.first().copied()).and_then(|p| published(cx, p)) {
            Some(every) => run(When::Timer(every), "Timer"),
            None if c.args.first().is_some_and(|p| cx.text(*p).to_ascii_lowercase().contains("timer")) => run(When::Timer(0.0), "Timer"),
            None => heard(cx, up, c.name),
        },
        "onChange" => {
            // `TextField("…", text: $query).onChange(of: query)`: at each key.
            let of = named(cx, up, &["of"]).map_or("", |v| cx.text(v)).trim_start_matches("self.");
            let typed = |w: &str| {
                let all = cx.src;
                all.match_indices(w).any(|(i, _)| all[i..].lines().next().is_some_and(|l| {
                    // `$settings.font` is not `$settings.fontSize`.
                    let bound = format!("${of}");
                    l.match_indices(&bound).any(|(j, _)| !l[j + bound.len()..].starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.')))
                }))
            };
            let often = !of.is_empty() && ["TextField(", "TextEditor(", "SecureField(", ".searchable(", "Slider("].iter().any(|w| typed(w)) || of.to_ascii_lowercase().contains("scroll");
            run(if often { When::Input } else { When::Act }, &format!("onChange(of: {of})"))
        }
        "onChanged" | "updating" if recv.contains("Gesture") => run(When::Input, "each move of the finger"),
        "onPreferenceChange" | "onScrollGeometryChange" | "onGeometryChange" | "onContinuousHover" => run(When::Input, c.name),
        "startAccelerometerUpdates" | "startGyroUpdates" | "startDeviceMotionUpdates" | "installTap" => run(When::Input, "each measure of the device"),
        "CADisplayLink" => run(When::Frame, "each frame"),
        "TimelineView" => {
            let every = c.args.first().map_or("", |a| cx.text(*a));
            let when = if every.contains("animation") {
                When::Frame
            } else if every.contains("everyMinute") {
                When::Timer(60.0)
            } else {
                let by = c.args.first().and_then(|a| named(cx, *a, &["by"])).map_or(0.0, |v| seconds(cx, v, 1.0));
                When::Timer(by)
            };
            run(when, "TimelineView")
        }
        "addPeriodicTimeObserver" => run(When::Timer(0.5), c.name),
        "asyncAfter" if again(cx, id) => {
            let every = named(cx, up, &["deadline"]).and_then(|d| t.child(d, Role::Right)).map_or(0.0, |s| seconds(cx, s, 1.0));
            run(When::Timer(every), c.name)
        }
        "addObserver" | "observe" | "onOpenURL" => heard(cx, up, c.name),
        "onAppear" | "task" | "onDisappear" => run(When::Open, c.name),
        "Button" if lambda && label != "label" && (label == "action" || named(cx, up, &["action"]).is_none() && c.args.iter().find(|a| cx.kind(**a) == Kind::Function) == Some(&id)) => run(When::Act, "Button"),
        "onTapGesture" | "onLongPressGesture" | "onSubmit" | "onDelete" | "onMove" | "onEnded" | "refreshable" | "addTarget" | "addAction" | "onDrop" | "dropDestination" | "onDrag" => run(When::Act, c.name),
        // What the system hands over when it is ready runs where it is asked, once.
        "register" if label == "launchHandler" || recv.contains("BGTaskScheduler") => run(When::Job, c.name),
        "sheet" | "fullScreenCover" | "popover" if lambda && label != "onDismiss" => run(When::Open, c.name),
        "Binding" if label == "set" => run(When::Act, "a value chosen"),
        _ if lambda && cx.src.contains("import SwiftUI") && (named_act(label) || acts(cx, id, c.name)) => run(When::Act, c.name),
        _ => None,
    }
}

/// `onTap: { … }`, `primaryAction: { … }`
fn named_act(label: &str) -> bool {
    label.strip_prefix("on").is_some_and(|r| r.starts_with(char::is_uppercase)) || label == "action" || label.ends_with("Action")
}

/// `SwipeAction(tint: .red) { reset in download(); reset() }`: a view or an action of the project is
/// given what it does later. What builds views changes nothing and waits for nothing.
fn acts(cx: &Cx, id: NodeId, callee: &str) -> bool {
    const NOW: &[&str] = &["Task", "Future", "Promise", "Deferred", "Thread", "DispatchWorkItem", "BlockOperation", "Binding", "State", "StateObject", "Array", "Dictionary", "Set", "UIAction"];
    let t = cx.t;
    if !callee.starts_with(char::is_uppercase) || NOW.contains(&callee) {
        return false;
    }
    let here = |n: NodeId| cx.above(n).find(|a| cx.kind(*a) == Kind::Function) == Some(id);
    // A function of this file that gives nothing back.
    let mute = |name: &str| {
        let mut all = t.functions().filter(|f| t.name(*f) == name).peekable();
        all.peek().is_some() && all.all(|f| t.child(f, Role::Type).is_none())
    };
    t.subtree(id).filter(|n| *n != id && here(*n)).any(|n| match cx.kind(n) {
        Kind::Assign => true,
        Kind::Unary => t.node(n).op == Op::Await,
        Kind::Call => cx.called(n).is_some_and(|c| c.name == "Task" || c.recv.is_none() && mute(c.name)),
        _ => false,
    })
}

/// A formatter, a pattern and the like come with the other languages.
pub fn work(cx: &Cx, id: NodeId, c: &Called) -> Option<Work> {
    let recv = c.recv.map_or("", |r| cx.text(r));
    let last = recv.rsplit('.').next().unwrap_or("");
    let has = |names: &[&str]| named(cx, id, names).is_some();
    let settings = recv.contains("UserDefaults") || last.to_ascii_lowercase().ends_with("defaults");
    Some(match c.name {
        "set" | "setValue" if settings && has(&["forKey"]) => Work::StoreWrite,
        // Kept in memory by the system: a number, a word or a short list is nothing. What is decoded is.
        "data" if settings && has(&["forKey"]) => Work::Storage,
        "object" if settings && has(&["forKey"]) && cx.up.get(id as usize).is_some_and(|p| cx.kind(*p) == Kind::Cast && cx.text(*p).trim_end().ends_with("Data")) => Work::Storage,
        "Data" | "String" | "NSData" | "NSString" | "NSArray" | "NSDictionary" if c.recv.is_none() && has(&["contentsOf", "contentsOfFile", "contentsOfURL"]) => Work::ReadFile,
        "contents" if has(&["atPath"]) => Work::ReadFile,
        "write" if has(&["to", "toFile"]) => Work::WriteFile,
        "createFile" if has(&["atPath"]) => Work::WriteFile,
        "write" if has(&["contentsOf"]) || last.to_ascii_lowercase().ends_with("handle") => Work::Append,
        "contentsOfDirectory" if !own_name(cx, c) => Work::ListFiles,
        "enumerator" | "subpathsOfDirectory" | "subpaths" if !own_name(cx, c) && has(&["at", "atPath"]) => Work::WalkFiles,
        "decode" if recv.to_ascii_lowercase().contains("decoder") && !has(&["forKey"]) => Work::ParseText,
        "jsonObject" if has(&["with"]) => Work::ParseText,
        "encode" if recv.to_ascii_lowercase().contains("encoder") && !has(&["forKey"]) => Work::Copy,
        "fetch" if last.to_ascii_lowercase().ends_with("context") => Work::Rows,
        "dataTask" | "data" | "upload" | "download" if last.to_ascii_lowercase().ends_with("session") || recv.contains("URLSession") => Work::Http,
        _ => return None,
    })
}

/// The argument that says which file, or which key.
pub fn place(c: &Called) -> Option<NodeId> {
    match c.name {
        "set" | "setValue" => c.args.get(1).copied(),
        "write" if c.args.is_empty() => None,
        _ => c.args.first().copied(),
    }
}
