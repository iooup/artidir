//! JSON values as exact text across the SDK. The SDK parses a request's
//! `arguments` and holds a result's `structuredContent` as maps that sort
//! keys and round number literals, but a JSON value a tool reads or writes
//! keeps its key order, number literals, and escapes
//! (`spec/refs-and-storage.md` §5.4, `spec/bridge.md` §4). So the reader
//! that carries client messages to the SDK passes every byte on and keeps
//! each `tools/call`'s raw `arguments` aside by request id; and the writer
//! that carries the SDK's messages out puts a tool's exact texts back into
//! its response line — a result's, or a refusal's `data`, which carries a
//! conflict's current value as the file's text (`spec/api.md` §5).
//!
//! Over HTTP each request carries its own texts instead (`Request`), since
//! stateless clients may reuse one id at the same time.

use serde_json::Value;
use serde_json::value::RawValue;
use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, ready};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// A client message line longer than this is passed on but not kept: the
/// most an HTTP request's body may hold, the largest write as base64 and
/// its envelope, so a message kept exact on one transport is one the other
/// takes.
const LINE_MAX_BYTES: usize = crate::loopback::BODY_MAX_BYTES;
/// Entries kept for requests in flight; the oldest go first, so a request
/// refused before it reaches a tool never holds memory for long.
const KEPT_MAX: usize = 64;

/// What one tool call's response carries as exact text.
pub(crate) struct Texts {
    /// `structuredContent`.
    pub(crate) structured: Box<RawValue>,
    /// `content`: the text mirror.
    pub(crate) content: Box<RawValue>,
}

/// Where one tool call's exact texts come from and go.
pub(crate) enum Channel {
    /// A newline-delimited stream: kept by request id between its reader
    /// and its writer.
    Stream(Option<Value>),
    /// One HTTP request, which carries them itself.
    Request(Arc<Request>),
}

/// One HTTP request's exact texts: whether it is a `tools/call`, the raw
/// `arguments` it sent, and the texts its tool keeps for the response.
#[derive(Default)]
pub(crate) struct Request {
    call: bool,
    arguments: Option<Box<RawValue>>,
    kept: Mutex<Option<Texts>>,
}

impl Request {
    /// The texts of the request whose body is `body`.
    pub(crate) fn of(body: &[u8]) -> Request {
        let message: Option<BTreeMap<String, Box<RawValue>>> = serde_json::from_slice(body).ok();
        let call = message.as_ref().is_some_and(|m| {
            m.get("method")
                .and_then(|method| serde_json::from_str::<String>(method.get()).ok())
                .is_some_and(|method| method == "tools/call")
        });
        Request {
            call,
            arguments: call_arguments(body).map(|(_, arguments)| arguments),
            kept: Mutex::default(),
        }
    }

    /// Whether the request is a `tools/call`, whose response may carry
    /// exact texts.
    pub(crate) fn is_call(&self) -> bool {
        self.call
    }

    /// The raw `arguments` the client sent.
    pub(crate) fn arguments(&self) -> Option<Box<RawValue>> {
        self.arguments.clone()
    }

    /// Keeps the texts the response is to carry.
    pub(crate) fn keep(&self, texts: Texts) {
        *self.kept.lock().unwrap_or_else(PoisonError::into_inner) = Some(texts);
    }

    /// The response body `body` with the kept texts in place: in the one
    /// JSON-RPC message, or in the event of a stream that carries the
    /// result. Unchanged without kept texts or a result to hold them.
    pub(crate) fn rewrite(&self, body: &[u8], event_stream: bool) -> Option<Vec<u8>> {
        let texts = self
            .kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        if !event_stream {
            let message = serde_json::from_slice(body).ok()?;
            return with_texts(message, texts);
        }
        let text = std::str::from_utf8(body).ok()?;
        let mut texts = Some(texts);
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let data = line
                .strip_prefix("data:")
                .map(|d| d.trim_start_matches(' ').trim_end_matches(['\r', '\n']));
            let replaced = data
                .and_then(|data| serde_json::from_str(data).ok())
                .filter(|message: &BTreeMap<String, Box<RawValue>>| message.contains_key("result"))
                .and_then(|message| with_texts(message, texts.take()?));
            match replaced.and_then(|bytes| String::from_utf8(bytes).ok()) {
                Some(message) => {
                    out.push_str("data: ");
                    out.push_str(&message);
                    out.push('\n');
                }
                None => out.push_str(line),
            }
        }
        texts.is_none().then(|| out.into_bytes())
    }
}

/// `message`, a JSON-RPC response, with `texts` as its result's
/// `structuredContent` and `content`; none when it carries no result.
fn with_texts(mut message: BTreeMap<String, Box<RawValue>>, texts: Texts) -> Option<Vec<u8>> {
    let mut result: BTreeMap<String, Box<RawValue>> =
        serde_json::from_str(message.get("result")?.get()).ok()?;
    result.insert("structuredContent".to_owned(), texts.structured);
    result.insert("content".to_owned(), texts.content);
    message.insert(
        "result".to_owned(),
        RawValue::from_string(serde_json::to_string(&result).ok()?).ok()?,
    );
    serde_json::to_vec(&message).ok()
}

/// Values kept by request id, each taken once.
struct Kept<T> {
    entries: Mutex<VecDeque<(String, T)>>,
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Kept {
            entries: Mutex::new(VecDeque::new()),
        }
    }
}

impl<T> Kept<T> {
    fn put(&self, id: String, value: T) {
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        entries.retain(|(key, _)| *key != id);
        if entries.len() == KEPT_MAX {
            entries.pop_front();
        }
        entries.push_back((id, value));
    }

    fn take(&self, id: &str) -> Option<T> {
        let mut entries = self.entries.lock().ok()?;
        let at = entries.iter().position(|(key, _)| key == id)?;
        entries.remove(at).map(|(_, value)| value)
    }
}

/// The raw arguments of requests coming in and the exact texts of results
/// going out, by request id (as canonical JSON text).
#[derive(Default)]
pub(crate) struct Exactness {
    arguments: Kept<Box<RawValue>>,
    results: Kept<Texts>,
}

impl Exactness {
    /// The raw arguments of the request with this id.
    pub(crate) fn arguments(&self, id: &Value) -> Option<Box<RawValue>> {
        self.arguments.take(&id.to_string())
    }

    /// The exact texts the response to this request carries.
    pub(crate) fn keep_result(&self, id: &Value, texts: Texts) {
        self.results.put(id.to_string(), texts);
    }

    /// Keeps the arguments of `line` when it is a `tools/call` request.
    fn note(&self, line: &[u8]) {
        if let Some((id, arguments)) = call_arguments(line) {
            self.arguments.put(id, arguments);
        }
    }

    /// `line` with a kept result's exact texts in place, or unchanged.
    fn rewrite(&self, line: Vec<u8>) -> Vec<u8> {
        self.rewritten(&line).unwrap_or(line)
    }

    fn rewritten(&self, line: &[u8]) -> Option<Vec<u8>> {
        let message: BTreeMap<String, Box<RawValue>> = serde_json::from_slice(line).ok()?;
        let id: Value = serde_json::from_str(message.get("id")?.get()).ok()?;
        message.get("result")?;
        let texts = self.results.take(&id.to_string())?;
        let mut out = with_texts(message, texts)?;
        out.push(b'\n');
        Some(out)
    }
}

/// The id, canonical, and raw `params.arguments` of a `tools/call` request.
fn call_arguments(line: &[u8]) -> Option<(String, Box<RawValue>)> {
    let message: BTreeMap<String, Box<RawValue>> = serde_json::from_slice(line).ok()?;
    let method: String = serde_json::from_str(message.get("method")?.get()).ok()?;
    if method != "tools/call" {
        return None;
    }
    let id: Value = serde_json::from_str(message.get("id")?.get()).ok()?;
    let params: BTreeMap<String, Box<RawValue>> =
        serde_json::from_str(message.get("params")?.get()).ok()?;
    let arguments = params.get("arguments")?;
    arguments
        .get()
        .trim_start()
        .starts_with('{')
        .then(|| (id.to_string(), arguments.clone()))
}

/// A reader of newline-delimited client messages that notes the raw
/// arguments of each `tools/call` as it passes.
pub struct ExactReader<R> {
    inner: R,
    line: Vec<u8>,
    overflow: bool,
    exact: std::sync::Arc<Exactness>,
}

impl<R> ExactReader<R> {
    pub(crate) fn new(inner: R, exact: std::sync::Arc<Exactness>) -> ExactReader<R> {
        ExactReader {
            inner,
            line: Vec::new(),
            overflow: false,
            exact,
        }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for ExactReader<R> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let polled = Pin::new(&mut this.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = polled {
            for &byte in buf.filled().get(before..).unwrap_or_default() {
                if byte == b'\n' {
                    if !this.overflow {
                        this.exact.note(&this.line);
                    }
                    this.line.clear();
                    this.overflow = false;
                } else if this.line.len() < LINE_MAX_BYTES {
                    this.line.push(byte);
                } else {
                    this.overflow = true;
                }
            }
        }
        polled
    }
}

/// A writer of newline-delimited server messages that puts each kept
/// result's exact texts into its response line.
pub struct ExactWriter<W> {
    inner: W,
    line: Vec<u8>,
    out: Vec<u8>,
    written: usize,
    exact: std::sync::Arc<Exactness>,
}

impl<W> ExactWriter<W> {
    pub(crate) fn new(inner: W, exact: std::sync::Arc<Exactness>) -> ExactWriter<W> {
        ExactWriter {
            inner,
            line: Vec::new(),
            out: Vec::new(),
            written: 0,
            exact,
        }
    }
}

impl<W: AsyncWrite + Unpin> ExactWriter<W> {
    /// Writes out what a finished line left, before anything else.
    fn drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while let Some(rest) = self.out.get(self.written..).filter(|r| !r.is_empty()) {
            let n = ready!(Pin::new(&mut self.inner).poll_write(cx, rest))?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.written += n;
        }
        self.out.clear();
        self.written = 0;
        Poll::Ready(Ok(()))
    }
}

impl<W: AsyncWrite + Unpin> AsyncWrite for ExactWriter<W> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        ready!(this.drain(cx))?;
        match buf.iter().position(|&b| b == b'\n') {
            Some(end) => {
                this.line
                    .extend_from_slice(buf.get(..=end).unwrap_or_default());
                this.out = this.exact.rewrite(std::mem::take(&mut this.line));
                Poll::Ready(Ok(end + 1))
            }
            None => {
                this.line.extend_from_slice(buf);
                Poll::Ready(Ok(buf.len()))
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.drain(cx))?;
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.out.is_empty() && !this.line.is_empty() {
            this.out = std::mem::take(&mut this.line);
        }
        ready!(this.drain(cx))?;
        Pin::new(&mut this.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    use tokio::io::AsyncWriteExt;

    #[test]
    fn only_a_tools_call_keeps_its_arguments_byte_for_byte() {
        let exact = Exactness::default();
        exact.note(br#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"arti_save","arguments":{"z":1.50,"a":12345678901234567890}}}"#);
        exact.note(br#"{"jsonrpc":"2.0","id":8,"method":"tools/list"}"#);
        exact.note(
            br#"{"jsonrpc":"2.0","id":"s","method":"tools/call","params":{"arguments":[1]}}"#,
        );
        exact.note(b"not json");
        assert_eq!(
            exact.arguments(&json!(7)).map(|raw| raw.get().to_owned()),
            Some(r#"{"z":1.50,"a":12345678901234567890}"#.to_owned())
        );
        assert!(exact.arguments(&json!(7)).is_none(), "taken once");
        assert!(exact.arguments(&json!(8)).is_none());
        assert!(
            exact.arguments(&json!("s")).is_none(),
            "arguments are an object"
        );
    }

    #[test]
    fn the_oldest_entries_go_first() {
        let exact = Exactness::default();
        for id in 0..=KEPT_MAX {
            exact.note(
                format!(r#"{{"id":{id},"method":"tools/call","params":{{"arguments":{{}}}}}}"#)
                    .as_bytes(),
            );
        }
        assert!(exact.arguments(&json!(0)).is_none());
        assert!(exact.arguments(&json!(KEPT_MAX)).is_some());
    }

    /// A line keeps its arguments up to the bound an HTTP body has, so a
    /// message kept exact on one transport is one the other takes.
    #[tokio::test]
    async fn a_line_keeps_its_arguments_up_to_the_body_bound() {
        use tokio::io::AsyncReadExt;
        let line = |id: u32, len: usize| {
            let head = format!(
                r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"arguments":{{"p":""#
            );
            let tail = r#""}}}"#;
            let pad = "x".repeat(len - head.len() - tail.len());
            format!("{head}{pad}{tail}\n")
        };
        let max = crate::loopback::BODY_MAX_BYTES;
        let input = format!("{}{}", line(1, max), line(2, max + 1));
        let exact = Arc::new(Exactness::default());
        let mut reader = ExactReader::new(input.as_bytes(), exact.clone());
        let mut passed = Vec::new();
        reader.read_to_end(&mut passed).await.unwrap();
        assert_eq!(passed.len(), input.len(), "every byte passes on");
        assert!(exact.arguments(&json!(1)).is_some(), "at the bound, kept");
        assert!(exact.arguments(&json!(2)).is_none(), "past it, not");
    }

    fn raw(text: &str) -> Box<RawValue> {
        RawValue::from_string(text.to_owned()).unwrap()
    }

    #[tokio::test]
    async fn a_kept_result_goes_out_as_its_exact_text_and_others_unchanged() {
        let exact = Arc::new(Exactness::default());
        exact.keep_result(
            &json!(3),
            Texts {
                structured: raw(r#"{"z":1.50,"a":1}"#),
                content: raw(r#"[{"type":"text","text":"t"}]"#),
            },
        );
        let mut out = Vec::new();
        let mut writer = ExactWriter::new(&mut out, exact.clone());
        let sorted = r#"{"jsonrpc":"2.0","id":3,"result":{"content":[{"text":"x","type":"text"}],"isError":false,"structuredContent":{"a":1,"z":1.5}}}"#;
        let other = r#"{"jsonrpc":"2.0","id":4,"result":{"tools":[]}}"#;
        // Written in pieces, as a framed writer may.
        let (head, tail) = sorted.split_at(20);
        writer.write_all(head.as_bytes()).await.unwrap();
        writer.write_all(tail.as_bytes()).await.unwrap();
        writer
            .write_all(format!("\n{other}\n").as_bytes())
            .await
            .unwrap();
        writer.flush().await.unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            r#"{"id":3,"jsonrpc":"2.0","result":{"content":[{"type":"text","text":"t"}],"isError":false,"structuredContent":{"z":1.50,"a":1}}}"#
        );
        assert_eq!(lines[1], other, "untouched");
        assert!(text.ends_with('\n'));
    }
}
