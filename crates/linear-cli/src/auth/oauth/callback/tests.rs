use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::thread;

use super::*;

const STATE: &str = "s7ate-abc_123";

fn state() -> State {
    State::from_text(STATE)
}

fn target(query: &str) -> Result<Outcome, Rejection> {
    parse_callback_target(&format!("/oauth/callback?{query}"), &state())
}

fn code(text: &str) -> Outcome {
    Outcome::Code(AuthCode(text.to_owned()))
}

#[test]
fn a_matching_callback_gives_its_code() {
    assert_eq!(
        target(&format!("code=abc123&state={STATE}")),
        Ok(code("abc123"))
    );
    // Order, unknown parameters, empty pairs and percent-encoding don't matter.
    assert_eq!(
        target(&format!("state={STATE}&&foo=bar&code=a%2Fb%2Bc~")),
        Ok(code("a/b+c~"))
    );
    assert_eq!(
        target("code=x&state=s7ate%2Dabc%5F123"),
        Ok(code("x")),
        "an encoded state still matches"
    );
}

#[test]
fn a_denial_with_the_right_state_is_an_outcome() {
    assert_eq!(
        target(&format!(
            "error=access_denied&error_description=The+user+said+no&state={STATE}"
        )),
        Ok(Outcome::Denied {
            error: "access_denied".to_owned()
        })
    );
}

#[test]
fn the_state_is_checked_for_codes_and_denials() {
    assert_eq!(target("code=abc&state=other"), Err(Rejection::WrongState));
    assert_eq!(
        target("error=access_denied&state=other"),
        Err(Rejection::WrongState)
    );
    assert_eq!(target("code=abc"), Err(Rejection::MissingState));
    assert_eq!(target("error=access_denied"), Err(Rejection::MissingState));
    assert_eq!(target("code=abc&state="), Err(Rejection::WrongState));
}

#[test]
fn malformed_callbacks_are_rejected() {
    let long = "a".repeat(MAX_CODE_LEN + 1);
    let longest = "a".repeat(MAX_CODE_LEN);
    let cases: Vec<(String, Rejection)> = vec![
        ("/oauth/callbackx?code=a".to_owned(), Rejection::WrongPath),
        ("/favicon.ico".to_owned(), Rejection::WrongPath),
        ("/".to_owned(), Rejection::WrongPath),
        ("/oauth/callback".to_owned(), Rejection::MissingQuery),
        (
            format!("/oauth/callback?code=a&state={STATE}#frag"),
            Rejection::Fragment,
        ),
        (
            format!("/oauth/callback?code=a%2&state={STATE}"),
            Rejection::Encoding,
        ),
        (
            format!("/oauth/callback?code=a%zz&state={STATE}"),
            Rejection::Encoding,
        ),
        (
            format!("/oauth/callback?code=%ff&state={STATE}"),
            Rejection::Encoding,
        ),
        (
            format!("/oauth/callback?code=a%0Ab&state={STATE}"),
            Rejection::Character,
        ),
        (
            format!("/oauth/callback?code=a%00&state={STATE}"),
            Rejection::Character,
        ),
        (
            format!("/oauth/callback?code=a b&state={STATE}"),
            Rejection::Character,
        ),
        (
            format!("/oauth/callback?code=\u{e9}&state={STATE}"),
            Rejection::Character,
        ),
        (
            format!("/oauth/callback?code=a&code=b&state={STATE}"),
            Rejection::Duplicate(Param::Code),
        ),
        (
            format!("/oauth/callback?code=a&state={STATE}&state={STATE}"),
            Rejection::Duplicate(Param::State),
        ),
        (
            format!("/oauth/callback?error=x&error=y&state={STATE}"),
            Rejection::Duplicate(Param::Error),
        ),
        (
            format!("/oauth/callback?code=a&error=access_denied&state={STATE}"),
            Rejection::CodeAndError,
        ),
        (
            format!("/oauth/callback?state={STATE}"),
            Rejection::MissingCode,
        ),
        (
            format!("/oauth/callback?code=&state={STATE}"),
            Rejection::InvalidCode,
        ),
        (
            format!("/oauth/callback?code&state={STATE}"),
            Rejection::InvalidCode,
        ),
        (
            format!("/oauth/callback?code={long}&state={STATE}"),
            Rejection::InvalidCode,
        ),
        (
            format!("/oauth/callback?code=a+b&state={STATE}"),
            Rejection::InvalidCode,
        ),
        (
            format!("/oauth/callback?code=caf%C3%A9&state={STATE}"),
            Rejection::InvalidCode,
        ),
        (
            format!("/oauth/callback?error=&state={STATE}"),
            Rejection::InvalidError,
        ),
        (
            format!("/oauth/callback?error=no+way&state={STATE}"),
            Rejection::InvalidError,
        ),
    ];
    for (request_target, rejection) in cases {
        assert_eq!(
            parse_callback_target(&request_target, &state()),
            Err(rejection),
            "{request_target}"
        );
    }
    assert_eq!(
        target(&format!("code={longest}&state={STATE}")),
        Ok(code(&longest))
    );
}

#[test]
fn rejections_never_echo_the_input() {
    let rejection = target("code=SECRET&state=WRONG").expect_err("wrong state");
    assert!(!rejection.to_string().contains("SECRET"));
    assert!(!format!("{:?}", code("SECRET")).contains("SECRET"));
}

#[test]
fn a_paste_may_be_the_whole_address_or_its_query() {
    let url = format!("http://127.0.0.1:47653/oauth/callback?code=abc&state={STATE}");
    for input in [
        url.clone(),
        format!("  {url}\n"),
        format!("code=abc&state={STATE}"),
        format!("?code=abc&state={STATE}"),
        format!(" state={STATE}&code=abc "),
    ] {
        assert_eq!(parse_paste(&input, &state()), Ok(code("abc")), "{input}");
    }
    assert_eq!(
        parse_paste(&format!("error=access_denied&state={STATE}"), &state()),
        Ok(Outcome::Denied {
            error: "access_denied".to_owned()
        })
    );
}

#[test]
fn other_pastes_are_refused_with_a_reason() {
    let query = format!("code=abc&state={STATE}");
    let cases = [
        (
            format!("https://127.0.0.1:47653/oauth/callback?{query}"),
            PasteRejection::WrongAddress,
        ),
        (
            format!("HTTP://127.0.0.1:47653/oauth/callback?{query}"),
            PasteRejection::WrongAddress,
        ),
        (
            format!("http://localhost:47653/oauth/callback?{query}"),
            PasteRejection::WrongAddress,
        ),
        (
            format!("http://127.0.0.1:47654/oauth/callback?{query}"),
            PasteRejection::WrongAddress,
        ),
        (
            format!("http://127.0.0.1:476530/oauth/callback?{query}"),
            PasteRejection::WrongAddress,
        ),
        (
            format!("http://127.0.0.1:47653/other?{query}"),
            PasteRejection::WrongAddress,
        ),
        (
            format!("http://127.0.0.1:47653?{query}"),
            PasteRejection::WrongAddress,
        ),
        (
            format!("https://linear.app/oauth/authorize?{query}"),
            PasteRejection::WrongAddress,
        ),
        (
            format!("127.0.0.1:47653/oauth/callback?{query}"),
            PasteRejection::Unrecognized,
        ),
        ("abc".to_owned(), PasteRejection::Unrecognized),
        (String::new(), PasteRejection::Unrecognized),
        ("=abc".to_owned(), PasteRejection::Unrecognized),
        (
            "http://127.0.0.1:47653/oauth/callback?code=abc&state=nope".to_owned(),
            PasteRejection::Callback(Rejection::WrongState),
        ),
        (
            "http://127.0.0.1:47653/oauth/callback".to_owned(),
            PasteRejection::Callback(Rejection::MissingQuery),
        ),
        (
            format!("http://127.0.0.1:47653/oauth/callback?{query}#x"),
            PasteRejection::Callback(Rejection::Fragment),
        ),
        (
            "code=abc".to_owned(),
            PasteRejection::Callback(Rejection::MissingState),
        ),
        (
            format!("code=a b&state={STATE}"),
            PasteRejection::Callback(Rejection::Character),
        ),
    ];
    for (input, rejection) in cases {
        assert_eq!(parse_paste(&input, &state()), Err(rejection), "{input}");
        let guidance = rejection.to_string();
        assert!(!guidance.contains('\n'), "{guidance}");
    }
    assert_eq!(
        PasteRejection::Unrecognized.to_string(),
        "Paste the whole address of the page your browser landed on; it starts with \
         http://127.0.0.1:47653/oauth/callback"
    );
}

#[test]
fn the_callback_origin_is_the_redirect_uri_s() {
    assert_eq!(
        format!("{CALLBACK_ORIGIN}{CALLBACK_PATH}"),
        super::super::REDIRECT_URI
    );
}

// ---------------------------------------------------------------------------
// The listener

/// Sends `request` raw and returns everything the listener wrote before it
/// closed the connection.
fn exchange(addr: SocketAddr, request: &[u8]) -> String {
    let mut stream = TcpStream::connect(addr).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("read timeout");
    stream.write_all(request).expect("send");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).expect("read to the end");
    String::from_utf8(response).expect("UTF-8 response")
}

fn get(addr: SocketAddr, target: &str) -> String {
    let request = format!("GET {target} HTTP/1.1\r\nHost: {addr}\r\nAccept: */*\r\n\r\n");
    exchange(addr, request.as_bytes())
}

fn good_target() -> String {
    format!("/oauth/callback?code=the-code&state={STATE}")
}

/// Runs `client` on a thread against a fresh listener and waits for the
/// listener's outcome.
async fn listen(
    client: impl FnOnce(SocketAddr) -> Vec<String> + Send + 'static,
) -> (Outcome, Vec<String>, Vec<Warning>) {
    let listener = CallbackListener::bind_at("127.0.0.1:0".parse().expect("address"))
        .await
        .expect("bind");
    let addr = listener.local_addr();
    let client = thread::spawn(move || client(addr));
    let mut warnings = Vec::new();
    let outcome = listener
        .next(&state(), &mut |warning| warnings.push(warning))
        .await
        .expect("listen");
    let responses = client.join().expect("client thread");
    (outcome, responses, warnings)
}

fn status_line(response: &str) -> &str {
    response.lines().next().expect("status line")
}

fn header<'a>(response: &'a str, name: &str) -> Option<&'a str> {
    let head = response.split("\r\n\r\n").next().expect("head");
    head.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

fn body(response: &str) -> &str {
    response.split_once("\r\n\r\n").expect("head and body").1
}

#[tokio::test(flavor = "current_thread")]
async fn a_favicon_request_does_not_end_the_wait() {
    let (outcome, responses, warnings) =
        listen(|addr| vec![get(addr, "/favicon.ico"), get(addr, &good_target())]).await;
    assert_eq!(outcome, code("the-code"));
    assert_eq!(status_line(&responses[0]), "HTTP/1.1 404 Not Found");
    assert_eq!(status_line(&responses[1]), "HTTP/1.1 200 OK");
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn the_success_page_is_complete_and_fixed() {
    let (_, responses, _) = listen(|addr| vec![get(addr, &good_target())]).await;
    let response = &responses[0];
    assert_eq!(status_line(response), "HTTP/1.1 200 OK");
    assert_eq!(
        header(response, "content-type"),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(header(response, "connection"), Some("close"));
    assert_eq!(header(response, "cache-control"), Some("no-store"));
    assert_eq!(header(response, "referrer-policy"), Some("no-referrer"));
    // The client read the whole body before the socket closed.
    let length: usize = header(response, "content-length")
        .expect("content length")
        .parse()
        .expect("number");
    assert_eq!(body(response).len(), length);
    assert!(body(response).contains("You can close this tab and return to the terminal."));
    assert!(body(response).ends_with("</html>\n"));
    assert!(!response.contains("the-code"), "nothing is reflected");
    assert!(!response.contains(STATE), "nothing is reflected");
    assert!(!response.contains("<script"), "no scripts");
    assert!(!body(response).contains("http"), "no external resources");
}

#[tokio::test(flavor = "current_thread")]
async fn a_wrong_state_warns_and_the_wait_goes_on() {
    let (outcome, responses, warnings) = listen(|addr| {
        vec![
            get(addr, "/oauth/callback?code=stale&state=old"),
            get(addr, &good_target()),
        ]
    })
    .await;
    assert_eq!(outcome, code("the-code"));
    assert_eq!(status_line(&responses[0]), "HTTP/1.1 400 Bad Request");
    assert!(!responses[0].contains("stale"));
    assert_eq!(warnings, [Warning::Rejected(Rejection::WrongState)]);
}

#[tokio::test(flavor = "current_thread")]
async fn a_denial_ends_the_wait_with_the_denied_page() {
    let (outcome, responses, warnings) = listen(|addr| {
        vec![get(
            addr,
            &format!("/oauth/callback?error=access_denied&state={STATE}"),
        )]
    })
    .await;
    assert_eq!(
        outcome,
        Outcome::Denied {
            error: "access_denied".to_owned()
        }
    );
    assert_eq!(status_line(&responses[0]), "HTTP/1.1 200 OK");
    assert!(body(&responses[0]).contains("Authorization was denied"));
    assert!(!responses[0].contains("access_denied"));
    assert!(warnings.is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn an_oversized_request_is_refused() {
    let (outcome, responses, _) = listen(|addr| {
        let padding = "x".repeat(MAX_REQUEST_BYTES);
        let oversized = format!(
            "GET {} HTTP/1.1\r\nHost: {addr}\r\nX-Padding: {padding}\r\n\r\n",
            good_target()
        );
        vec![
            exchange(addr, oversized.as_bytes()),
            get(addr, &good_target()),
        ]
    })
    .await;
    assert_eq!(
        status_line(&responses[0]),
        "HTTP/1.1 431 Request Header Fields Too Large"
    );
    assert_eq!(outcome, code("the-code"));
}

#[tokio::test(flavor = "current_thread")]
async fn other_methods_are_refused() {
    let (outcome, responses, warnings) = listen(|addr| {
        let post = format!(
            "POST {} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 0\r\n\r\n",
            good_target()
        );
        vec![exchange(addr, post.as_bytes()), get(addr, &good_target())]
    })
    .await;
    assert_eq!(
        status_line(&responses[0]),
        "HTTP/1.1 405 Method Not Allowed"
    );
    assert_eq!(header(&responses[0], "allow"), Some("GET"));
    assert_eq!(outcome, code("the-code"));
    assert!(warnings.is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn a_request_for_another_host_is_refused() {
    let (outcome, responses, warnings) = listen(|addr| {
        let target = good_target();
        let wrong = format!(
            "GET {target} HTTP/1.1\r\nHost: evil.example:{}\r\n\r\n",
            addr.port()
        );
        let localhost = format!(
            "GET {target} HTTP/1.1\r\nHost: localhost:{}\r\n\r\n",
            addr.port()
        );
        let missing = format!("GET {target} HTTP/1.1\r\n\r\n");
        let twice = format!("GET {target} HTTP/1.1\r\nHost: {addr}\r\nHost: {addr}\r\n\r\n");
        vec![
            exchange(addr, wrong.as_bytes()),
            exchange(addr, localhost.as_bytes()),
            exchange(addr, missing.as_bytes()),
            exchange(addr, twice.as_bytes()),
            get(addr, &target),
        ]
    })
    .await;
    for response in &responses[..4] {
        assert_eq!(status_line(response), "HTTP/1.1 400 Bad Request");
    }
    assert_eq!(warnings, [Warning::WrongHost; 4]);
    assert_eq!(outcome, code("the-code"));
}

#[tokio::test(flavor = "current_thread")]
async fn garbage_and_early_hangups_do_not_end_the_wait() {
    let (outcome, responses, _) = listen(|addr| {
        // Connect and hang up without a request.
        drop(TcpStream::connect(addr).expect("connect"));
        // Send half a request, then close the sending side.
        let mut half = TcpStream::connect(addr).expect("connect");
        half.write_all(b"GET /oauth/callback").expect("send");
        half.shutdown(Shutdown::Write).expect("shutdown");
        let mut ignored = Vec::new();
        let _ = half.read_to_end(&mut ignored);
        vec![
            exchange(addr, b"\x16\x03\x01garbage\r\n\r\n"),
            exchange(addr, b"GET /oauth/callback HTTP/2\r\n\r\n"),
            get(addr, &good_target()),
        ]
    })
    .await;
    assert_eq!(status_line(&responses[0]), "HTTP/1.1 400 Bad Request");
    assert_eq!(status_line(&responses[1]), "HTTP/1.1 400 Bad Request");
    assert_eq!(outcome, code("the-code"));
}

#[tokio::test(flavor = "current_thread")]
async fn a_silent_client_holds_the_listener_for_at_most_the_deadline() {
    let started = std::time::Instant::now();
    let (outcome, _, _) = listen(|addr| {
        let _silent = TcpStream::connect(addr).expect("connect");
        // While the silent connection is open, a real callback arrives.
        vec![get(addr, &good_target())]
    })
    .await;
    assert_eq!(outcome, code("the-code"));
    assert!(
        started.elapsed() < CONNECTION_DEADLINE + Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn bind_uses_the_registered_address() {
    // Another process may hold the port; then binding fails rather than
    // falling back to another address.
    match CallbackListener::bind().await {
        Ok(listener) => assert_eq!(listener.local_addr(), CALLBACK_ADDR),
        Err(error) => assert_eq!(error.kind(), io::ErrorKind::AddrInUse),
    }
}
