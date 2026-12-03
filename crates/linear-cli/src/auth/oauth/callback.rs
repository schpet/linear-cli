//! Receiving the authorization code: the loopback listener the browser is
//! redirected to, and the address or query the user pastes instead. Both go
//! through [`parse_callback_target`], which checks the state on every
//! callback, denials included.
use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Instant, timeout_at};

use super::pkce::State;
use super::{CALLBACK_ADDR, CALLBACK_PATH};

/// The longest authorization code accepted, in characters.
pub const MAX_CODE_LEN: usize = 512;
/// The longest `error` value accepted from a denied callback.
const MAX_ERROR_LEN: usize = 128;
/// The most bytes read from one connection, up to the end of its head.
const MAX_REQUEST_BYTES: usize = 8 * 1024;
/// How long one connection may take, from accept to the last byte of the
/// answer. A peer that sends nothing holds the listener no longer.
const CONNECTION_DEADLINE: Duration = Duration::from_secs(5);
/// How long to wait, after answering, for the browser to close its side, so
/// closing the socket never resets a response it has not read yet.
const LINGER: Duration = Duration::from_secs(1);
/// The registered redirect URI up to its path.
const CALLBACK_ORIGIN: &str = "http://127.0.0.1:47653";

/// An authorization code from a callback whose state matched. `Debug` never
/// shows it.
#[derive(Clone, Eq, PartialEq)]
pub struct AuthCode(String);

impl AuthCode {
    /// A code from known text, for tests.
    #[cfg(test)]
    pub(crate) fn from_text(text: &str) -> Self {
        Self(text.to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for AuthCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AuthCode(<redacted>)")
    }
}

/// A callback for this login attempt: approved with a code, or denied.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    Code(AuthCode),
    /// The user (or Linear) refused, with the `error` parameter, such as
    /// `access_denied`: visible ASCII of at most 128 characters.
    Denied {
        error: String,
    },
}

/// A callback parameter that may appear only once.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Param {
    Code,
    State,
    Error,
}

impl Param {
    fn name(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::State => "state",
            Self::Error => "error",
        }
    }
}

/// Why a callback was not accepted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejection {
    /// The path is not [`CALLBACK_PATH`].
    WrongPath,
    MissingQuery,
    /// A `%` not followed by two hex digits, or bytes that are not UTF-8.
    Encoding,
    /// A control character or anything outside visible ASCII, raw or
    /// percent-encoded.
    Character,
    Fragment,
    Duplicate(Param),
    CodeAndError,
    MissingState,
    WrongState,
    MissingCode,
    /// The code is empty, longer than [`MAX_CODE_LEN`] or not visible ASCII.
    InvalidCode,
    /// The error is empty, longer than 128 characters or not visible ASCII.
    InvalidError,
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongPath => write!(f, "its path is not {CALLBACK_PATH}"),
            Self::MissingQuery => f.write_str("it has no query string"),
            Self::Encoding => f.write_str("it has malformed percent-encoding"),
            Self::Character => f.write_str("it has a character other than visible ASCII"),
            Self::Fragment => f.write_str("it has a fragment"),
            Self::Duplicate(param) => write!(f, "it repeats the {} parameter", param.name()),
            Self::CodeAndError => f.write_str("it has both a code and an error"),
            Self::MissingState => f.write_str("it has no state"),
            Self::WrongState => f.write_str(
                "its state does not match this login attempt (is it from an older login?)",
            ),
            Self::MissingCode => f.write_str("it has neither a code nor an error"),
            Self::InvalidCode => f.write_str("its code is not a valid authorization code"),
            Self::InvalidError => f.write_str("its error is not a valid error code"),
        }
    }
}

impl std::error::Error for Rejection {}

/// Checks a callback's request target (`/oauth/callback?code=…&state=…`):
/// the code, or the denial, of a callback whose state is `expected`.
pub fn parse_callback_target(target: &str, expected: &State) -> Result<Outcome, Rejection> {
    if !target.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(Rejection::Character);
    }
    if target.contains('#') {
        return Err(Rejection::Fragment);
    }
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (target, None),
    };
    if path != CALLBACK_PATH {
        return Err(Rejection::WrongPath);
    }
    let Some(query) = query else {
        return Err(Rejection::MissingQuery);
    };
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let name = decode(name)?;
        let value = decode(value)?;
        let (slot, param) = match name.as_str() {
            "code" => (&mut code, Param::Code),
            "state" => (&mut state, Param::State),
            "error" => (&mut error, Param::Error),
            _ => continue,
        };
        if slot.replace(value).is_some() {
            return Err(Rejection::Duplicate(param));
        }
    }
    if code.is_some() && error.is_some() {
        return Err(Rejection::CodeAndError);
    }
    let Some(received) = state else {
        return Err(Rejection::MissingState);
    };
    if !expected.matches(&received) {
        return Err(Rejection::WrongState);
    }
    if let Some(error) = error {
        return if visible(&error, MAX_ERROR_LEN) {
            Ok(Outcome::Denied { error })
        } else {
            Err(Rejection::InvalidError)
        };
    }
    match code {
        None => Err(Rejection::MissingCode),
        Some(code) if visible(&code, MAX_CODE_LEN) => Ok(Outcome::Code(AuthCode(code))),
        Some(_) => Err(Rejection::InvalidCode),
    }
}

/// Non-empty visible ASCII of at most `max` characters.
fn visible(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && value.bytes().all(|byte| byte.is_ascii_graphic())
}

/// Decodes one form-encoded query component: `+` is a space and `%XX` a
/// byte. The result must be UTF-8 without control characters.
fn decode(text: &str) -> Result<String, Rejection> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut input = text.bytes();
    while let Some(byte) = input.next() {
        match byte {
            b'%' => {
                let high = input.next().and_then(hex_value);
                let low = input.next().and_then(hex_value);
                match (high, low) {
                    (Some(high), Some(low)) => bytes.push(high * 16 + low),
                    _ => return Err(Rejection::Encoding),
                }
            }
            b'+' => bytes.push(b' '),
            other => bytes.push(other),
        }
    }
    let decoded = String::from_utf8(bytes).map_err(|_| Rejection::Encoding)?;
    if decoded.chars().any(char::is_control) {
        return Err(Rejection::Character);
    }
    Ok(decoded)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Why pasted text was not accepted. Each reason is one line of guidance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PasteRejection {
    /// Neither an address nor a `code=…&state=…` query.
    Unrecognized,
    /// An address other than the registered redirect URI.
    WrongAddress,
    /// The callback address or query, refused.
    Callback(Rejection),
}

impl fmt::Display for PasteRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unrecognized => write!(
                f,
                "Paste the whole address of the page your browser landed on; it starts with \
                 {CALLBACK_ORIGIN}{CALLBACK_PATH}"
            ),
            Self::WrongAddress => write!(
                f,
                "That is not the CLI's callback address; it starts with \
                 {CALLBACK_ORIGIN}{CALLBACK_PATH}"
            ),
            Self::Callback(rejection) => write!(f, "That URL cannot be used: {rejection}"),
        }
    }
}

impl std::error::Error for PasteRejection {}

/// Checks text the user pasted: the address the browser landed on
/// (`http://127.0.0.1:47653/oauth/callback?…`, exactly that scheme, host,
/// port and path), or just its query (`code=…&state=…`, optionally after a
/// `?`). Surrounding whitespace is ignored.
pub fn parse_paste(input: &str, expected: &State) -> Result<Outcome, PasteRejection> {
    let input = input.trim();
    if let Some(target) = input.strip_prefix(CALLBACK_ORIGIN) {
        if !target.starts_with('/') {
            return Err(PasteRejection::WrongAddress);
        }
        return parse_callback_target(target, expected).map_err(|rejection| match rejection {
            Rejection::WrongPath => PasteRejection::WrongAddress,
            other => PasteRejection::Callback(other),
        });
    }
    if input.contains("://") {
        return Err(PasteRejection::WrongAddress);
    }
    let query = input.strip_prefix('?').unwrap_or(input);
    // A query starts with a parameter name, such as `code=`; anything else
    // (an address without its scheme, say) is not one.
    let first_name = query.split(['=', '&']).next().unwrap_or_default();
    let named = !first_name.is_empty()
        && first_name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    if !named || !query.contains('=') {
        return Err(PasteRejection::Unrecognized);
    }
    parse_callback_target(&format!("{CALLBACK_PATH}?{query}"), expected)
        .map_err(PasteRejection::Callback)
}

/// Something the listener ignored that the user may want to know about.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Warning {
    /// A request to the callback path that was refused; the wait goes on.
    Rejected(Rejection),
    /// A request whose `Host` header is not the listener's address.
    WrongHost,
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(rejection) => {
                write!(f, "Ignored a request to the login callback: {rejection}")
            }
            Self::WrongHost => {
                f.write_str("Ignored a request to the login callback addressed to a different host")
            }
        }
    }
}

/// The page or status a connection is answered with.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Page {
    Approved,
    Denied,
    BadRequest,
    NotFound,
    MethodNotAllowed,
    TooLarge,
}

impl Page {
    fn status(self) -> &'static str {
        match self {
            Self::Approved | Self::Denied => "200 OK",
            Self::BadRequest => "400 Bad Request",
            Self::NotFound => "404 Not Found",
            Self::MethodNotAllowed => "405 Method Not Allowed",
            Self::TooLarge => "431 Request Header Fields Too Large",
        }
    }

    fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::Approved => (
                "Return to the terminal",
                "Linear sent the authorization to the linear CLI. You can close this tab and \
                 return to the terminal.",
            ),
            Self::Denied => (
                "Authorization was denied",
                "Authorization was denied, so the linear CLI is not logged in. You can close \
                 this tab and return to the terminal.",
            ),
            Self::BadRequest => (
                "Bad request",
                "This is not the authorization the linear CLI is waiting for.",
            ),
            Self::NotFound => ("Not found", "There is nothing here."),
            Self::MethodNotAllowed => ("Method not allowed", "Only GET is accepted here."),
            Self::TooLarge => ("Request too large", "The request was too large."),
        }
    }

    /// The whole response. Fixed text: nothing from the request is
    /// reflected, and there are no scripts or external resources.
    fn response(self) -> Vec<u8> {
        let (title, message) = self.text();
        let body = format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
             <title>linear CLI: {title}</title>\n\
             <style>body{{font-family:system-ui,sans-serif;max-width:32rem;margin:4rem auto;\
             padding:0 1rem;line-height:1.5}}</style>\n</head>\n<body>\n<h1>{title}</h1>\n\
             <p>{message}</p>\n</body>\n</html>\n"
        );
        let allow = match self {
            Self::MethodNotAllowed => "Allow: GET\r\n",
            Self::Approved | Self::Denied | Self::BadRequest | Self::NotFound | Self::TooLarge => {
                ""
            }
        };
        let head = format!(
            "HTTP/1.1 {}\r\n\
             Content-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\
             Cache-Control: no-store\r\n\
             Referrer-Policy: no-referrer\r\n\
             Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
             X-Content-Type-Options: nosniff\r\n\
             {allow}\r\n",
            self.status(),
            body.len()
        );
        let mut response = head.into_bytes();
        response.extend_from_slice(body.as_bytes());
        response
    }
}

/// What reading one connection's head found.
enum Head {
    Complete(Vec<u8>),
    TooLarge,
    Closed,
}

/// What to do after answering one connection.
enum Decision {
    Done(Outcome),
    Continue(Option<Warning>),
}

/// The loopback listener the browser is redirected to.
pub struct CallbackListener {
    listener: TcpListener,
    /// The `Host` header a valid request carries: the bound address.
    host: String,
}

impl CallbackListener {
    /// Binds [`CALLBACK_ADDR`], `127.0.0.1:47653`, and nothing else.
    pub async fn bind() -> io::Result<Self> {
        Self::bind_at(CALLBACK_ADDR).await
    }

    /// Binds `addr`; tests use port 0.
    pub(crate) async fn bind_at(addr: SocketAddr) -> io::Result<Self> {
        let listener = TcpListener::bind(addr).await?;
        let host = listener.local_addr()?.to_string();
        Ok(Self { listener, host })
    }

    #[cfg(test)]
    fn local_addr(&self) -> SocketAddr {
        self.listener.local_addr().expect("a bound listener")
    }

    /// Waits for the callback of the login whose state is `expected`.
    ///
    /// Connections are handled one at a time, each within 5 seconds. Other
    /// paths get 404 and other methods 405; a refused callback (a wrong
    /// state, say) gets 400 and a call to `warn`. None of those ends the
    /// wait. A callback with the right state is answered with a fixed page,
    /// fully written before this returns its outcome.
    ///
    /// Fails only if accepting connections fails for a reason other than a
    /// peer that hung up first.
    pub async fn next(
        &self,
        expected: &State,
        warn: &mut dyn FnMut(Warning),
    ) -> io::Result<Outcome> {
        loop {
            let mut stream = match self.listener.accept().await {
                Ok((stream, _)) => stream,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            };
            match self.handle(&mut stream, expected).await {
                Decision::Done(outcome) => return Ok(outcome),
                Decision::Continue(Some(warning)) => warn(warning),
                Decision::Continue(None) => {}
            }
        }
    }

    async fn handle(&self, stream: &mut TcpStream, expected: &State) -> Decision {
        let deadline = Instant::now() + CONNECTION_DEADLINE;
        let (page, decision) = match timeout_at(deadline, read_head(stream)).await {
            // Too slow, or gone: nothing to answer.
            Err(_) | Ok(Err(_) | Ok(Head::Closed)) => return Decision::Continue(None),
            Ok(Ok(Head::TooLarge)) => (Page::TooLarge, Decision::Continue(None)),
            Ok(Ok(Head::Complete(head))) => self.classify(&head, expected),
        };
        // The outcome stands even if the browser stops reading: the page is
        // a courtesy, and the terminal reports what happens next.
        let _answered = timeout_at(deadline, answer(stream, page)).await;
        decision
    }

    /// The answer to one request head (without its final blank line).
    fn classify(&self, head: &[u8], expected: &State) -> (Page, Decision) {
        let ignore = |page| (page, Decision::Continue(None));
        let Ok(head) = std::str::from_utf8(head) else {
            return ignore(Page::BadRequest);
        };
        let mut lines = head.split("\r\n");
        let mut request_line = lines.next().unwrap_or_default().split(' ');
        let (Some(method), Some(target), Some(version), None) = (
            request_line.next(),
            request_line.next(),
            request_line.next(),
            request_line.next(),
        ) else {
            return ignore(Page::BadRequest);
        };
        if !matches!(version, "HTTP/1.1" | "HTTP/1.0") {
            return ignore(Page::BadRequest);
        }
        if method != "GET" {
            return ignore(Page::MethodNotAllowed);
        }
        let mut hosts = lines
            .filter_map(|line| line.split_once(':'))
            .filter(|(name, _)| name.eq_ignore_ascii_case("host"))
            .map(|(_, value)| value.trim_matches([' ', '\t']));
        if !(hosts.next() == Some(self.host.as_str()) && hosts.next().is_none()) {
            return (
                Page::BadRequest,
                Decision::Continue(Some(Warning::WrongHost)),
            );
        }
        match parse_callback_target(target, expected) {
            Ok(outcome @ Outcome::Code(_)) => (Page::Approved, Decision::Done(outcome)),
            Ok(outcome @ Outcome::Denied { .. }) => (Page::Denied, Decision::Done(outcome)),
            Err(Rejection::WrongPath) => ignore(Page::NotFound),
            Err(rejection) => (
                Page::BadRequest,
                Decision::Continue(Some(Warning::Rejected(rejection))),
            ),
        }
    }
}

/// Reads up to the end of the request head, at most [`MAX_REQUEST_BYTES`].
async fn read_head(stream: &mut TcpStream) -> io::Result<Head> {
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 1024];
    loop {
        let room = MAX_REQUEST_BYTES.saturating_sub(buffer.len());
        if room == 0 {
            return Ok(Head::TooLarge);
        }
        let window = chunk
            .get_mut(..room.min(1024))
            .expect("the window fits the chunk");
        let read = stream.read(window).await?;
        if read == 0 {
            return Ok(Head::Closed);
        }
        buffer.extend_from_slice(window.get(..read).expect("read fits the window"));
        if let Some(end) = buffer.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
            buffer.truncate(end);
            return Ok(Head::Complete(buffer));
        }
    }
}

/// Writes the whole page, flushes, shuts down the write half, then waits
/// briefly for the browser to close its side before the socket is dropped.
async fn answer(stream: &mut TcpStream, page: Page) -> io::Result<()> {
    stream.write_all(&page.response()).await?;
    stream.flush().await?;
    stream.shutdown().await?;
    let linger = Instant::now() + LINGER;
    let mut sink = [0_u8; 512];
    loop {
        match timeout_at(linger, stream.read(&mut sink)).await {
            Err(_) | Ok(Ok(0) | Err(_)) => return Ok(()),
            Ok(Ok(_)) => {}
        }
    }
}

#[cfg(test)]
mod tests;
