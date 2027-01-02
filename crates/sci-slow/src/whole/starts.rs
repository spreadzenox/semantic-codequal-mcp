//! What makes a function run, and how often: a request, a timer, a frame.
use crate::facts::{Called, Cx, How, Repeat};
use sci_uast::{flag, Kind, Lang, NodeId, Op, Role};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum When {
    /// Sixty times a second.
    Frame,
    /// At most once a frame, while an event goes on.
    FrameOnce,
    /// At each frame while a condition holds: the loop asks again only then.
    FrameWhile,
    /// While a finger or a mouse moves, or a key is typed.
    Input,
    /// Seconds between two runs; 0 when the source does not say.
    Timer(f64),
    Render,
    Request,
    /// A message, an event of the outside.
    Message,
    Job,
    /// A click: a person waits, but seldom.
    Act,
    /// A page or a part of it is shown.
    Open,
    /// Once, when the program starts or a command is typed.
    Once,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    pub when: When,
    /// For the reader: `GET /orders`, `onScroll`.
    pub said: String,
}

/// What becomes of a function given to another.
#[derive(Clone, Debug, PartialEq)]
pub enum Passed {
    /// Run where it is given, as far as is known.
    Plain,
    Start(Start),
    /// Its answer is kept.
    Once,
    Never,
}

impl When {
    /// Runs in a second, roughly: what ranks two alerts, never shown.
    pub fn rate(self) -> f64 {
        match self {
            When::Frame | When::FrameOnce => 60.0,
            When::FrameWhile => 5.0,
            When::Input => 20.0,
            When::Timer(s) => 1.0 / if s > 0.0 { s.clamp(0.02, 86_400.0) } else { 10.0 },
            When::Render => 1.0,
            When::Request => 0.3,
            When::Message => 0.1,
            When::Job => 0.05,
            When::Act => 0.02,
            When::Open => 0.02,
            When::Once => 0.000_01,
        }
    }
}

pub(super) fn start(when: When, said: impl Into<String>) -> Start {
    Start { when, said: said.into() }
}

/// Names of what is opened once and handed around: a connection, settings.
pub fn handle(n: &str) -> bool {
    let n = n.trim_start_matches(['_', '$', '@']).to_ascii_lowercase();
    matches!(n.as_str(), "self" | "this" | "cls" | "conn" | "connection" | "db" | "session" | "sess" | "cursor" | "cur" | "tx" | "pool" | "engine" | "cfg" | "config" | "conf" | "settings" | "policy" | "app" | "ctx" | "context" | "logger" | "log" | "root" | "env" | "prisma" | "client" | "database" | "store" | "storage" | "repo" | "root_dir" | "base_dir" | "app_config" | "dbpath" | "db_path")
}

/// A name that says that an answer is kept.
pub fn remembers(name: &str) -> bool {
    crate::size::words(name).iter().any(|w| matches!(w.as_str(), "memo" | "memoize" | "memoized" | "memoise" | "cached" | "once"))
}

fn verb(n: &str) -> bool {
    matches!(n, "get" | "post" | "put" | "patch" | "delete" | "head" | "options" | "all" | "route" | "Get" | "Post" | "Put" | "Patch" | "Delete" | "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "any" | "Any" | "match" | "api_route" | "MapGet" | "MapPost" | "MapPut" | "MapDelete" | "MapPatch" | "HandleFunc" | "Handle" | "websocket")
}

fn first_text(cx: &Cx, args: &[NodeId]) -> Option<String> {
    let a = *args.first()?;
    (cx.kind(a) == Kind::Literal && matches!(cx.t.node(a).op, Op::Str | Op::Symbol)).then(|| cx.text(a).trim_matches(['"', '\'', '`', ':']).to_owned())
}

/// Does `f` answer with elements of a page?
fn draws(cx: &Cx, f: NodeId) -> bool {
    let t = cx.t;
    let tag = |id: NodeId| cx.text(id).trim_start_matches(['(', ' ', '\n', '\t']).starts_with('<');
    let body = t.child(f, Role::Body);
    body.is_some_and(|b| cx.kind(b) != Kind::Block && tag(b)) || t.subtree(f).any(|n| cx.kind(n) == Kind::Return && t.child(n, Role::Value).is_some_and(|v| tag(v) || cx.kind(v) == Kind::If && t.children(v).any(tag)))
}

/// What runs `f`, by what is written on it and where it stands.
pub fn of(cx: &Cx, f: NodeId, name: &str, path: &str) -> Vec<Start> {
    let t = cx.t;
    let p = path.to_ascii_lowercase().replace('\\', "/");
    let file = p.rsplit('/').next().unwrap_or("");
    let mut out: Vec<Start> = Vec::new();
    if let Passed::Start(s) = passed(cx, f) {
        out.push(s);
    }
    for d in t.with_role(f, Role::Decorator) {
        out.extend(decorated(cx, d));
    }
    let class = cx.above(f).find(|a| cx.kind(*a) == Kind::Class);
    let bases: String = class.map(|c| t.with_role(c, Role::Base).map(|b| cx.text(b)).collect::<Vec<_>>().join(" ")).unwrap_or_default();
    let class_name = class.map_or("", |c| t.name(c));
    let params: Vec<&str> = t.with_role(f, Role::Param).map(|x| t.name(x)).collect();
    let types: String = t.with_role(f, Role::Param).filter_map(|x| t.child(x, Role::Type)).map(|x| t.name(x).to_owned() + " ").collect();
    let dir = |d: &str| p.starts_with(&format!("{d}/")) || p.contains(&format!("/{d}/"));
    let member = class.is_some();
    let action = |said: &str| start(When::Request, said.to_owned());
    if out.is_empty() {
        match t.lang {
            Lang::Python => {
                let http = name.strip_prefix("do_").is_some_and(|v| v.chars().all(|c| c.is_ascii_uppercase()));
                let of_view = ["View", "ViewSet", "APIView", "Resource", "MethodView", "RequestHandler", "HTTPEndpoint"].iter().any(|b| bases.contains(b));
                let verbs = matches!(name, "get" | "post" | "put" | "patch" | "delete" | "list" | "retrieve" | "create" | "update" | "partial_update" | "destroy" | "get_queryset" | "get_context_data" | "dispatch" | "form_valid");
                let view = !member && params.first() == Some(&"request") && (file.contains("view") || dir("views") || file.contains("route") || dir("api"));
                if http {
                    out.push(action(&name[3..]));
                } else if of_view && verbs || view {
                    out.push(action(name));
                } else if bases.contains("Middleware") && matches!(name, "__call__" | "dispatch" | "process_request" | "process_response") {
                    out.push(action("every request"));
                }
            }
            Lang::JavaScript | Lang::TypeScript => {
                let route = matches!(file.split('.').next(), Some("route")) && verb(name) && name.chars().all(char::is_uppercase);
                let page = dir("pages/api") && (name == "handler" || t.node(cx.up[f as usize]).is(flag::DEFAULT) || t.node(f).is(flag::DEFAULT));
                let load = matches!(name, "getServerSideProps" | "loader") && !member || name == "load" && file.starts_with("+page");
                let handed = matches!(params[..], ["req" | "request" | "_req", "res" | "response" | "reply" | "h", ..]) || types.contains("NextRequest") || types.contains("Request ") && types.contains("Response");
                if route || page || load || handed {
                    out.push(action(if name.is_empty() { "a request" } else { name }));
                } else if name.chars().next().is_some_and(char::is_uppercase) && draws(cx, f) || name == "render" && bases.contains("Component") {
                    let who = if name == "render" { class_name } else { name };
                    out.push(start(When::Render, who));
                }
            }
            Lang::Ruby => {
                if dir("controllers") && member {
                    out.push(action(&format!("{class_name}#{name}")));
                } else if member && name == "perform" && (dir("jobs") || dir("workers") || dir("sidekiq") || bases.contains("Job")) {
                    out.push(start(When::Job, class_name));
                } else if dir("channels") && member {
                    out.push(start(When::Message, format!("{class_name}#{name}")));
                }
            }
            Lang::Php => {
                if (dir("controllers") || class_name.ends_with("Controller")) && member && !name.starts_with("__") {
                    out.push(action(&format!("{class_name}::{name}")));
                } else if dir("middleware") && name == "handle" {
                    out.push(action("every request"));
                } else if name == "handle" && (dir("jobs") || dir("listeners")) {
                    out.push(start(When::Job, class_name));
                } else if name == "render" && (bases.contains("Component") || dir("livewire")) {
                    out.push(action(class_name));
                }
            }
            Lang::Go => {
                if ["http.ResponseWriter", "gin.Context", "echo.Context", "fiber.Ctx", "web.Context"].iter().any(|x| types.contains(x)) {
                    out.push(action(if name.is_empty() { "a request" } else { name }));
                }
            }
            Lang::CSharp => {
                let public = !t.node(f).is(flag::PRIVATE);
                if (bases.contains("Controller") || class_name.ends_with("Controller")) && public && !t.node(f).is(flag::CONSTRUCTOR) || bases.contains("PageModel") && name.starts_with("On") {
                    out.push(action(&format!("{class_name}.{name}")));
                } else if bases.contains("Hub") {
                    out.push(start(When::Message, format!("{class_name}.{name}")));
                }
            }
            Lang::Java | Lang::Kotlin => {
                match name {
                    "onDraw" | "doFrame" | "dispatchDraw" => out.push(start(When::Frame, name)),
                    "onBindViewHolder" | "onSensorChanged" | "onScrolled" | "onTextChanged" | "afterTextChanged" => out.push(start(When::Input, name)),
                    "onReceive" | "onMessageReceived" | "onMessage" | "onAccessibilityEvent" | "onNotificationPosted" if member => out.push(start(When::Message, format!("`{name}`"))),
                    "doGet" | "doPost" if member => out.push(action(name)),
                    _ => {}
                }
            }
            Lang::Swift => out.extend(super::swift::starts(cx, f, name, class_name, &bases)),
            _ => {}
        }
        if t.lang == Lang::CSharp && member && out.is_empty() {
            let game = ["MonoBehaviour", "NetworkBehaviour", "Node", "GameComponent"].iter().any(|b| bases.contains(b)) && matches!(name, "Update" | "FixedUpdate" | "LateUpdate" | "OnGUI" | "_Process" | "_PhysicsProcess" | "Draw");
            if game || matches!(name, "OnRender" | "OnPaint") {
                out.push(start(When::Frame, name));
            }
        }
        // The two halves of a program in a terminal, drawn at each message.
        if t.lang == Lang::Go && member | types.is_empty() && matches!(name, "View" | "Update") && cx.src.contains("charmbracelet/bubbletea") {
            out.push(start(When::Render, name));
        }
    }
    if out.is_empty() && name == "main" && !member {
        out.push(start(When::Once, "main"));
    }
    out
}

fn decorated(cx: &Cx, d: NodeId) -> Option<Start> {
    let t = cx.t;
    let full = t.name(d).trim_start_matches(['@', '#', '[']).to_owned();
    let last = full.rsplit(['.', ':']).next().unwrap_or("").to_owned();
    let args: Vec<NodeId> = t.with_role(d, Role::Arg).collect();
    let said = first_text(cx, &args).unwrap_or_default();
    let text = cx.text(d);
    if last == "Composable" {
        return Some(start(When::Render, "a composable"));
    }
    if let Some(v) = last.strip_suffix("Mapping").filter(|v| matches!(*v, "Get" | "Post" | "Put" | "Delete" | "Patch" | "Request")) {
        return Some(start(When::Request, format!("{} {said}", v.to_ascii_uppercase()).trim().to_owned()));
    }
    let web = |v: &str| start(When::Request, format!("{} {said}", v.to_ascii_uppercase()).trim().to_owned());
    if matches!(last.as_str(), "scheduled_job" | "repeat_every" | "periodic_task" | "Cron" | "Interval" | "Scheduled" | "interval" | "on_schedule" | "loop") {
        return Some(start(When::Timer(period(cx, &args, text)), full));
    }
    if matches!(last.as_str(), "shared_task" | "task" | "actor" | "job" | "db_task" | "db_periodic_task") {
        return Some(start(When::Job, last));
    }
    if matches!(last.as_str(), "command" | "event" | "message" | "listener" | "hybrid_command" | "slash_command" | "callback_query" | "message_handler" | "on_message" | "receiver" | "on_event" | "OnEvent" | "MessagePattern" | "EventPattern" | "SubscribeMessage") && full.contains(['.', 'O', 'P', 'S']) | (last == "receiver") {
        // `@click.command()` is typed once.
        let typed = full.starts_with("click") || full.starts_with("cli") || full.starts_with("typer") || said == "startup" || said == "shutdown";
        return Some(if typed { start(When::Once, full) } else { start(When::Message, full) });
    }
    let dotted = full.contains('.') || full.contains("::");
    if verb(&last) && (dotted && !args.is_empty() || matches!(last.as_str(), "Get" | "Post" | "Put" | "Patch" | "Delete") || t.lang == Lang::Rust) || matches!(last.as_str(), "api_view" | "action" | "require_http_methods" | "require_GET" | "require_POST" | "login_required" | "csrf_exempt" | "callback" | "Query" | "Mutation" | "Resolver" | "field") && last != "field" || last.starts_with("Http") && matches!(&last[4..], "Get" | "Post" | "Put" | "Delete" | "Patch") {
        return Some(web(if last == "route" { "" } else { &last }));
    }
    None
}

/// Does the function around start itself again through `id`, its own name or a
/// lambda that calls it?
pub(super) fn again(cx: &Cx, id: NodeId) -> bool {
    let t = cx.t;
    let mut names: Vec<&str> = if cx.kind(id) == Kind::Function { t.subtree(id).filter_map(|n| cx.called(n)).map(|c| c.name).collect() } else { vec![t.name(id)] };
    // Through what those functions call, or hand to a scheduler again.
    for _ in 0..4 {
        fn add<'x>(n: &'x str, names: &[&str], more: &mut Vec<&'x str>) {
            if !names.contains(&n) && !more.contains(&n) {
                more.push(n);
            }
        }
        let mut more: Vec<&str> = Vec::new();
        for f in t.functions() {
            let up = cx.up[f as usize];
            let held = if matches!(cx.kind(up), Kind::Let | Kind::Assign) { t.child(up, Role::Target).map_or("", |x| t.name(x)) } else { "" };
            if ![t.name(f), held].iter().any(|n| !n.is_empty() && names.contains(n)) {
                continue;
            }
            for n in t.subtree(f) {
                let Some(c) = cx.called(n) else { continue };
                add(c.name, &names, &mut more);
                if matches!(c.name, "requestAnimationFrame" | "setTimeout" | "setInterval" | "requestIdleCallback" | "setImmediate" | "queueMicrotask") {
                    for a in &c.args {
                        for m in t.subtree(*a).filter(|m| cx.kind(*m) == Kind::Name) {
                            add(t.name(m), &names, &mut more);
                        }
                    }
                }
            }
        }
        if more.is_empty() {
            break;
        }
        names.extend(more);
    }
    cx.above(id).filter(|a| cx.kind(*a) == Kind::Function).any(|f| {
        let up = cx.up[f as usize];
        let held = if matches!(cx.kind(up), Kind::Let | Kind::Assign) { t.child(up, Role::Target).map_or("", |x| t.name(x)) } else { "" };
        [t.name(f), held].iter().any(|n| !n.is_empty() && names.contains(n))
    })
}

/// The conditions that `call` stands behind in `stop`, nearest first, each
/// with whether it holds there: a test around it, or a test before it in
/// the same block that leaves `stop` (what follows runs while it does not).
fn gate(cx: &Cx, call: NodeId, stop: NodeId) -> Vec<(NodeId, bool)> {
    let t = cx.t;
    let mut out = Vec::new();
    let mut from = call;
    for a in cx.above(call) {
        if a == stop {
            break;
        }
        if cx.kind(a) == Kind::Block {
            for s in t.children(a) {
                if s >= from {
                    break;
                }
                if cx.kind(s) != Kind::If {
                    continue;
                }
                let leaves = |b: NodeId| {
                    t.subtree(b).any(|n| {
                        if !matches!(cx.kind(n), Kind::Return | Kind::Throw | Kind::Break | Kind::Continue) {
                            return false;
                        }
                        if cx.above(n).find(|x| cx.kind(*x) == Kind::Function) != Some(stop) {
                            return false;
                        }
                        matches!(cx.kind(n), Kind::Return | Kind::Throw) || cx.above(n).take_while(|x| *x != stop).all(|x| cx.kind(x) != Kind::Loop && !(cx.kind(n) == Kind::Break && cx.kind(x) == Kind::Switch))
                    })
                };
                let then_leaves = t.child(s, Role::Then).is_some_and(|b| leaves(b));
                let else_leaves = t.child(s, Role::Else).is_some_and(|b| leaves(b));
                if (then_leaves || else_leaves) && t.child(s, Role::Cond).is_some_and(|c| !out.iter().any(|(x, _)| *x == c)) {
                    // A branch that leaves: what follows stands on the other side.
                    out.push((t.child(s, Role::Cond).unwrap_or(s), else_leaves && !then_leaves));
                }
            }
        }
        let cond = match cx.kind(a) {
            Kind::If if t.node(from).role != Role::Cond => t.child(a, Role::Cond).map(|c| (c, t.node(from).role != Role::Else)),
            Kind::Switch if !matches!(t.node(from).role, Role::Subject | Role::Cond) => t.child(a, Role::Subject).or_else(|| t.child(a, Role::Cond)).map(|c| (c, true)),
            Kind::Binary if matches!(t.node(a).op, Op::And | Op::Or) && t.node(from).role == Role::Right => t.child(a, Role::Left).map(|c| (c, t.node(a).op == Op::And)),
            _ => None,
        };
        if cond.is_some_and(|(c, _)| !out.iter().any(|(x, _)| *x == c)) {
            out.push(cond.unwrap_or((a, true)));
        }
        from = a;
    }
    out
}

/// A plain name, or its denial: a flag that guards a frame ask.
fn flag_cond(cx: &Cx, cond: NodeId) -> bool {
    let t = cx.t;
    let plain = |id: NodeId| matches!(cx.kind(cx.bare(id)), Kind::Name | Kind::Member);
    let cond = cx.bare(cond);
    plain(cond) || cx.kind(cond) == Kind::Unary && t.node(cond).op == Op::Not && t.child(cond, Role::Value).is_some_and(plain)
}

/// The condition the other way round: `!x` is `x`, `a == b` is `a != b`.
fn other_way(cx: &Cx, cond: NodeId) -> Option<String> {
    let t = cx.t;
    fn parens(s: &str) -> &str { let s = s.trim(); s.strip_prefix('(').and_then(|x| x.strip_suffix(')')).unwrap_or(s) }
    let cond = cx.bare(cond);
    if cx.kind(cond) == Kind::Unary && t.node(cond).op == Op::Not {
        return t.child(cond, Role::Value).map(|v| parens(cx.text(v)).to_owned());
    }
    if cx.kind(cond) != Kind::Binary {
        return None;
    }
    let flipped = match t.node(cond).op {
        Op::Eq => "!=",
        Op::Ne => "==",
        Op::Lt => ">=",
        Op::Le => ">",
        Op::Gt => "<=",
        Op::Ge => "<",
        _ => return None,
    };
    let (l, r) = (t.child(cond, Role::Left)?, t.child(cond, Role::Right)?);
    // Strict where the source is: `a === b` is `a !== b`.
    let between = cx.t.node(l).end as usize - cx.t.node(cond).start as usize..(cx.t.node(r).start.saturating_sub(cx.t.node(cond).start)) as usize;
    let strict = cx.text(cond).get(between).is_some_and(|op| op.contains("===") || op.contains("!=="));
    let strict = if strict { "=" } else { "" };
    Some(format!("{} {flipped}{strict} {}", parens(cx.text(l)), parens(cx.text(r))))
}

/// The condition under which what runs `id` asks for the next frame again,
/// when the ask stands behind one in the function that asks. A condition
/// that does not hold there and cannot be written the other way ends in
/// `does not hold`, for the reader in `alerts`.
fn frame_while(cx: &Cx, id: NodeId) -> Option<String> {
    let t = cx.t;
    for f in cx.above(id).filter(|a| cx.kind(*a) == Kind::Function) {
        let up = cx.up[f as usize];
        let held = if matches!(cx.kind(up), Kind::Let | Kind::Assign) { t.child(up, Role::Target).map_or("", |x| t.name(x)) } else { "" };
        let names = [t.name(f), held];
        if names.iter().all(|n| n.is_empty()) {
            continue;
        }
        for n in t.subtree(f) {
            let Some(c) = cx.called(n).filter(|c| c.name == "requestAnimationFrame") else { continue };
            let Some(arg) = c.args.first().copied() else { continue };
            if !t.subtree(arg).any(|m| cx.kind(m) == Kind::Name && names.contains(&t.name(m))) {
                continue;
            }
            return gate(cx, n, f).into_iter().next().map(|(cond, holds)| {
                if holds {
                    crate::size::short(cx.text(cond))
                } else if let Some(s) = other_way(cx, cond) {
                    crate::size::short(&s)
                } else {
                    format!("{} does not hold", crate::size::short(cx.text(cond)))
                }
            });
        }
    }
    None
}

/// The event that keeps asking around the call `call`, when it is one that goes on.
fn frequent(cx: &Cx, call: NodeId) -> Option<String> {
    let t = cx.t;
    let often = |e: &str| {
        let l = e.to_ascii_lowercase();
        ["scroll", "move", "wheel", "resize", "drag"].iter().any(|w| l.contains(w)) && !l.contains("end") && !l.contains("start")
    };
    let by_name = |name: &str| -> Option<String> {
        if name.is_empty() {
            return None;
        }
        for listener in ["addEventListener", "addListener", "on", "listen", "bind"] {
            for at in cx.calls_of(listener) {
                let Some(c) = cx.called(at) else { continue };
                let Some(event) = first_text(cx, &c.args).filter(|e| often(e)) else { continue };
                if c.args.iter().any(|a| cx.names_in(*a).iter().any(|n| n == name)) {
                    return Some(event.to_ascii_lowercase());
                }
            }
        }
        // `onScroll={handler}` in a page, `onScroll: handler` in a table.
        for n in 0..t.nodes.len() as NodeId {
            if !matches!(cx.kind(n), Kind::NamedArg | Kind::Entry) {
                continue;
            }
            let Some(event) = t.name(n).strip_prefix("on").filter(|e| often(e)) else { continue };
            let v = t.child(n, Role::Value).unwrap_or(n);
            if cx.names_in(v).iter().any(|x| x == name) {
                return Some(event.to_ascii_lowercase());
            }
        }
        None
    };
    for f in cx.above(call).filter(|a| cx.kind(*a) == Kind::Function) {
        let (mut at, mut up) = (f, cx.up[f as usize]);
        if matches!(cx.kind(up), Kind::NamedArg | Kind::Entry) {
            let event = t.name(up).strip_prefix("on").filter(|e| often(e)).map(|e| e.to_ascii_lowercase());
            if let Some(event) = event {
                if gate(cx, call, f).iter().any(|(c, _)| !flag_cond(cx, *c)) {
                    return None;
                }
                return Some(event);
            }
            (at, up) = (up, cx.up[up as usize]);
        }
        if let Some(c) = cx.called(up).filter(|_| t.node(at).role == Role::Arg) {
            if let Some(event) = first_text(cx, &c.args).filter(|e| often(e)) {
                if gate(cx, call, f).iter().any(|(c, _)| !flag_cond(cx, *c)) {
                    return None;
                }
                return Some(event.to_ascii_lowercase());
            }
        }
        let held = if matches!(cx.kind(cx.up[f as usize]), Kind::Let | Kind::Assign) { t.child(cx.up[f as usize], Role::Target).map_or("", |x| t.name(x)) } else { "" };
        let name = if t.name(f).is_empty() { held } else { t.name(f) };
        if let Some(event) = by_name(name) {
            if gate(cx, call, f).iter().any(|(c, _)| !flag_cond(cx, *c)) {
                return None;
            }
            return Some(event);
        }
    }
    None
}

/// An event of a page, as `onclick` names it.
fn dom_event(name: &str) -> bool {
    matches!(
        name,
        "click" | "dblclick" | "mousedown" | "mouseup" | "mousemove" | "mouseover" | "mouseout" | "mouseenter" | "mouseleave" | "contextmenu" | "keydown" | "keyup" | "keypress" | "input" | "change" | "submit" | "reset" | "focus" | "blur" | "focusin" | "focusout" | "scroll" | "resize" | "wheel" | "drag" | "dragstart" | "dragend" | "dragover" | "dragenter" | "dragleave" | "drop" | "touchstart" | "touchmove" | "touchend" | "touchcancel" | "pointerdown" | "pointerup" | "pointermove" | "pointerenter" | "pointerleave" | "pointerover" | "pointerout" | "pointercancel" | "gotpointercapture" | "lostpointercapture" | "load" | "error" | "unload" | "beforeunload" | "hashchange" | "popstate" | "storage" | "message" | "online" | "offline" | "animationstart" | "animationend" | "animationiteration" | "animationcancel" | "transitionstart" | "transitionend" | "transitioncancel" | "select" | "selectionchange" | "copy" | "cut" | "paste" | "play" | "pause" | "ended" | "waiting" | "playing" | "seeking" | "seeked" | "timeupdate" | "volumechange" | "ratechange" | "durationchange" | "loadeddata" | "loadedmetadata" | "canplay" | "canplaythrough" | "stalled" | "suspend" | "abort" | "progress" | "invalid" | "search" | "toggle" | "cancel" | "close" | "show" | "hide"
    )
}

/// Does this Python file use a known interface library?
fn gui_python(cx: &Cx) -> bool {
    let t = cx.t;
    const GUI: &[&str] = &["tkinter", "pyqt", "pyside", "kivy", "textual", "nicegui", "streamlit", "flet", "customtkinter", "pysimplegui", "wxpython", "gi.repository", "qtpy"];
    (0..t.nodes.len() as NodeId).any(|n| cx.kind(n) == Kind::Import && GUI.iter().any(|g| t.name(n).to_ascii_lowercase().contains(g)))
}

/// What the call around does with the function that `id` is or names.
pub fn passed(cx: &Cx, id: NodeId) -> Passed {
    let t = cx.t;
    if let Some(p) = (t.lang == Lang::Swift).then(|| super::swift::passed(cx, id)).flatten() {
        return p;
    }
    let mut at = id;
    let mut up = cx.up.get(id as usize).copied().unwrap_or(sci_uast::NONE);
    if up == sci_uast::NONE {
        return Passed::Plain;
    }
    // Through a choice between two values: `dirty ? () => save() : () => {}` given as `onSave`.
    while cx.kind(up) == Kind::If && matches!(t.node(at).role, Role::Then | Role::Else) || cx.kind(up) == Kind::Binary && (t.node(at).role == Role::Right && matches!(t.node(up).op, Op::And | Op::Or | Op::Nullish) || t.node(at).role == Role::Left && matches!(t.node(up).op, Op::Or | Op::Nullish)) {
        at = up;
        up = cx.up.get(up as usize).copied().unwrap_or(sci_uast::NONE);
        if up == sci_uast::NONE {
            return Passed::Plain;
        }
    }
    let mut key = "";
    if cx.kind(up) == Kind::NamedArg || cx.kind(up) == Kind::Entry {
        key = t.name(up);
        at = up;
        up = cx.up[up as usize];
    }
    // A Worker: each handler of the default export is its own start.
    if matches!(t.lang, Lang::JavaScript | Lang::TypeScript) && cx.kind(up) == Kind::Map && matches!(key, "fetch" | "email" | "scheduled" | "queue") {
        if let Some(over) = cx.up.get(up as usize).copied().filter(|o| *o != sci_uast::NONE) {
            if cx.kind(over) == Kind::Let && t.node(over).is(flag::DEFAULT) {
                let when = match key {
                    "fetch" => When::Request,
                    "queue" => When::Job,
                    _ => When::Message,
                };
                return Passed::Start(start(when, key));
            }
        }
    }
    // `onScroll={f}`, `{ onClick: f }`, `ui.on_click = f`. In Python an
    // `on_*` name is a page or screen event only in a file that uses a
    // known interface library, and not when a plain function of the
    // project is given it: there it starts when that function calls it.
    let plain_given = t.lang == Lang::Python && {
        let mut r = up;
        while matches!(cx.kind(r), Kind::NamedArg | Kind::Entry | Kind::Map) {
            let Some(p) = cx.up.get(r as usize).copied().filter(|p| *p != sci_uast::NONE) else { break };
            r = p;
        }
        cx.called(r).is_some_and(|c| super::work::bare_own(cx, r, &c) || super::work::method_own(cx, &c))
    };
    if let Some(event) = key.strip_prefix("on").filter(|e| e.chars().next().is_some_and(|c| c.is_uppercase() || c == '_' || c == ':')).filter(|_| !(t.lang == Lang::Python && (plain_given || !gui_python(cx)))) {
        // A text field changes at each key, a box when it is ticked.
        let tag = cx.text(up);
        let typed = key == "onChange" && ["<input", "<textarea", "<Input", "<TextField", "<Textarea", "<SearchInput"].iter().any(|w| tag.starts_with(w)) && !["checkbox", "radio", "file", "range", "date", "color"].iter().any(|w| tag.contains(&format!("type=\"{w}")));
        let ev = event_start(event.trim_start_matches(['_', ':']), key);
        let once = ev.when == When::Input && is_key(event) && repeat_first(cx, id);
        return Passed::Start(if typed { start(When::Input, "key typed") } else if once { start(When::Act, key) } else { ev });
    }
    // `el("button", { onclick: f })`
    if let Some(event) = key.strip_prefix("on").filter(|e| cx.js() && dom_event(e)) {
        return Passed::Start(event_start(event, key));
    }
    // `timer.Elapsed += OnTick`
    if t.lang == Lang::CSharp && cx.kind(up) == Kind::Assign && t.node(at).role == Role::Value {
        let event = t.child(up, Role::Target).map_or("", |x| t.name(x));
        if matches!(event, "Tick" | "Elapsed") {
            return Passed::Start(start(When::Timer(0.0), event));
        }
    }
    // `b.onclick = f`: kept on the page, run by its event, not here.
    if cx.js() && cx.kind(up) == Kind::Assign && t.node(up).op == Op::None && t.node(at).role == Role::Value {
        if let Some(target) = t.child(up, Role::Target).filter(|x| matches!(cx.kind(*x), Kind::Member | Kind::Index)) {
            let name = if cx.kind(target) == Kind::Member { t.name(target) } else { "" };
            let ev = name.strip_prefix("on").map(|e| e.to_ascii_lowercase()).filter(|e| dom_event(e));
            if let Some(ev) = ev {
                return Passed::Start(event_start(&ev, &ev));
            }
            return Passed::Never;
        }
    }
    let Some(c) = cx.called(up).filter(|_| matches!(t.node(at).role, Role::Arg)) else { return Passed::Plain };
    let recv = c.recv.map(|r| cx.text(r)).unwrap_or("");
    let last = recv.rsplit(['.', ')', '>', ':', '$']).find(|s| !s.is_empty()).unwrap_or(recv).to_ascii_lowercase();
    match c.name {
        "requestAnimationFrame" => {
            if again(cx, id) {
                return Passed::Start(match frame_while(cx, id) {
                    Some(said) => start(When::FrameWhile, said),
                    None => start(When::Frame, "each frame"),
                });
            }
            // One ask runs it once, at the next frame: while a lasting event asks again, at most once a frame.
            return match frequent(cx, up) { Some(event) => Passed::Start(start(When::FrameOnce, event)), None => Passed::Never };
        }
        "setInterval" => return Passed::Start(start(When::Timer(c.args.get(1).map_or(0.0, |a| seconds(cx, *a, 0.001))), "setInterval")),
        "useInterval" => return Passed::Start(start(When::Timer(c.args.get(1).map_or(0.0, |a| seconds(cx, *a, 0.001))), "useInterval")),
        "useFrame" | "useAnimationFrame" => return Passed::Start(start(When::Frame, "each frame")),
        "useEffect" | "useLayoutEffect" | "useInsertionEffect" => {
            // Without its list it runs after each render.
            return if c.args.len() > 1 { Passed::Once } else { Passed::Plain };
        }
        // `LaunchedEffect(key)`, `pointerInput(key)`: they run when the key
        // changes, not at each render. A tap runs what `clickable` is given.
        "LaunchedEffect" | "pointerInput" => return Passed::Once,
        "clickable" => return Passed::Start(start(When::Act, "clickable")),
        "useMemo" | "useState" | "useRef" | "useReducer" | "useImperativeHandle" | "computed" | "createMemo" => return Passed::Once,
        // `function poll() { …; setTimeout(poll, 1000) }`
        "setTimeout" | "after" | "postDelayed" | "call_later" if again(cx, id) => {
            let unit = if c.name == "call_later" { 1.0 } else { 0.001 };
            return Passed::Start(start(When::Timer(c.args.iter().filter(|a| **a != at).map(|a| seconds(cx, *a, unit)).find(|s| *s > 0.0).unwrap_or(0.0)), c.name));
        }
        "set_interval" | "addPeriodicTask" | "add_periodic_task" => return Passed::Start(start(When::Timer(c.args.iter().filter(|a| **a != at).map(|a| seconds(cx, *a, 1.0)).find(|s| *s > 0.0).unwrap_or(0.0)), c.name)),
        "scheduleAtFixedRate" | "scheduleWithFixedDelay" | "fixedRateTimer" => {
            let text = cx.text(up);
            let unit = if text.contains("SECONDS") && !text.contains("MILLISECONDS") { 1.0 } else if text.contains("MINUTES") { 60.0 } else if text.contains("HOURS") { 3600.0 } else { 0.001 };
            return Passed::Start(start(When::Timer(c.args.iter().filter(|a| **a != at).map(|a| seconds(cx, *a, unit)).filter(|s| *s > 0.0).last().unwrap_or(0.0)), c.name));
        }
        "Timer" if t.lang == Lang::CSharp && c.args.len() > 3 => return Passed::Start(start(When::Timer(seconds(cx, c.args[3], 0.001)), "Timer")),
        "watch" | "watchFile" if matches!(last.as_str(), "fs" | "chokidar") => return Passed::Start(start(When::Message, "change of a file")),
        "useInput" => return Passed::Start(start(When::Input, "key")),
        "useCallback" | "memo" | "forwardRef" | "lazy" | "addErrback" | "setTimeout" | "queueMicrotask" | "setImmediate" | "requestIdleCallback" | "waitUntil" => return Passed::Never,
        // `routes!(list)`: a macro of routes registers it; it does not run it.
        "routes" if t.node(up).is(flag::MACRO) => return Passed::Start(start(When::Request, first_text(cx, &c.args).unwrap_or_default())),
        // Only registered here: `server.tool("list", async () => …)`.
        "tool" | "addTool" | "prompt" | "resource" | "action" | "handle" | "setRequestHandler" | "onCall" | "respond" | "route" if cx.kind(id) == Kind::Function || c.name.starts_with("set") => {
            let named = first_text(cx, &c.args).map_or(String::new(), |n| format!(" `{n}`"));
            return Passed::Start(start(When::Message, format!("{}{named}", c.name)));
        }
        n if n.starts_with("register") && first_text(cx, &c.args).is_some() => return Passed::Start(start(When::Message, format!("`{}`", first_text(cx, &c.args).unwrap_or_default()))),
        // `_memo(key, lambda: build())`
        n if remembers(n) => return Passed::Once,
        n if n.starts_with("subscribe") || n.starts_with("observe") || n.starts_with("watch") || n.starts_with("register") || n.starts_with("debounce") || n.starts_with("throttle") => return Passed::Never,
        "add_job" | "schedule" | "scheduleJob" | "AddFunc" | "add_task" if last.contains("sched") || last.contains("cron") || c.name != "add_task" && c.args.len() > 1 && last != "schedule" => {
            return Passed::Start(start(When::Timer(period(cx, &c.args, cx.text(up))), c.name));
        }
        "do" if recv.contains("every(") => return Passed::Start(start(When::Timer(every(recv)), "schedule")),
        "CronJob" | "cron" => return Passed::Start(start(When::Timer(period(cx, &c.args, cx.text(up))), "cron")),
        "Worker" | "process" | "add_worker" if t.node(up).is(flag::NEW) || last.contains("queue") => return Passed::Start(start(When::Job, format!("a job of {}", first_text(cx, &c.args).unwrap_or_else(|| "the queue".into())))),
        "addEventListener" | "addListener" | "on" | "bind" | "listen" => {
            let event = first_text(cx, &c.args).unwrap_or_default();
            if !event.is_empty() {
                let page = c.name == "addEventListener" || last.starts_with("window") || last.starts_with("document");
                let quiet = matches!(event.as_str(), "error" | "exit" | "close" | "SIGINT" | "SIGTERM" | "uncaughtException" | "unhandledRejection" | "finish" | "end" | "ready" | "open" | "connect" | "listening" | "load" | "DOMContentLoaded");
                let ev = event_start(&event, &event);
                let once = ev.when == When::Input && is_key(&event) && repeat_first(cx, id);
                return if quiet { Passed::Start(start(When::Act, event)) } else if page && !event.contains(['-', ':']) { Passed::Start(if once { start(When::Act, event) } else { ev }) } else { Passed::Start(start(When::Message, format!("`{event}`"))) };
            }
        }
        // `addAppStateListener(save)`
        n if n.len() > 11 && n.starts_with("add") && n.ends_with("Listener") => return Passed::Start(start(When::Message, format!("`{}`", &n[3..n.len() - 8]))),
        "query" | "mutation" | "subscription" if recv.contains("rocedure") || recv.ends_with(')') && cx.kind(id) == Kind::Function => return Passed::Start(start(When::Request, c.name)),
        "fetch" | "remember" | "get_or_set" | "getOrSet" | "cached" | "unstable_cache" | "wrap" | "rememberForever" if last.contains("cache") || c.name.contains("cache") => return Passed::Once,
        _ => {}
    }
    let site = first_text(cx, &c.args);
    let server = matches!(last.as_str(), "app" | "router" | "server" | "api" | "fastify" | "routes" | "route" | "http" | "mux" | "r" | "e" | "g" | "group" | "web" | "bp" | "blueprint" | "hono" | "engine") || last.ends_with("router") || last.ends_with("routes") || last.ends_with("app") || last.ends_with("api") || last.ends_with("group") || last.ends_with("mux");
    if verb(c.name) && server && site.as_ref().is_some_and(|s| s.starts_with(['/', '*', ':']) || s.is_empty() || t.lang == Lang::Php) {
        return Passed::Start(start(When::Request, format!("{} {}", c.name.to_ascii_uppercase(), site.unwrap_or_default())));
    }
    if c.name == "use" && server {
        return Passed::Start(start(When::Request, "every request"));
    }
    // `.route("/x", get(handler))`: the route stands on the call around the verb.
    if t.lang == Lang::Rust && verb(c.name) && c.recv.is_none() || t.lang == Lang::Python && matches!(c.name, "path" | "re_path" | "url" | "Route" | "add_url_rule" | "add_api_route") {
        let said = match &site {
            Some(s) => format!("/{}", s.trim_start_matches('/')),
            None => {
                let parent = cx.up[up as usize];
                let path = (parent != sci_uast::NONE).then(|| cx.called(parent)).flatten().and_then(|p| first_text(cx, &p.args));
                path.map_or_else(|| c.name.to_owned(), |p| format!("{} /{}", c.name.to_ascii_uppercase(), p.trim_start_matches('/')))
            }
        };
        return Passed::Start(start(When::Request, said));
    }
    if matches!(c.name, "command" | "hears" | "action" | "event" | "message") && (last.contains("bot") || last == "app") {
        return Passed::Start(start(When::Message, format!("{}.{}", last, c.name)));
    }
    // `{ onclick: run(() => show(id)) }`: an event is given a function, so `run` wraps this one.
    if cx.js() && cx.kind(id) == Kind::Function && c.recv.is_none() {
        let over = cx.up[up as usize];
        if over != sci_uast::NONE && matches!(cx.kind(over), Kind::Entry | Kind::NamedArg | Kind::Assign) {
            if let Passed::Start(s) = passed(cx, up) {
                return Passed::Start(s);
            }
        }
    }
    Passed::Plain
}

/// A key event that repeats while the key is held.
fn is_key(event: &str) -> bool {
    let e = event.to_ascii_lowercase();
    e.contains("keydown") || e.contains("keypress")
}

/// Does the handler `id` gives first return when a key is held down?
/// It then runs once for each key, not while the key repeats.
fn repeat_first(cx: &Cx, id: NodeId) -> bool {
    let t = cx.t;
    let mut funs: Vec<NodeId> = Vec::new();
    if cx.kind(id) == Kind::Function {
        funs.push(id);
    } else {
        let name = t.name(id);
        if !name.is_empty() {
            funs.extend(t.functions().filter(|f| t.name(*f) == name));
            for n in 0..t.nodes.len() as NodeId {
                if matches!(cx.kind(n), Kind::Let | Kind::Assign) && t.child(n, Role::Target).is_some_and(|x| t.name(x) == name) {
                    if let Some(v) = t.child(n, Role::Value).filter(|v| cx.kind(cx.bare(*v)) == Kind::Function) {
                        funs.push(cx.bare(v));
                    }
                }
            }
        }
    }
    funs.iter().any(|f| {
        let held = (|| {
            let Some(body) = t.child(*f, Role::Body) else { return false };
            let stmt = if cx.kind(body) == Kind::Block { t.children(body).next() } else { Some(body) };
            let Some(stmt) = stmt.filter(|s| cx.kind(*s) == Kind::If) else { return false };
            let (Some(cond), Some(then)) = (t.child(stmt, Role::Cond), t.child(stmt, Role::Then)) else { return false };
            t.subtree(cond).any(|n| t.name(n) == "repeat" && matches!(cx.kind(n), Kind::Member | Kind::Name))
                && t.subtree(then).any(|n| cx.kind(n) == Kind::Return && cx.above(n).find(|a| cx.kind(*a) == Kind::Function) == Some(*f))
        })();
        held || key_only(cx, *f)
    })
}

/// Does the handler `f` do its work only for Enter or Space?
/// It returns, or does nothing, unless one of those keys is pressed.
fn key_only(cx: &Cx, f: NodeId) -> bool {
    let t = cx.t;
    let Some(body) = t.child(f, Role::Body) else { return false };
    let mut calls = 0;
    for n in t.subtree(body) {
        if cx.above(n).find(|a| cx.kind(*a) == Kind::Function) != Some(f) {
            continue;
        }
        let Some(c) = cx.called(n) else { continue };
        if c.name == "preventDefault" {
            continue;
        }
        calls += 1;
        if !key_guarded(cx, n, f) {
            return false;
        }
    }
    calls > 0
}

/// Does `id` name the key of an event: `e.key`, `event.code`, `keyCode`.
fn key_place(cx: &Cx, id: NodeId) -> bool {
    let t = cx.t;
    t.subtree(id).any(|n| matches!(cx.kind(n), Kind::Name | Kind::Member) && matches!(t.name(n), "key" | "code" | "keyCode" | "key_code"))
}

/// Does `id` write Enter or Space: a key name, or its code, 13 or 32.
fn key_lit(cx: &Cx, id: NodeId) -> bool {
    let t = cx.t;
    t.subtree(id).any(|n| {
        if cx.kind(n) != Kind::Literal {
            return false;
        }
        if t.node(n).op == Op::Int {
            return matches!(cx.text(n).replace('_', "").parse::<i64>(), Ok(13 | 32));
        }
        let s = cx.text(n).trim_matches(['"', '\'', '`']);
        s == " " || ["enter", "numpadenter", "space", "spacebar"].iter().any(|w| s.eq_ignore_ascii_case(w))
    })
}

/// Is the call at `call` reached only under a test for Enter or Space?
fn key_guarded(cx: &Cx, call: NodeId, f: NodeId) -> bool {
    let t = cx.t;
    let mut from = call;
    for a in cx.above(call) {
        if a == f {
            break;
        }
        if cx.kind(a) == Kind::If && t.node(from).role == Role::Then && t.child(a, Role::Cond).is_some_and(|c| key_test(cx, c) == Some(true)) {
            return true;
        }
        // `switch (e.key) { case 'Enter': … }`
        if cx.kind(a) == Kind::Switch && t.node(from).role == Role::Case {
            let subject = t.child(a, Role::Subject).or_else(|| t.child(a, Role::Cond));
            if subject.is_some_and(|s| key_place(cx, s)) && t.with_role(from, Role::Pattern).any(|p| key_lit(cx, p)) {
                return true;
            }
        }
        if cx.kind(a) == Kind::Block {
            for s in t.children(a) {
                if s >= from {
                    break;
                }
                if cx.kind(s) != Kind::If {
                    continue;
                }
                let Some(cond) = t.child(s, Role::Cond) else { continue };
                let leaves = |b: Option<NodeId>| b.is_some_and(|b| t.subtree(b).any(|n| matches!(cx.kind(n), Kind::Return | Kind::Throw | Kind::Break | Kind::Continue) && cx.above(n).find(|x| cx.kind(*x) == Kind::Function) == Some(f)));
                if key_test(cx, cond) == Some(false) && leaves(t.child(s, Role::Then)) || key_test(cx, cond) == Some(true) && leaves(t.child(s, Role::Else)) {
                    return true;
                }
            }
        }
        from = a;
    }
    false
}

/// A test on the key, against Enter or Space: `Some(true)` when it holds
/// for such a key, `Some(false)` when it holds for the others.
fn key_test(cx: &Cx, cond: NodeId) -> Option<bool> {
    let t = cx.t;
    let cond = cx.bare(cond);
    match cx.kind(cond) {
        Kind::Unary if t.node(cond).op == Op::Not => t.child(cond, Role::Value).and_then(|v| key_test(cx, v)).map(|b| !b),
        Kind::Binary => {
            let keys = |id: NodeId| key_place(cx, id) && key_lit(cx, id);
            match t.node(cond).op {
                Op::Eq | Op::Is => keys(cond).then_some(true),
                Op::Ne | Op::IsNot => keys(cond).then_some(false),
                Op::And => {
                    let (l, r) = (t.child(cond, Role::Left)?, t.child(cond, Role::Right)?);
                    match (key_test(cx, l), key_test(cx, r)) {
                        (Some(false), Some(false)) => Some(false),
                        (Some(true), _) | (_, Some(true)) => Some(true),
                        _ => None,
                    }
                }
                Op::Or => {
                    let (l, r) = (t.child(cond, Role::Left)?, t.child(cond, Role::Right)?);
                    match (key_test(cx, l), key_test(cx, r)) {
                        (Some(true), Some(true)) => Some(true),
                        (Some(false), _) | (_, Some(false)) => Some(false),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn event_start(event: &str, said: &str) -> Start {
    let e = event.to_ascii_lowercase();
    let often = ["scroll", "move", "wheel", "resize", "drag", "input", "changetext", "timeupdate", "keydown", "keyup", "keypress", "layout"].iter().any(|w| e.contains(w)) && !e.contains("end") && !e.contains("start") && !e.contains("visibility") && !e.contains("orientation");
    start(if often { When::Input } else { When::Act }, said)
}

/// Seconds between two runs, from the arguments of a scheduler.
fn period(cx: &Cx, args: &[NodeId], text: &str) -> f64 {
    let t = cx.t;
    let mut sum = 0.0;
    for a in args {
        if cx.kind(*a) == Kind::NamedArg || cx.kind(*a) == Kind::Entry {
            let unit = match t.name(*a) {
                "seconds" | "second" => 1.0,
                "minutes" => 60.0,
                "hours" => 3600.0,
                "days" => 86_400.0,
                "milliseconds" | "fixedRate" | "fixedDelay" => 0.001,
                "hour" | "day" | "day_of_week" => return 86_400.0,
                _ => continue,
            };
            sum += t.child(*a, Role::Value).map_or(0.0, |v| seconds(cx, v, unit));
        }
    }
    if sum > 0.0 {
        return sum;
    }
    // `*/5 * * * *`
    for piece in text.split(['"', '\'', '`']) {
        let f: Vec<&str> = piece.split_whitespace().collect();
        if !(5..=6).contains(&f.len()) || !f.iter().all(|x| x.chars().all(|c| c.is_ascii_digit() || "*/,-?".contains(c))) {
            continue;
        }
        let [min, hour, ..] = f[f.len() - 5..] else { continue };
        let step = |x: &str, unit: f64, most: f64| if x == "*" { Some(unit) } else if let Some(n) = x.strip_prefix("*/") { n.parse::<f64>().ok().map(|n| n * unit) } else { Some(most / x.split(',').count() as f64).filter(|_| x.contains(',')) };
        return step(min, 60.0, 3600.0).filter(|_| hour == "*").or_else(|| if hour == "*" { Some(3600.0) } else { step(hour, 3600.0, 86_400.0) }).unwrap_or(86_400.0);
    }
    if let Some(n) = args.iter().find(|a| t.node(**a).op == Op::Int) {
        return seconds(cx, *n, 1.0);
    }
    0.0
}

/// `schedule.every(10).minutes`
fn every(text: &str) -> f64 {
    let n: f64 = text.split_once("every(").and_then(|x| x.1.split(')').next()).and_then(|x| x.trim().parse().ok()).unwrap_or(1.0);
    let unit = [("second", 1.0), ("minute", 60.0), ("hour", 3600.0), ("day", 86_400.0), ("week", 604_800.0)].into_iter().find(|u| text.contains(u.0)).map_or(86_400.0, |u| u.1);
    n * unit
}

/// The length of a pause, 0 when nothing says it. `unit`: seconds of a bare 1.
pub fn seconds(cx: &Cx, id: NodeId, unit: f64) -> f64 {
    fn value(cx: &Cx, id: NodeId, depth: u32) -> Option<f64> {
        let id = cx.bare(id);
        let t = cx.t;
        match cx.kind(id) {
            Kind::Literal => cx.text(id).replace('_', "").trim_end_matches(|c: char| c.is_alphabetic()).parse().ok(),
            Kind::Binary => {
                let (a, b) = (value(cx, t.child(id, Role::Left)?, depth), value(cx, t.child(id, Role::Right)?, depth));
                match t.node(id).op {
                    Op::Mul => Some(a? * b?),
                    Op::Add => Some(a? + b?),
                    Op::Div => Some(a? / b?),
                    _ => None,
                }
            }
            Kind::Name | Kind::Member if depth < 4 => {
                // Go and C# name the unit.
                let known = match t.name(id) {
                    "Second" | "Seconds" => Some(1.0),
                    "Minute" => Some(60.0),
                    "Hour" => Some(3600.0),
                    "Millisecond" => Some(0.001),
                    "Microsecond" => Some(0.000_001),
                    _ => None,
                };
                if known.is_some() {
                    return known;
                }
                let defs = cx.defs(id);
                let d = defs.first()?;
                match d.how {
                    How::Set if defs.len() == 1 => value(cx, d.value?, depth + 1),
                    How::Param => value(cx, t.child(d.node, Role::Default)?, depth + 1),
                    _ => None,
                }
            }
            Kind::Call => {
                let c = cx.called(id)?;
                let unit = match c.name {
                    "from_secs" | "FromSeconds" | "from_secs_f64" | "from_secs_f32" => 1.0,
                    "from_millis" | "FromMilliseconds" => 0.001,
                    "FromMinutes" => 60.0,
                    "FromHours" => 3600.0,
                    "max" | "min" | "Duration" => return c.args.iter().find_map(|a| value(cx, *a, depth + 1)),
                    _ => return None,
                };
                Some(value(cx, *c.args.first()?, depth + 1)? * unit)
            }
            _ => None,
        }
    }
    let typed = |id: NodeId| ["Second", "Minute", "Hour", "Milli", "Duration", "from_"].iter().any(|w| cx.text(id).contains(w));
    value(cx, id, 0).map_or(0.0, |v| v * if typed(id) { 1.0 } else { unit })
}

fn waits(c: &Called) -> bool {
    matches!(c.name, "sleep" | "Sleep" | "wait" | "Wait" | "usleep" | "Delay" | "delay" | "poll" | "recv" | "receive" | "accept" | "select" | "read_message" | "get_message" | "get_updates" | "getUpdates" | "tick" | "wait_for" | "blpop" | "brpop" | "xread" | "WaitForNextTickAsync" | "receive_message" | "pause" | "timeout" | "setTimeout" | "ReadMessage" | "after")
}

/// A wait for something else to happen, not a pause of a given length:
/// `notify.notified()`, `rx.recv()`, `queue.get()`, `cond.wait()` with no
/// seconds, a `select` on a channel. A `wait` that carries seconds is a
/// pause, or the bound of the wait around it, and stays one.
fn event_wait(cx: &Cx, c: &Called, ms: f64) -> bool {
    let recv = c.recv.map(|r| cx.text(r)).unwrap_or("").to_ascii_lowercase();
    match c.name {
        "notified" | "recv" | "receive" | "receive_message" | "read_message" | "get_message" | "get_updates" | "getUpdates" | "accept" | "blpop" | "brpop" | "xread" | "ReadMessage" | "select" => true,
        "wait" | "Wait" => c.args.iter().rev().map(|a| seconds(cx, *a, ms)).find(|s| *s > 0.0).is_none(),
        "get" | "take" => recv.contains("queue") || recv.rsplit(['.', ':']).next().is_some_and(|p| matches!(p, "queue" | "q")),
        _ => false,
    }
}

/// How a loop that never ends paces its turns: a timer, or each event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pace {
    Timer(f64),
    Event,
}

/// The parameters of the promise executor around `n`, when there is one.
fn promise_params(cx: &Cx, n: NodeId) -> Option<(String, String)> {
    let t = cx.t;
    cx.above(n).find_map(|a| {
        if cx.kind(a) != Kind::Function {
            return None;
        }
        let up = *cx.up.get(a as usize)?;
        let c = cx.called(up)?;
        (c.name == "Promise").then(|| {
            let ps: Vec<String> = t.with_role(a, Role::Param).map(|p| t.name(p).to_owned()).collect();
            (ps.first().cloned().unwrap_or_default(), ps.get(1).cloned().unwrap_or_default())
        })
    })
}

/// A `setTimeout` whose callback only rejects: a bound on the promise it
/// races, not a pause of its own.
fn only_rejects(cx: &Cx, n: NodeId, c: &Called) -> bool {
    let t = cx.t;
    let Some(cb) = c.args.first().copied() else { return false };
    let called: Vec<String> = t.subtree(cb).filter_map(|m| cx.called(m).map(|x| x.name.to_owned())).collect();
    if cx.kind(cb) == Kind::Function {
        let ps: Vec<String> = t.with_role(cb, Role::Param).map(|p| t.name(p).to_owned()).collect();
        if ps.get(1).is_some_and(|p| called.contains(p)) && !ps.first().is_some_and(|p| called.contains(p)) {
            return true;
        }
        if called.iter().any(|x| x.to_ascii_lowercase().contains("reject")) && !called.iter().any(|x| x.to_ascii_lowercase().contains("resolve")) {
            return true;
        }
    }
    if matches!(cx.kind(cb), Kind::Name | Kind::Member) && t.name(cb).to_ascii_lowercase().contains("reject") {
        return true;
    }
    if let Some((res, rej)) = promise_params(cx, n) {
        let has = |name: &str| !name.is_empty() && (cx.kind(cb) == Kind::Function && called.iter().any(|x| x == name) || t.name(cb) == name);
        return has(&rej) && !has(&res);
    }
    false
}

/// A time given to bound another wait, not to sleep itself.
fn bound(cx: &Cx, n: NodeId, c: &Called) -> bool {
    match c.name {
        "WaitAsync" | "CancelAfter" | "WithTimeout" | "withTimeout" => true,
        "timeout" => {
            let recv = c.recv.map_or("", |r| cx.text(r));
            let last = recv.rsplit(['.', ':']).next().unwrap_or(recv);
            last == "AbortSignal" || c.args.iter().any(|a| matches!(cx.kind(cx.bare(*a)), Kind::Call | Kind::Function))
        }
        "wait_for" | "WaitFor" | "waitFor" => c.args.iter().any(|a| matches!(cx.kind(cx.bare(*a)), Kind::Call | Kind::Function)),
        "setTimeout" => only_rejects(cx, n, c),
        _ => false,
    }
}

/// Is this call inside a bound given to another wait, as the delay of a
/// `Task.WhenAny(work, Task.Delay(…))` is?
fn in_bound(cx: &Cx, n: NodeId, loop_node: NodeId) -> bool {
    let mut held = n;
    for a in cx.above(n).take_while(|a| *a != loop_node) {
        if let Some(c) = cx.called(a) {
            if c.name == "WaitAsync" && c.recv == Some(held) {
                return true;
            }
            if c.args.contains(&held) {
                if c.name == "WhenAny" && c.args.len() > 1 {
                    return true;
                }
                if matches!(c.name, "race" | "any") && c.args.len() > 1 && c.recv.is_some_and(|r| cx.text(r).contains("Promise")) {
                    return true;
                }
                if matches!(c.name, "wait_for" | "WaitFor" | "waitFor" | "WithTimeout" | "withTimeout" | "CancelAfter") {
                    return true;
                }
                if c.name == "timeout" && bound(cx, a, &c) {
                    return true;
                }
            }
        }
        held = a;
    }
    false
}

/// A loop that goes on for the life of the program: the pause of each turn.
pub fn pace(cx: &Cx, r: &Repeat) -> Option<Pace> {
    let t = cx.t;
    if cx.kind(r.node) != Kind::Loop {
        return None;
    }
    let ms = match t.lang {
        Lang::JavaScript | Lang::TypeScript | Lang::CSharp => 0.001,
        _ => 1.0,
    };
    if let Some(over) = r.over {
        // `for range ticker.C`, `for await (const _ of setInterval(1000))`
        let ticks = cx.text(over).ends_with(".C") || cx.text(over).contains("time.Tick(");
        return ticks.then(|| {
            let root = cx.text(over).trim_end_matches(".C").to_owned();
            let maker = t.subtree(0).find(|n| cx.called(*n).is_some_and(|c| matches!(c.name, "NewTicker" | "Tick")) && (cx.text(over).contains(cx.text(*n)) || t.child(cx.up[*n as usize], Role::Target).is_some_and(|x| cx.text(x) == root)));
            Pace::Timer(maker.and_then(|m| cx.called(m)).and_then(|c| c.args.first().copied()).map_or(0.0, |a| seconds(cx, a, 1.0)))
        });
    }
    let node = t.node(r.node);
    let forever = match t.child(r.node, Role::Cond) {
        None => matches!(node.op, Op::Infinite | Op::ForC | Op::While),
        Some(c) => {
            let s = cx.text(c).trim_matches(['(', ')', ' ']);
            matches!(s, "True" | "true" | "1") || s.contains("is_set") || ["running", "stop", "alive", "shutdown", "closed", "IsCancellationRequested", "cancelled", "active"].iter().any(|w| s.to_ascii_lowercase().contains(&w.to_ascii_lowercase()))
        }
    };
    if !forever {
        return None;
    }
    let body = t.child(r.node, Role::Body)?;
    // One try after another ends by leaving: it is no life.
    let own = |n: NodeId| cx.above(n).take_while(|a| *a != r.node).all(|a| cx.kind(a) != Kind::Function);
    let sure = |n: NodeId| cx.above(n).take_while(|a| *a != r.node).all(|a| !matches!(cx.kind(a), Kind::If | Kind::Catch | Kind::Case | Kind::Loop | Kind::Function));
    // A `Case` is allowed: a `select` arm that waits for a channel still waits at each turn.
    let sure_event = |n: NodeId| cx.above(n).take_while(|a| *a != r.node).all(|a| !matches!(cx.kind(a), Kind::If | Kind::Catch | Kind::Loop | Kind::Function));
    if t.subtree(body).any(|n| matches!(cx.kind(n), Kind::Return | Kind::Break) && sure(n)) {
        return None;
    }
    // `for { select { case <-ticker.C: … } }`
    if t.lang == Lang::Go {
        let tick = t.subtree(body).filter(|n| own(*n) && t.node(*n).op == Op::Receive).map(|n| cx.text(n).trim_start_matches("<-").trim()).find(|s| s.ends_with(".C") || s.starts_with("time.After(") || s.starts_with("time.Tick("));
        if let Some(s) = tick {
            let maker = t.subtree(0).find(|n| cx.called(*n).is_some_and(|c| matches!(c.name, "NewTicker" | "Tick" | "After")) && (s == cx.text(*n) || t.child(cx.up[*n as usize], Role::Target).is_some_and(|x| cx.text(x) == s.trim_end_matches(".C"))));
            return Some(Pace::Timer(maker.and_then(|m| cx.called(m)).and_then(|c| c.args.first().copied()).map_or(0.0, |a| seconds(cx, a, 1.0))));
        }
    }
    let mut found: Option<f64> = None;
    let mut late: Option<f64> = None;
    let mut event = false;
    for n in t.subtree(body).filter(|n| own(*n)) {
        // `<-ch`: a receive, not a call. A ticker there was handled above.
        if t.node(n).op == Op::Receive && sure_event(n) {
            let s = cx.text(n).trim_start_matches("<-").trim();
            if !(s.ends_with(".C") || s.starts_with("time.After(") || s.starts_with("time.Tick(")) {
                event = true;
            }
            continue;
        }
        let Some(c) = cx.called(n) else { continue };
        if sure_event(n) && event_wait(cx, &c, ms) {
            event = true;
        }
        if !waits(&c) {
            continue;
        }
        // A time that bounds another wait is no pause between two turns.
        if bound(cx, n, &c) || in_bound(cx, n, r.node) {
            continue;
        }
        // `select`, `wait(5)`, `sleep(tick)`: the last number is the pause.
        let s = if t.lang == Lang::Swift { super::swift::pause(cx, &c) } else { c.args.iter().rev().map(|a| seconds(cx, *a, if c.name == "usleep" { 0.000_001 } else if c.name == "sleep" && t.lang == Lang::Php { 1.0 } else { ms })).find(|s| *s > 0.0).unwrap_or(0.0) };
        if cx.above(n).take_while(|a| *a != r.node).any(|a| matches!(cx.kind(a), Kind::Catch | Kind::If)) {
            late = late.or(Some(s));
        } else {
            found = Some(found.map_or(s, |f: f64| f.max(s)));
        }
    }
    // A wait for an event first: a sleep after it only lets events gather,
    // it is not the period of the loop.
    if event {
        return Some(Pace::Event);
    }
    // A guard on the time since the last turn sets the cadence, not the
    // tick a sleep takes while waiting for it.
    if let Some(pause) = guard(cx, body, r.node, ms) {
        // A guard whose number the source does not say still paces the
        // loop: the cadence is unknown, not the sleep's tick.
        return Some(Pace::Timer(pause.unwrap_or(0.0)));
    }
    found.or(late).map(Pace::Timer)
}

/// The pause a time guard puts between turns of this loop, when its body has
/// one: a branch that only goes to the next turn under a test on a difference
/// of times, or the whole rest of the turn under such a test. `Some(None)`:
/// a guard whose number the source does not say. A sleep is then only the
/// tick the guard is checked against.
fn guard(cx: &Cx, body: NodeId, loop_node: NodeId, ms: f64) -> Option<Option<f64>> {
    let t = cx.t;
    let skips = |branch: NodeId| {
        let mut saw = false;
        for n in t.subtree(branch) {
            match cx.kind(n) {
                Kind::Continue if own_turn(cx, n, loop_node) => saw = true,
                Kind::Call | Kind::Return | Kind::Break | Kind::Throw => return false,
                _ => {}
            }
        }
        saw
    };
    for n in t.subtree(body).filter(|n| own_turn(cx, *n, loop_node) && cx.kind(*n) == Kind::If) {
        let Some(cond) = t.child(n, Role::Cond) else { continue };
        let Some((other, unit)) = apart(cx, cond) else { continue };
        let (then, els) = (t.child(n, Role::Then), t.child(n, Role::Else));
        let rest = els.is_none() && then.is_some() && cx.up.get(n as usize).is_some_and(|p| t.children(*p).last() == Some(n));
        let turns_back = then.is_some_and(|b| skips(b)) || els.is_some_and(|b| skips(b));
        if turns_back || rest {
            let s = seconds(cx, other, unit.unwrap_or(ms));
            return Some((s > 0.0).then_some(s));
        }
    }
    None
}

/// `n` stands in this loop's own body: no function or loop of its own between.
fn own_turn(cx: &Cx, n: NodeId, loop_node: NodeId) -> bool {
    cx.above(n).take_while(|a| *a != loop_node).all(|a| !matches!(cx.kind(a), Kind::Function | Kind::Loop))
}

/// One side of a test is a span of time, the other is what it is compared
/// with. The unit it already carries, when it carries one.
fn apart(cx: &Cx, cond: NodeId) -> Option<(NodeId, Option<f64>)> {
    let t = cx.t;
    // A Swift `guard c else` stands as `if not c`: the span is the same.
    let cond = cx.bare(cond);
    let cond = if cx.kind(cond) == Kind::Unary && t.node(cond).op == Op::Not { t.child(cond, Role::Value).map_or(cond, |v| cx.bare(v)) } else { cond };
    (cx.kind(cond) == Kind::Binary && matches!(t.node(cond).op, Op::Lt | Op::Le | Op::Gt | Op::Ge)).then_some(())?;
    let (l, r) = (t.child(cond, Role::Left)?, t.child(cond, Role::Right)?);
    for (side, other) in [(l, r), (r, l)] {
        if let Some(unit) = span(cx, side) {
            return Some((other, unit));
        }
    }
    None
}

/// Is `id` a span of time? `Some(unit)`: the seconds a bare number beside it
/// already is, when the span says so itself.
fn span(cx: &Cx, id: NodeId) -> Option<Option<f64>> {
    let t = cx.t;
    let id = cx.bare(id);
    if cx.kind(id) == Kind::Member {
        let unit = match t.name(id) {
            "TotalSeconds" => Some(Some(1.0)),
            "TotalMilliseconds" => Some(Some(0.001)),
            _ => None,
        };
        if let Some(unit) = unit {
            return t.child(id, Role::Object).is_some_and(|o| times(cx, o)).then_some(unit);
        }
    }
    times(cx, id).then_some(None)
}

/// A difference of two times, or what measures one: `time.Since(last)`.
pub(super) fn times(cx: &Cx, id: NodeId) -> bool {
    times_in(cx, id, 2)
}

fn times_in(cx: &Cx, id: NodeId, depth: u32) -> bool {
    let t = cx.t;
    let id = cx.bare(id);
    if cx.kind(id) == Kind::Binary && t.node(id).op == Op::Sub {
        if let (Some(a), Some(b)) = (t.child(id, Role::Left), t.child(id, Role::Right)) {
            return timey(cx, a, 2) || timey(cx, b, 2);
        }
        return false;
    }
    if cx.called(id).is_some_and(|c| matches!(c.name, "Since" | "Until" | "timeIntervalSince")) {
        return true;
    }
    // `elapsed = now - last`: the difference held in a name.
    depth > 0 && matches!(cx.kind(id), Kind::Name | Kind::Member) && cx.defs(id).iter().any(|d| d.value.is_some_and(|v| times_in(cx, v, depth - 1)))
}

/// Does `id` say a time of day or a clock: a name of that kind, or a name
/// that was given one in this turn, `now = time.monotonic()`.
fn timey(cx: &Cx, id: NodeId, depth: u32) -> bool {
    let word = |s: &str| {
        let s = s.to_ascii_lowercase();
        s == "now" || s == "time" || ["monotonic", "perfcounter", "gettime", "currenttime", "utcnow", "instant", "clock"].iter().any(|w| s.contains(w))
    };
    if cx.names_in(id).iter().any(|n| word(n)) {
        return true;
    }
    if depth == 0 {
        return false;
    }
    let id = cx.bare(id);
    matches!(cx.kind(id), Kind::Name | Kind::Member) && cx.defs(id).iter().any(|d| d.value.is_some_and(|v| timey(cx, v, depth - 1)))
}
