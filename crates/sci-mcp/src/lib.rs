//! MCP transport for the shared SCI engine.
//!
//! Stdio carries JSON-RPC frames only: nothing in this crate writes to
//! stdout, and `rmcp` logs through `tracing`, which stays silent unless the
//! embedding binary installs a subscriber (which must then write to stderr).

pub mod protocol;

#[cfg(feature = "http")]
use axum::extract::{Request, State};
#[cfg(feature = "http")]
use axum::http::{header, StatusCode};
#[cfg(feature = "http")]
use axum::middleware::{self, Next};
#[cfg(feature = "http")]
use axum::response::{IntoResponse, Response};
use protocol::{resolve_request_profile, ProtocolProfile};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, Implementation, ListToolsResult,
    PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig,
};
use rmcp::service::{RequestContext, ServerInitializeError};
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use sci_core::{Engine, Tool};
use serde_json::Value;
use std::borrow::Cow;
use std::future::Future;
#[cfg(feature = "http")]
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Semaphore;

type TransportResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

/// Maximum number of `tools/call` requests analysed at once per server.
pub const MAX_CONCURRENT_CALLS: usize = 4;

/// Text of the tool error returned when every slot is busy.
pub const CAPACITY_MESSAGE: &str = "SCI is at capacity. Retry after an active request completes.";

#[derive(Clone)]
pub struct Server {
    engine: Engine,
    capacity: Arc<Semaphore>,
}

impl Server {
    pub fn new(engine: Engine) -> Self {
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
        match self.serve((reader, writer)).await {
            Ok(running) => {
                running.waiting().await?;
                Ok(())
            }
            Err(ServerInitializeError::ConnectionClosed(_)) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn tool_list(profile: ProtocolProfile) -> Vec<rmcp::model::Tool> {
        Tool::ALL
            .into_iter()
            .map(|tool| {
                let input = tool
                    .input_schema()
                    .as_object()
                    .expect("input object schema")
                    .clone();
                let output = tool
                    .output_schema()
                    .as_object()
                    .expect("output object schema")
                    .clone();
                let mut item = rmcp::model::Tool::new(tool.name(), tool.description(), input);
                item.output_schema = Some(Arc::new(output));
                profile.shape_tool(item)
            })
            .collect()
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
    /// Every slot was busy; the job never started.
    Busy,
    Done(T),
    /// The job panicked; its slot was released while unwinding.
    Panicked(String),
    /// The request was cancelled. The job was told to stop and releases its
    /// slot as soon as it returns.
    Cancelled,
}

/// Run `job` on the blocking pool under one slot of `capacity`. The slot
/// moves into the job, so it is released when the job returns, fails or
/// panics, never earlier. When `cancelled` resolves first (or this future is
/// dropped), the job's flag is raised so it stops at its next check.
async fn run_bounded<T, F>(
    capacity: &Arc<Semaphore>,
    cancelled: impl Future<Output = ()>,
    job: F,
) -> Outcome<T>
where
    T: Send + 'static,
    F: FnOnce(Arc<AtomicBool>) -> T + Send + 'static,
{
    let Ok(permit) = capacity.clone().try_acquire_owned() else {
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
        () = cancelled => Outcome::Cancelled,
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_protocol_version(ProtocolVersion::LATEST_WITH_INITIALIZE)
            .with_server_info(Implementation::new("sci", env!("CARGO_PKG_VERSION")))
            .with_instructions(sci_core::INSTRUCTIONS)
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
        Ok(ListToolsResult::with_all_items(Self::tool_list(profile)))
    }

    /// Lets the streamable HTTP transport check SEP-2243 `Mcp-Param-*`
    /// headers of a `2026-07-28` `tools/call` against the tool's schema.
    fn get_tool(&self, name: &str) -> Option<rmcp::model::Tool> {
        Self::tool_list(ProtocolProfile::LATEST)
            .into_iter()
            .find(|tool| tool.name == name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let profile = request_profile(&context)?;
        let tool = Tool::parse(&request.name)
            .ok_or_else(|| ErrorData::invalid_params("unknown tool name", None))?;
        let input = Value::Object(request.arguments.unwrap_or_default());
        if context.ct.is_cancelled() {
            // Cancelled before it started: never take a slot for it.
            return Err(ErrorData::internal_error("request cancelled", None));
        }
        let engine = self.engine.clone();
        let outcome = run_bounded(&self.capacity, context.ct.cancelled(), move |cancelled| {
            engine.execute_cancellable(tool, input, cancelled)
        })
        .await;
        match outcome {
            Outcome::Busy => Ok(profile.tool_failure(CAPACITY_MESSAGE).into()),
            Outcome::Done(Ok(response)) => Ok(profile.tool_result(response.json, false).into()),
            Outcome::Done(Err(error)) if error.is_invocation() => {
                Err(ErrorData::invalid_params(error.to_string(), None))
            }
            Outcome::Done(Err(error)) => Ok(profile.tool_failure(error.to_string()).into()),
            Outcome::Panicked(message) => Err(ErrorData::internal_error(message, None)),
            Outcome::Cancelled => Err(ErrorData::internal_error("request cancelled", None)),
        }
    }
}

/// Serve MCP over the process's stdin/stdout until the client disconnects.
pub async fn serve_stdio(engine: Engine) -> TransportResult {
    let (stdin, stdout) = rmcp::transport::stdio();
    Server::new(engine).serve_io(stdin, stdout).await
}

/// Whether this build serves the authenticated streamable HTTP transport.
pub const HTTP_FEATURE_ENABLED: bool = cfg!(feature = "http");

/// Serve authenticated, stateless streamable HTTP on `address` until Ctrl-C.
#[cfg(feature = "http")]
pub async fn serve_http(engine: Engine, address: SocketAddr, token: String) -> TransportResult {
    validate_token(&token)?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    serve_http_listener(engine, listener, token, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
}

/// Like [`serve_http`], on an already bound listener, until `shutdown`
/// resolves. The listener's own address joins the allowed `Host` values.
#[cfg(feature = "http")]
pub async fn serve_http_listener(
    engine: Engine,
    listener: tokio::net::TcpListener,
    token: String,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> TransportResult {
    use rmcp::transport::streamable_http_server::{
        session::never::NeverSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    };
    validate_token(&token)?;
    let address = listener.local_addr()?;
    let server = Server::new(engine);
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_max_request_body_bytes(2 * 1024 * 1024)
        .with_allowed_hosts([
            "localhost".into(),
            "127.0.0.1".into(),
            "::1".into(),
            address.ip().to_string(),
        ])
        .enforce_origin_validation();
    let service = StreamableHttpService::new(
        move || Ok(server.clone()),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    let app =
        axum::Router::new()
            .route_service("/mcp", service)
            .layer(middleware::from_fn_with_state(
                Arc::<str>::from(format!("Bearer {token}")),
                authenticate,
            ));
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await?;
    Ok(())
}

#[cfg(feature = "http")]
fn validate_token(token: &str) -> TransportResult {
    if token.len() < 24 || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(
            "SCI_MCP_TOKEN must contain at least 24 printable non-whitespace ASCII characters"
                .into(),
        );
    }
    Ok(())
}

#[cfg(feature = "http")]
async fn authenticate(State(expected): State<Arc<str>>, request: Request, next: Next) -> Response {
    let candidate = request
        .headers()
        .get(header::AUTHORIZATION)
        .map(|header| header.as_bytes())
        .unwrap_or_default();
    if candidate.len() == expected.len()
        && candidate
            .iter()
            .zip(expected.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
    {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
    async fn slot_is_released_after_completion_and_error() {
        let capacity = capacity();
        let done = run_bounded(&capacity, std::future::pending(), |_| 7).await;
        assert!(matches!(done, Outcome::Done(7)));
        let failed: Outcome<Result<(), &str>> =
            run_bounded(&capacity, std::future::pending(), |_| Err("engine")).await;
        assert!(matches!(failed, Outcome::Done(Err("engine"))));
        assert_eq!(capacity.available_permits(), MAX_CONCURRENT_CALLS);
    }

    #[tokio::test]
    async fn slot_is_released_after_panic() {
        let capacity = capacity();
        let outcome: Outcome<()> =
            run_bounded(&capacity, std::future::pending(), |_| panic!("boom")).await;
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
    async fn busy_when_every_slot_is_taken() {
        let capacity = capacity();
        let held = capacity
            .clone()
            .try_acquire_many_owned(MAX_CONCURRENT_CALLS as u32)
            .unwrap();
        let outcome = run_bounded(&capacity, std::future::pending(), |_| ()).await;
        assert!(matches!(outcome, Outcome::Busy));
        drop(held);
        let outcome = run_bounded(&capacity, std::future::pending(), |_| ()).await;
        assert!(matches!(outcome, Outcome::Done(())));
    }

    #[cfg(feature = "http")]
    #[test]
    fn tokens_must_be_long_printable_ascii() {
        assert!(validate_token("short").is_err());
        assert!(validate_token("0123456789 0123456789abcd").is_err());
        assert!(validate_token("0123456789abcdefghijklmn").is_ok());
    }
}
