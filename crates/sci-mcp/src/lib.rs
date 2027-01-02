//! MCP transport for any [`Host`]: a set of tools over JSON values.
//!
//! Stdio carries JSON-RPC frames only: nothing in this crate writes to
//! stdout, and `rmcp` logs through `tracing`, which stays silent unless the
//! embedding binary installs a subscriber (which must then write to stderr).

pub mod protocol;

use protocol::{resolve_request_profile, ProtocolProfile};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, GetPromptRequestParams, GetPromptResponse,
    GetPromptResult, Implementation, ListPromptsResult, ListToolsResult, PaginatedRequestParams,
    Prompt, PromptArgument, PromptMessage, ProtocolVersion, Role, ServerCapabilities, ServerConfig,
};
use rmcp::service::{RequestContext, ServerInitializeError};
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use serde_json::Value;
use std::borrow::Cow;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{Mutex, Semaphore};

type TransportResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

/// Maximum number of `tools/call` requests analysed at once per server.
pub const MAX_CONCURRENT_CALLS: usize = 4;

/// How long the next ones wait for their turn: agents send several calls at once.
const TURN: Duration = Duration::from_secs(45);

/// Text of the tool error returned when no turn came.
pub const CAPACITY_MESSAGE: &str = "sci is still busy with the calls sent before this one. Send it again when they are answered.";

/// One tool as clients list it.
#[derive(Clone, Debug)]
pub struct ToolInfo {
    pub name: &'static str,
    pub description: &'static str,
    /// Object schemas.
    pub input: Value,
    pub output: Value,
}

/// A request that a person starts by its name: clients show it as a command.
#[derive(Clone, Debug)]
pub struct PromptInfo {
    pub name: &'static str,
    pub description: &'static str,
    /// Name and meaning of each; none is required.
    pub arguments: Vec<(&'static str, &'static str)>,
}

/// Why a call gave nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The arguments are wrong: a protocol error.
    Invocation(String),
    /// The tool ran and failed: a tool error, shown to the model.
    Tool(String),
}

/// What is served.
pub trait Host: Clone + Send + Sync + 'static {
    fn tools(&self) -> Vec<ToolInfo>;
    fn instructions(&self) -> String;
    fn prompts(&self) -> Vec<PromptInfo>;
    /// The text of a prompt, one of [`Host::prompts`]. Runs on a blocking thread.
    fn prompt(&self, name: &str, arguments: Value) -> Result<String, Failure>;
    /// Runs on a blocking thread; stops soon after `cancelled` is raised.
    fn call(&self, tool: &str, input: Value, cancelled: Arc<AtomicBool>) -> Result<Value, Failure>;
}

#[derive(Clone)]
pub struct Server<H> {
    engine: H,
    capacity: Arc<Semaphore>,
}

impl<H: Host> Server<H> {
    pub fn new(engine: H) -> Self {
        Self {
            engine,
            capacity: Arc::new(Semaphore::new(MAX_CONCURRENT_CALLS)),
        }
    }

    /// Free `tools/call` slots (shared by every clone of this server).
    pub fn available_capacity(&self) -> usize {
        self.capacity.available_permits()
    }

    /// Serve newline-delimited JSON-RPC over any byte stream pair until the
    /// peer disconnects. EOF, before or after `initialize`, is a clean stop.
    pub async fn serve_io<R, W>(self, reader: R, writer: W) -> TransportResult
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let shared = Arc::new(Mutex::new(writer));
        let guarded = Guarded::new(reader, shared.clone());
        match self.serve((guarded, Shared(shared))).await {
            Ok(running) => {
                running.waiting().await?;
                Ok(())
            }
            Err(ServerInitializeError::ConnectionClosed(_)) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn tool_list(&self, profile: ProtocolProfile) -> Vec<rmcp::model::Tool> {
        let object = |schema: Value| match schema {
            Value::Object(schema) => schema,
            _ => unreachable!("a tool schema is an object"),
        };
        self.engine
            .tools()
            .into_iter()
            .map(|tool| {
                let mut item =
                    rmcp::model::Tool::new(tool.name, tool.description, object(tool.input));
                item.output_schema = Some(Arc::new(object(tool.output)));
                // Every tool answers about the project and changes none of its files.
                item.annotations = Some(rmcp::model::ToolAnnotations::new().read_only(true).open_world(false));
                profile.shape_tool(item)
            })
            .collect()
    }
}

/// The frame answered for a line that is not JSON.
const PARSE_ERROR: &[u8] = b"{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32700,\"message\":\"Parse error\"}}\n";
/// Past this, a line goes through unchecked: holding it whole twice would slow it, and the transport drops longer ones anyway.
const LONG: usize = 16 << 20;

/// Whether a line is JSON. An empty line is: it passes, and gets no answer.
fn parses(line: &[u8]) -> bool {
    let text = if line.starts_with(&[0xEF, 0xBB, 0xBF]) { &line[3..] } else { line };
    if text.iter().all(|b| b.is_ascii_whitespace()) {
        return true;
    }
    serde_json::from_slice::<Value>(text).is_ok()
}

/// The writer of the transport, shared with the filter on the input.
struct Shared<W>(Arc<Mutex<W>>);

impl<W: AsyncWrite + Unpin> AsyncWrite for Shared<W> {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        match self.0.try_lock() {
            Ok(mut w) => Pin::new(&mut *w).poll_write(cx, buf),
            Err(_) => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.0.try_lock() {
            Ok(mut w) => Pin::new(&mut *w).poll_flush(cx),
            Err(_) => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.0.try_lock() {
            Ok(mut w) => Pin::new(&mut *w).poll_shutdown(cx),
            Err(_) => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    }
}

/// The input before the transport: the transport drops a line that is not JSON
/// where nobody sees it, so it is answered here, in its place, and not passed
/// on. Lines are read in chunks and passed on whole.
struct Guarded<R, W> {
    read: R,
    writer: Arc<Mutex<W>>,
    chunk: Vec<u8>,
    from: usize,
    to: usize,
    /// The line being read, until its newline.
    line: Vec<u8>,
    /// That line is already passed on, unchecked: it passed [`LONG`].
    plain: bool,
    ready: Vec<u8>,
    at: usize,
    error: Option<Vec<u8>>,
    written: usize,
    eof: bool,
}

impl<R, W> Guarded<R, W> {
    fn new(read: R, writer: Arc<Mutex<W>>) -> Self {
        Self { read, writer, chunk: vec![0; 8192], from: 0, to: 0, line: Vec::new(), plain: false, ready: Vec::new(), at: 0, error: None, written: 0, eof: false }
    }

    /// One piece of a line, up to and with its newline when it ends there.
    fn piece(&mut self, seg: &[u8]) {
        if self.plain {
            self.ready.extend_from_slice(seg);
            if seg.ends_with(b"\n") {
                self.plain = false;
            }
            return;
        }
        self.line.extend_from_slice(seg);
        if seg.ends_with(b"\n") {
            if parses(&self.line) {
                self.ready.extend_from_slice(&self.line);
            } else {
                self.error = Some(PARSE_ERROR.to_vec());
                self.written = 0;
            }
            self.line.clear();
        } else if self.line.len() > LONG {
            self.ready.extend_from_slice(&self.line);
            self.line.clear();
            self.plain = true;
        }
    }
}

impl<R: AsyncRead + Unpin, W: AsyncWrite + Unpin> AsyncRead for Guarded<R, W> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        loop {
            if this.error.is_some() {
                let writer = this.writer.clone();
                let held = writer.try_lock();
                match held {
                    Ok(mut w) => {
                        let error = this.error.as_deref().unwrap_or(&[]);
                        let long = error.len();
                        match Pin::new(&mut *w).poll_write(cx, &error[this.written..]) {
                            Poll::Ready(Ok(0)) | Poll::Ready(Err(_)) => this.error = None,
                            Poll::Ready(Ok(n)) => {
                                this.written += n;
                                if this.written >= long {
                                    this.error = None;
                                }
                            }
                            Poll::Pending => return Poll::Pending,
                        }
                    }
                    Err(_) => {
                        cx.waker().wake_by_ref();
                        return Poll::Pending;
                    }
                }
                continue;
            }
            if this.at < this.ready.len() {
                let n = buf.remaining().min(this.ready.len() - this.at);
                let ready = &this.ready;
                buf.put_slice(&ready[this.at..this.at + n]);
                this.at += n;
                if this.at == this.ready.len() {
                    this.ready.clear();
                    this.at = 0;
                }
                return Poll::Ready(Ok(()));
            }
            if this.eof {
                if !this.plain && !this.line.is_empty() {
                    let line = std::mem::take(&mut this.line);
                    if parses(&line) {
                        this.ready.extend_from_slice(&line);
                    } else {
                        this.error = Some(PARSE_ERROR.to_vec());
                        this.written = 0;
                    }
                    continue;
                }
                return Poll::Ready(Ok(()));
            }
            if this.from < this.to {
                match this.chunk[this.from..this.to].iter().position(|b| *b == b'\n') {
                    Some(at) => {
                        let seg: Vec<u8> = this.chunk[this.from..this.from + at + 1].to_vec();
                        this.from += at + 1;
                        this.piece(&seg);
                    }
                    None => {
                        let seg: Vec<u8> = this.chunk[this.from..this.to].to_vec();
                        this.from = this.to;
                        this.piece(&seg);
                    }
                }
                continue;
            }
            let mut fill = ReadBuf::new(&mut this.chunk);
            match Pin::new(&mut this.read).poll_read(cx, &mut fill) {
                Poll::Ready(Ok(())) => {
                    let got = fill.filled().len();
                    this.from = 0;
                    this.to = got;
                    this.eof = this.to == 0;
                }
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

/// The profile serving one request, after validating its `_meta` against the
/// lifecycle of its connection.
fn request_profile(context: &RequestContext<RoleServer>) -> Result<ProtocolProfile, ErrorData> {
    let negotiated = context
        .peer
        .peer_info()
        .map(|info| info.protocol_version.clone());
    resolve_request_profile(&context.meta, negotiated.as_ref()).map_err(ErrorData::from)
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// How one capacity-bounded blocking job ended.
#[derive(Debug)]
enum Outcome<T> {
    /// Every slot stayed busy; the job never started.
    Busy,
    Done(T),
    /// The job panicked; its slot was released while unwinding.
    Panicked(String),
    /// The request was cancelled. The job was told to stop and releases its
    /// slot as soon as it returns.
    Cancelled,
}

/// Run `job` on the blocking pool under one slot of `capacity`, waited for as long as `turn`. The slot
/// moves into the job, so it is released when the job returns, fails or
/// panics, never earlier. When `cancelled` resolves first (or this future is
/// dropped), the job's flag is raised so it stops at its next check.
async fn run_bounded<T, F>(
    capacity: &Arc<Semaphore>,
    turn: Duration,
    cancelled: impl Future<Output = ()>,
    job: F,
) -> Outcome<T>
where
    T: Send + 'static,
    F: FnOnce(Arc<AtomicBool>) -> T + Send + 'static,
{
    tokio::pin!(cancelled);
    let permit = tokio::select! {
        permit = tokio::time::timeout(turn, capacity.clone().acquire_owned()) => permit,
        () = &mut cancelled => return Outcome::Cancelled,
    };
    let Ok(Ok(permit)) = permit else {
        return Outcome::Busy;
    };
    let flag = Arc::new(AtomicBool::new(false));
    let _cancel_guard = CancelOnDrop(flag.clone());
    let worker = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        job(flag)
    });
    tokio::select! {
        result = worker => match result {
            Ok(value) => Outcome::Done(value),
            Err(error) => Outcome::Panicked(error.to_string()),
        },
        () = &mut cancelled => Outcome::Cancelled,
    }
}

impl<H: Host> ServerHandler for Server<H> {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_prompts().build())
            .with_protocol_version(ProtocolVersion::LATEST_WITH_INITIALIZE)
            .with_server_info(Implementation::new("sci", env!("CARGO_PKG_VERSION")))
            .with_instructions(self.engine.instructions())
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(protocol::supported_protocol_versions())
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let profile = request_profile(&context)?;
        if request.is_some_and(|request| request.cursor.is_some()) {
            return Err(ErrorData::invalid_params("invalid tools cursor", None));
        }
        Ok(ListToolsResult::with_all_items(self.tool_list(profile)))
    }

    async fn list_prompts(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        request_profile(&context)?;
        if request.is_some_and(|request| request.cursor.is_some()) {
            return Err(ErrorData::invalid_params("invalid prompts cursor", None));
        }
        let shown = self.engine.prompts().into_iter().map(|p| {
            let arguments = p.arguments.into_iter().map(|(name, what)| {
                PromptArgument::new(name).with_description(what).with_required(false)
            });
            Prompt::new(p.name, Some(p.description), Some(arguments.collect()))
        });
        Ok(ListPromptsResult::with_all_items(shown.collect()))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        request_profile(&context)?;
        if !self.engine.prompts().iter().any(|p| p.name == request.name) {
            return Err(ErrorData::invalid_params("unknown prompt name", None));
        }
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        let engine = self.engine.clone();
        let outcome = run_bounded(&self.capacity, TURN, context.ct.cancelled(), move |_| {
            engine.prompt(&request.name, arguments)
        })
        .await;
        match outcome {
            Outcome::Done(Ok(text)) => {
                Ok(GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)]).into())
            }
            // A prompt has no result that says it failed: the person reads the error.
            Outcome::Done(Err(Failure::Invocation(why) | Failure::Tool(why))) => {
                Err(ErrorData::invalid_params(why, None))
            }
            Outcome::Busy => Err(ErrorData::internal_error(CAPACITY_MESSAGE, None)),
            Outcome::Panicked(message) => Err(ErrorData::internal_error(message, None)),
            Outcome::Cancelled => Err(ErrorData::internal_error("request cancelled", None)),
        }
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let profile = request_profile(&context)?;
        if !self.engine.tools().iter().any(|t| t.name == request.name) {
            return Err(ErrorData::invalid_params("unknown tool name", None));
        }
        let input = Value::Object(request.arguments.unwrap_or_default());
        if context.ct.is_cancelled() {
            // Cancelled before it started: never take a slot for it.
            return Err(ErrorData::internal_error("request cancelled", None));
        }
        let engine = self.engine.clone();
        let outcome = run_bounded(&self.capacity, TURN, context.ct.cancelled(), move |cancelled| {
            engine.call(&request.name, input, cancelled)
        })
        .await;
        match outcome {
            Outcome::Busy => Ok(profile.tool_failure(CAPACITY_MESSAGE).into()),
            Outcome::Done(Ok(response)) => Ok(profile.tool_result(response, false).into()),
            Outcome::Done(Err(Failure::Invocation(why))) => {
                Err(ErrorData::invalid_params(why, None))
            }
            Outcome::Done(Err(Failure::Tool(why))) => Ok(profile.tool_failure(why).into()),
            Outcome::Panicked(message) => Err(ErrorData::internal_error(message, None)),
            Outcome::Cancelled => Err(ErrorData::internal_error("request cancelled", None)),
        }
    }
}

/// Serve MCP over the process's stdin/stdout until the client disconnects.
pub async fn serve_stdio(engine: impl Host) -> TransportResult {
    let (stdin, stdout) = rmcp::transport::stdio();
    Server::new(engine).serve_io(stdin, stdout).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capacity() -> Arc<Semaphore> {
        Arc::new(Semaphore::new(MAX_CONCURRENT_CALLS))
    }

    async fn settle(capacity: &Semaphore) {
        for _ in 0..2000 {
            if capacity.available_permits() == MAX_CONCURRENT_CALLS {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        panic!("slots were not released");
    }

    #[tokio::test]
    async fn a_line_that_is_not_json_is_answered_and_not_passed_on() {
        use tokio::io::AsyncReadExt;
        struct Sink(Arc<std::sync::Mutex<Vec<u8>>>);
        impl AsyncWrite for Sink {
            fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Poll::Ready(Ok(buf.len()))
            }
            fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
                Poll::Ready(Ok(()))
            }
            fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
                Poll::Ready(Ok(()))
            }
        }
        let said = Arc::new(std::sync::Mutex::new(Vec::new()));
        let writer = Arc::new(Mutex::new(Sink(said.clone())));
        let input = b"{\"a\":1}\nnot json\n\n\xff\xfe\n{\"b\":2}\n".to_vec();
        let mut guarded = Guarded::new(std::io::Cursor::new(input), writer);
        let mut out = Vec::new();
        guarded.read_to_end(&mut out).await.unwrap();
        assert_eq!(out, b"{\"a\":1}\n\n{\"b\":2}\n");
        let two: Vec<u8> = [PARSE_ERROR, PARSE_ERROR].concat();
        assert_eq!(*said.lock().unwrap(), two);
    }

    #[tokio::test]
    async fn slot_is_released_after_completion_and_error() {
        let capacity = capacity();
        let done = run_bounded(&capacity, TURN, std::future::pending(), |_| 7).await;
        assert!(matches!(done, Outcome::Done(7)));
        let failed: Outcome<Result<(), &str>> =
            run_bounded(&capacity, TURN, std::future::pending(), |_| Err("engine")).await;
        assert!(matches!(failed, Outcome::Done(Err("engine"))));
        assert_eq!(capacity.available_permits(), MAX_CONCURRENT_CALLS);
    }

    #[tokio::test]
    async fn slot_is_released_after_panic() {
        let capacity = capacity();
        let outcome: Outcome<()> =
            run_bounded(&capacity, TURN, std::future::pending(), |_| panic!("boom")).await;
        assert!(matches!(outcome, Outcome::Panicked(_)));
        assert_eq!(capacity.available_permits(), MAX_CONCURRENT_CALLS);
    }

    #[tokio::test]
    async fn cancellation_stops_the_job_and_frees_its_slot() {
        let capacity = capacity();
        let (cancel, cancelled) = tokio::sync::oneshot::channel::<()>();
        let (started_tx, started) = std::sync::mpsc::channel();
        let call = run_bounded(
            &capacity,
            TURN,
            async {
                let _ = cancelled.await;
            },
            move |flag: Arc<AtomicBool>| {
                started_tx.send(()).unwrap();
                while !flag.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                "stopped"
            },
        );
        let canceller = async {
            tokio::task::spawn_blocking(move || started.recv().unwrap())
                .await
                .unwrap();
            cancel.send(()).unwrap();
        };
        let (outcome, ()) = tokio::join!(call, canceller);
        assert!(matches!(outcome, Outcome::Cancelled));
        settle(&capacity).await;
    }

    #[tokio::test]
    async fn dropping_the_request_cancels_the_job() {
        let capacity = capacity();
        let (flag_tx, flag_rx) = std::sync::mpsc::channel();
        let call = run_bounded(
            &capacity,
            TURN,
            std::future::pending(),
            move |flag: Arc<AtomicBool>| {
                flag_tx.send(flag.clone()).unwrap();
                while !flag.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(1));
                }
            },
        );
        let flag = tokio::select! {
            _ = call => unreachable!("the job only stops when cancelled"),
            flag = tokio::task::spawn_blocking(move || flag_rx.recv().unwrap()) => flag.unwrap(),
        };
        // `call` was dropped by `select!`: the guard raised the flag.
        assert!(flag.load(Ordering::Acquire));
        settle(&capacity).await;
    }

    #[tokio::test]
    async fn a_call_waits_for_its_turn_and_not_for_ever() {
        let capacity = capacity();
        let taken = || capacity.clone().try_acquire_many_owned(MAX_CONCURRENT_CALLS as u32).unwrap();
        let held = taken();
        let outcome = run_bounded(&capacity, Duration::from_millis(20), std::future::pending(), |_| ()).await;
        assert!(matches!(outcome, Outcome::Busy));
        let outcome = run_bounded(&capacity, TURN, std::future::ready(()), |_| ()).await;
        assert!(matches!(outcome, Outcome::Cancelled));
        let free = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            drop(held);
        };
        let (outcome, ()) = tokio::join!(run_bounded(&capacity, TURN, std::future::pending(), |_| ()), free);
        assert!(matches!(outcome, Outcome::Done(())));
    }
}
