//! `artidir mcp --http` (`spec/mcp.md` §1, §6): the SDK's Streamable HTTP
//! service, stateless, on a loopback address. Before the SDK reads a byte of
//! a request, three checks refuse what a web page or another program could
//! send: the `Host` must be this server's own loopback authority, which
//! defeats DNS rebinding; an `Origin`, which a browser sends, must be this
//! server's own origin; and the request must carry the bearer token,
//! compared in constant time. No CORS allowance is ever sent. The body is
//! read once, bounded, and a tool call's exact texts travel with its own
//! request — the raw `arguments` in, the core's result or refusal out — so
//! two clients that use one id never meet.

use crate::Server;
use crate::exact;
use artidir_core::limits::{MCP_HTTP_BODY_READ_MS, MCP_HTTP_HEAD_READ_MS, as_usize};
use bytes::{Bytes, BytesMut};
use http::header::{
    ALLOW, AUTHORIZATION, CONNECTION, CONTENT_LENGTH, CONTENT_TYPE, HOST, ORIGIN, WWW_AUTHENTICATE,
};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::{Frame, Incoming, SizeHint};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, oneshot};

/// The one path the server answers on; any other is `404`.
pub const PATH: &str = "/mcp";

/// The most a request body may hold: the largest write as base64, and
/// 1 MiB of envelope (`spec/mcp.md` §6). A larger body is `413`.
pub const BODY_MAX_BYTES: usize = as_usize::WRITE_MAX_BYTES.div_ceil(3) * 4 + (1 << 20);

/// What bounds the server's connections (`spec/limits.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    /// Connections served at once; the next waits to be accepted.
    pub connections: usize,
    /// How long a request's head may take to arrive, and how long a
    /// connection may wait for its next request.
    pub head_read: Duration,
    /// How long a request's body may take to arrive.
    pub body_read: Duration,
}

impl Default for Bounds {
    fn default() -> Bounds {
        Bounds {
            connections: as_usize::MCP_HTTP_CONNECTIONS_MAX,
            head_read: Duration::from_millis(MCP_HTTP_HEAD_READ_MS),
            body_read: Duration::from_millis(MCP_HTTP_BODY_READ_MS),
        }
    }
}

type Body = BoxBody<Bytes, Infallible>;
type Service = StreamableHttpService<Server, NeverSessionManager>;

/// What a request must show before the SDK sees it.
struct Gate {
    /// The bearer token.
    token: Vec<u8>,
    /// This server's own authorities: its address and `localhost`, with
    /// its port.
    hosts: Vec<String>,
    /// This server's own origins, `http://` and one of `hosts`.
    origins: Vec<String>,
}

impl Gate {
    fn new(bound: SocketAddr, token: &str) -> Gate {
        let hosts = vec![bound.to_string(), format!("localhost:{}", bound.port())];
        let origins = hosts.iter().map(|host| format!("http://{host}")).collect();
        Gate {
            token: token.as_bytes().to_vec(),
            hosts,
            origins,
        }
    }

    /// The refusal of a request this server must not answer: a `Host` that
    /// is not its own (`403`), an `Origin` that is not its own (`403`), or
    /// no bearer token or another one (`401`). None when it may pass.
    fn refusal(&self, headers: &HeaderMap) -> Option<Response<Body>> {
        let own = |name: HeaderName, allowed: &[String]| match single(headers, name) {
            Ok(Some(value)) => value
                .to_str()
                .is_ok_and(|value| allowed.iter().any(|a| a.eq_ignore_ascii_case(value))),
            Ok(None) | Err(()) => false,
        };
        if !own(HOST, &self.hosts) {
            return Some(plain(
                StatusCode::FORBIDDEN,
                "Forbidden: the Host is not this server's",
            ));
        }
        let origin = matches!(single(headers, ORIGIN), Ok(None)) || own(ORIGIN, &self.origins);
        if !origin {
            return Some(plain(
                StatusCode::FORBIDDEN,
                "Forbidden: the Origin is not this server's",
            ));
        }
        let carried = match single(headers, AUTHORIZATION) {
            Ok(Some(value)) => {
                bearer(value.as_bytes()).is_some_and(|token| same(token, &self.token))
            }
            Ok(None) | Err(()) => false,
        };
        if !carried {
            let mut refused = plain(
                StatusCode::UNAUTHORIZED,
                "Unauthorized: a bearer token is required",
            );
            refused
                .headers_mut()
                .insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            return Some(refused);
        }
        None
    }
}

/// The one value of a header: none when it is absent, an error when it is
/// sent more than once.
fn single(headers: &HeaderMap, name: HeaderName) -> Result<Option<&HeaderValue>, ()> {
    let mut values = headers.get_all(name).iter();
    let first = values.next();
    match values.next() {
        Some(_) => Err(()),
        None => Ok(first),
    }
}

/// The token of `Bearer <token>`, the scheme in any case.
fn bearer(value: &[u8]) -> Option<&[u8]> {
    let (scheme, token) = value.split_at_checked(7)?;
    scheme.eq_ignore_ascii_case(b"bearer ").then_some(token)
}

/// Whether two byte strings are equal, in a time that depends on their
/// lengths alone.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .fold(0u8, |differ, (x, y)| std::hint::black_box(differ | (x ^ y)))
            == 0
}

/// A short plain-text answer; it never names a path or carries a token.
fn plain(status: StatusCode, text: &'static str) -> Response<Body> {
    let mut response = Response::new(Full::new(Bytes::from_static(text.as_bytes())).boxed());
    *response.status_mut() = status;
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
}

fn too_large() -> Response<Body> {
    plain(
        StatusCode::PAYLOAD_TOO_LARGE,
        "Payload Too Large: the body is above the MCP host's cap",
    )
}

/// A body not read whole: past the cap, with the rest still to come, or
/// broken off by the client.
enum Unread {
    TooLarge(Incoming),
    Broken,
}

/// The request's body, read whole up to [`BODY_MAX_BYTES`]; past it, the
/// body with what is left of it, for the drain.
async fn read_bounded(mut body: Incoming) -> Result<Bytes, Unread> {
    let mut bytes = BytesMut::new();
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else {
            return Err(Unread::Broken);
        };
        if let Ok(data) = frame.into_data() {
            if bytes.len().saturating_add(data.len()) > BODY_MAX_BYTES {
                return Err(Unread::TooLarge(body));
            }
            bytes.extend_from_slice(&data);
        }
    }
    Ok(bytes.freeze())
}

/// The most of a refused request's body the server reads and discards
/// before it closes the connection, and for how long at most.
const DRAIN_MAX_BYTES: usize = BODY_MAX_BYTES;
const DRAIN_WITHIN: Duration = Duration::from_secs(2);

/// A refusal decided before the request's body was read whole. Closed over
/// the unread bytes, the connection would be reset under a client still
/// sending, and the refusal lost with it. So the refusal says
/// `Connection: close`, and once it is written the rest of the body is read
/// and discarded — never kept, never handed on — until it ends, or for at
/// most [`DRAIN_MAX_BYTES`] and [`DRAIN_WITHIN`], and then the connection
/// closes; a sender that goes on past either is cut off.
fn early(refusal: Response<Body>, body: Incoming) -> Response<Body> {
    let (mut parts, inner) = refusal.into_parts();
    parts
        .headers
        .insert(CONNECTION, HeaderValue::from_static("close"));
    let (done, written) = oneshot::channel();
    tokio::spawn(async move {
        // Nothing of the body is read before the refusal is written.
        if written.await.is_ok() {
            drain(body).await;
        }
    });
    let told = Told {
        inner,
        done: Some(done),
    };
    Response::from_parts(parts, told.boxed())
}

/// Reads and discards what is left of a refused request, within the
/// drain's bounds.
async fn drain(mut body: Incoming) {
    let _ = tokio::time::timeout(DRAIN_WITHIN, async {
        let mut read = 0usize;
        while let Some(Ok(frame)) = body.frame().await {
            read = read.saturating_add(frame.data_ref().map_or(0, Bytes::len));
            if read > DRAIN_MAX_BYTES {
                return;
            }
        }
    })
    .await;
}

/// A response body that tells, when the connection lets go of it, that the
/// response is written.
struct Told {
    inner: Body,
    done: Option<oneshot::Sender<()>>,
}

impl hyper::body::Body for Told {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        Pin::new(&mut self.get_mut().inner).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for Told {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            let _ = done.send(());
        }
    }
}

/// One request: the gate, the path, the body read once and bounded with
/// its exact texts, the SDK's answer, and the texts put back into it.
async fn answer(
    service: Service,
    gate: Arc<Gate>,
    body_read: Duration,
    request: Request<Incoming>,
) -> Result<Response<Body>, Infallible> {
    let (mut parts, body) = request.into_parts();
    if let Some(refusal) = gate.refusal(&parts.headers) {
        return Ok(early(refusal, body));
    }
    if parts.uri.path() != PATH {
        return Ok(early(plain(StatusCode::NOT_FOUND, "Not Found"), body));
    }
    // Stateless: POST alone is answered, and anything else is refused
    // before a byte of its body is read.
    if parts.method != Method::POST {
        let mut refused = plain(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed");
        refused
            .headers_mut()
            .insert(ALLOW, HeaderValue::from_static("POST"));
        return Ok(early(refused, body));
    }
    let declared = parts
        .headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok());
    if declared.is_some_and(|length| length > BODY_MAX_BYTES as u64) {
        return Ok(early(too_large(), body));
    }
    let bytes = match tokio::time::timeout(body_read, read_bounded(body)).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(Unread::TooLarge(rest))) => return Ok(early(too_large(), rest)),
        // What was sent is dropped unread, so the connection closes.
        Err(_) => {
            let mut late = plain(
                StatusCode::REQUEST_TIMEOUT,
                "Request Timeout: the body did not arrive in time",
            );
            late.headers_mut()
                .insert(CONNECTION, HeaderValue::from_static("close"));
            return Ok(late);
        }
        Ok(Err(Unread::Broken)) => {
            return Ok(plain(
                StatusCode::BAD_REQUEST,
                "Bad Request: the body could not be read",
            ));
        }
    };
    let texts = Arc::new(exact::Request::of(&bytes));
    parts.extensions.insert(Arc::clone(&texts));
    let response = service
        .handle(Request::from_parts(parts, Full::new(bytes)))
        .await;
    if !texts.is_call() {
        return Ok(response);
    }
    // A tool call's response ends with its result: read it whole and put
    // the core's exact texts in place of the SDK's.
    let (mut parts, body) = response.into_parts();
    let Ok(collected) = body.collect().await;
    let bytes = collected.to_bytes();
    let event_stream = parts
        .headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"));
    let bytes = match texts.rewrite(&bytes, event_stream) {
        Some(rewritten) => {
            parts.headers.remove(CONTENT_LENGTH);
            Bytes::from(rewritten)
        }
        None => bytes,
    };
    Ok(Response::from_parts(parts, Full::new(bytes).boxed()))
}

/// Serves MCP over HTTP on `listener`, which must be bound to a loopback
/// address, until the task ends: stateless, at [`PATH`], and only to a
/// request that carries `token` (`spec/mcp.md` §1). The clients share the
/// principal `server` was made for ([`Server::for_http`]).
pub async fn serve_http(server: Server, listener: TcpListener, token: &str) -> io::Result<()> {
    serve_http_within(server, listener, token, Bounds::default()).await
}

/// [`serve_http`], within `bounds`.
pub async fn serve_http_within(
    server: Server,
    listener: TcpListener,
    token: &str,
    bounds: Bounds,
) -> io::Result<()> {
    let bound = listener.local_addr()?;
    if !bound.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the MCP host listens on a loopback address only",
        ));
    }
    let gate = Arc::new(Gate::new(bound, token));
    // The SDK checks the Host and the Origin again, against the same lists.
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_allowed_hosts(gate.hosts.clone())
        .with_allowed_origins(gate.origins.clone())
        .enforce_origin_validation()
        .with_max_request_body_bytes(BODY_MAX_BYTES);
    let service: Service = StreamableHttpService::new(
        move || Ok(server.clone()),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    let permits = Arc::new(Semaphore::new(bounds.connections));
    loop {
        // At the cap, the next connection waits in the listener's backlog
        // until one ends.
        let Ok(permit) = Arc::clone(&permits).acquire_owned().await else {
            return Ok(());
        };
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            // One connection that fails never stops the server; a lack of
            // descriptors eases before the next try.
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let (service, gate) = (service.clone(), Arc::clone(&gate));
        tokio::spawn(async move {
            let _permit = permit;
            let answering = service_fn(move |request| {
                answer(
                    service.clone(),
                    Arc::clone(&gate),
                    bounds.body_read,
                    request,
                )
            });
            // The head's bound runs whenever the connection waits for a
            // request, so one that waits idle is closed too.
            let _ = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(bounds.head_read)
                .serve_connection(TokioIo::new(stream), answering)
                .await;
        });
    }
}

/// Runs [`serve_http`] on a runtime of its own at `address`, a loopback
/// address, telling `ready` the address it bound before it serves
/// (`artidir mcp --http`).
pub fn run_http(
    server: Server,
    address: SocketAddr,
    token: &str,
    ready: impl FnOnce(SocketAddr),
) -> Result<(), String> {
    if !address.ip().is_loopback() {
        return Err(format!("{address} is not a loopback address"));
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async move {
        let listener = TcpListener::bind(address)
            .await
            .map_err(|e| format!("{address}: {e}"))?;
        let bound = listener.local_addr().map_err(|e| e.to_string())?;
        ready(bound);
        serve_http(server, listener, token)
            .await
            .map_err(|e| e.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(HeaderName, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(name.clone(), HeaderValue::from_str(value).unwrap());
        }
        map
    }

    #[test]
    fn only_this_server_s_host_and_origin_with_the_token_pass() {
        let gate = Gate::new("127.0.0.1:7788".parse().unwrap(), "t0ken");
        let status = |pairs: &[(HeaderName, &str)]| {
            gate.refusal(&headers(pairs))
                .map_or(StatusCode::OK, |refused| refused.status())
        };
        let token = (AUTHORIZATION, "Bearer t0ken");
        assert_eq!(
            status(&[(HOST, "127.0.0.1:7788"), token.clone()]),
            StatusCode::OK
        );
        assert_eq!(
            status(&[(HOST, "LOCALHOST:7788"), token.clone()]),
            StatusCode::OK
        );
        assert_eq!(
            status(&[
                (HOST, "localhost:7788"),
                (ORIGIN, "http://localhost:7788"),
                (AUTHORIZATION, "bearer t0ken")
            ]),
            StatusCode::OK
        );
        for rebinding in [
            "evil.example:7788",
            "127.0.0.1",
            "127.0.0.1:7789",
            "0.0.0.0:7788",
        ] {
            assert_eq!(
                status(&[(HOST, rebinding), token.clone()]),
                StatusCode::FORBIDDEN,
                "{rebinding}"
            );
        }
        assert_eq!(
            status(std::slice::from_ref(&token)),
            StatusCode::FORBIDDEN,
            "no Host"
        );
        assert_eq!(
            status(&[
                (HOST, "127.0.0.1:7788"),
                (HOST, "127.0.0.1:7788"),
                token.clone()
            ]),
            StatusCode::FORBIDDEN,
            "two Hosts"
        );
        for origin in [
            "http://evil.example",
            "http://localhost:8080",
            "https://127.0.0.1:7788",
            "null",
        ] {
            assert_eq!(
                status(&[(HOST, "127.0.0.1:7788"), (ORIGIN, origin), token.clone()]),
                StatusCode::FORBIDDEN,
                "{origin}"
            );
        }
        for wrong in [
            "",
            "Bearer",
            "Bearer t0ke",
            "Bearer t0ken ",
            "Basic t0ken",
            "t0ken",
        ] {
            assert_eq!(
                status(&[(HOST, "127.0.0.1:7788"), (AUTHORIZATION, wrong)]),
                StatusCode::UNAUTHORIZED,
                "{wrong:?}"
            );
        }
        assert_eq!(
            status(&[(HOST, "127.0.0.1:7788")]),
            StatusCode::UNAUTHORIZED,
            "no token"
        );
    }

    #[test]
    fn a_refusal_asks_for_a_bearer_token_and_allows_no_other_origin() {
        let gate = Gate::new("[::1]:9".parse().unwrap(), "t0ken");
        assert_eq!(gate.hosts, ["[::1]:9", "localhost:9"]);
        let refused = gate.refusal(&headers(&[(HOST, "[::1]:9")])).unwrap();
        assert_eq!(refused.headers()[WWW_AUTHENTICATE], "Bearer");
        assert!(
            refused
                .headers()
                .keys()
                .all(|name| !name.as_str().starts_with("access-control-")),
            "no CORS allowance"
        );
    }

    #[test]
    fn equal_tokens_compare_whole() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"ab"));
        assert!(!same(b"", b"a"));
        assert_eq!(bearer(b"Bearer x"), Some(&b"x"[..]));
        assert_eq!(bearer(b"Bearerx"), None);
    }
}
