//! `auth login` with OAuth (the picker, the link, the browser opener, the
//! callback listener and the paste prompt, the exchange, the checks and
//! storing the grant) and `auth logout` of an OAuth login (revoking it).
//!
//! Every test that lets `linear` bind 127.0.0.1:47653, or binds it itself,
//! holds `port_lock()` for its whole run.
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::Url;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::auth::login_viewer;
#[cfg(target_os = "linux")]
use crate::oauth::{decode, keyring_value};
use crate::oauth::{form, renews_to};
use crate::support::{Cli, MockLinear, Request, Run, Step, port_lock};

const CREDENTIALS: &str = "home/.config/linear/credentials.toml";
/// The authorization code the browser brings back in these tests.
const CODE: &str = "the-auth-code";
/// The client id the sandboxes set in `LINEAR_OAUTH_CLIENT_ID`.
const CLIENT_ID: &str = "test-client";
/// Printed after the link once the listener runs; waiting for it means the
/// whole link has been printed.
const LISTENING: &str = "come back here";
/// The paste prompt.
const PASTE_PROMPT: &str = "URL:";
/// Long after any test runs.
const FRESH: &str = "2099-01-01T00:00:00Z";

/// A sandbox pointed at `api`, whose loopback endpoint in the process
/// environment may receive OAuth tokens, with its own client id.
fn cli(api: &MockLinear) -> Cli {
    Cli::new()
        .endpoint(api)
        .env("LINEAR_OAUTH_CLIENT_ID", CLIENT_ID)
}

/// Answers the code exchange with tokens `access` and `<access>-refresh`,
/// and the viewer check with the `acme` workspace.
fn approves(api: &MockLinear, access: &str) {
    renews_to(api, access);
    api.on("GetViewerAccount", login_viewer());
}

/// Answers the next revocations with `statuses`, in order.
fn revokes(api: &MockLinear, statuses: &[u16]) {
    for status in statuses {
        api.on_http_with(
            "POST",
            "/oauth/revoke",
            *status,
            &[("Content-Type", "application/json")],
            b"{}",
        );
    }
}

fn requests_to(api: &MockLinear, path: &str) -> Vec<Request> {
    api.requests()
        .into_iter()
        .filter(|request| request.path == path)
        .collect()
}

/// The form fields of a request, decoded, in order.
fn fields(request: &Request) -> Vec<(String, String)> {
    Url::parse(&format!("http://form.invalid/?{}", form(request)))
        .expect("a form body")
        .query_pairs()
        .into_owned()
        .collect()
}

/// The authorize link in what the CLI printed.
fn link(text: &str) -> Url {
    let line = text
        .lines()
        .find(|line| line.starts_with("https://linear.app/oauth/authorize?"))
        .unwrap_or_else(|| panic!("no authorize link in:\n{text}"));
    Url::parse(line.trim()).expect("the link is a URL")
}

fn param(url: &Url, name: &str) -> String {
    url.query_pairs()
        .find(|(key, _)| key == name)
        .unwrap_or_else(|| panic!("{name} in {url}"))
        .1
        .into_owned()
}

/// The `state` of the link on a terminal screen, whose lines are joined.
fn screen_state(screen: &str) -> String {
    screen
        .split("state=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .unwrap_or_else(|| panic!("no state on the screen:\n{screen}"))
        .to_owned()
}

/// Plays the browser returning to the CLI: `GET /oauth/callback?<query>` on
/// 127.0.0.1:47653. Returns the HTTP status the listener answered.
fn redirect(query: &str) -> u16 {
    let mut stream = TcpStream::connect(("127.0.0.1", 47653)).expect("connect to the listener");
    write!(
        stream,
        "GET /oauth/callback?{query} HTTP/1.1\r\nHost: 127.0.0.1:47653\r\nConnection: close\r\n\r\n"
    )
    .expect("send the request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .expect("read the response");
    response
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or_else(|| panic!("an HTTP response: {response:?}"))
}

/// The redirect of an approved login with `state`.
fn approved(state: &str) -> String {
    format!("code={CODE}&state={state}")
}

/// Runs `args` and, once the link is shown, plays the browser: sends each
/// query `redirects` makes from the link and checks the status it gets.
/// Returns the run and the link.
fn run_redirecting(
    cli: &Cli,
    args: &[&str],
    redirects: impl FnOnce(&Url) -> Vec<(String, u16)> + Send,
) -> (Run, Url) {
    let shown = Mutex::new(None);
    let run = cli.run_with(args, |output| {
        let url = link(&output.wait_for_stderr(LISTENING));
        for (query, status) in redirects(&url) {
            assert_eq!(redirect(&query), status, "{query}");
        }
        *shown.lock().expect("link lock") = Some(url);
    });
    let url = shown
        .into_inner()
        .expect("link lock")
        .unwrap_or_else(|| panic!("no link was shown\n{run}"));
    (run, url)
}

/// [`run_redirecting`] with one approved redirect.
fn run_approved(cli: &Cli, args: &[&str]) -> (Run, Url) {
    run_redirecting(cli, args, |url| vec![(approved(&param(url, "state")), 200)])
}

/// Holds 127.0.0.1:47653 while alive, the way a running program would. Like
/// the CLI's own listener, it sets SO_REUSEADDR, so a connection the CLI
/// closed in an earlier test (TIME_WAIT) does not stop it from binding.
struct BusyPort {
    _listener: tokio::net::TcpListener,
    _runtime: tokio::runtime::Runtime,
}

impl BusyPort {
    fn take() -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
            .expect("runtime");
        let listener = {
            let _entered = runtime.enter();
            let socket = tokio::net::TcpSocket::new_v4().expect("socket");
            socket.set_reuseaddr(true).expect("SO_REUSEADDR");
            socket
                .bind("127.0.0.1:47653".parse().expect("address"))
                .expect("bind 127.0.0.1:47653");
            socket.listen(16).expect("listen")
        };
        Self {
            _listener: listener,
            _runtime: runtime,
        }
    }
}

/// `acme`'s OAuth grant as a plaintext table, with access token `access`.
fn grant_table(access: &str) -> String {
    format!(
        "[acme]\nclient_id = \"stored-client\"\nlogin_id = \"0123456789abcdef0123456789abcdef\"\naccess_token = \"{access}\"\n\
         refresh_token = \"{access}-refresh\"\nexpires_at = \"{FRESH}\"\n\
         scope = [\"read\", \"write\"]\n"
    )
}

/// A plaintext credentials file with `acme`'s OAuth login as the default.
fn oauth_only(access: &str) -> String {
    format!("default = \"acme\"\n\n{}", grant_table(access))
}

fn stored(cli: &Cli) -> toml::Table {
    cli.read(CREDENTIALS)
        .parse()
        .expect("credentials file is TOML")
}

/// The plaintext grant stored for `acme`.
fn stored_grant(cli: &Cli) -> toml::Table {
    match stored(cli).remove("acme") {
        Some(toml::Value::Table(grant)) => grant,
        other => panic!("expected acme's grant, got {other:?}"),
    }
}

#[test]
fn the_picker_logs_in_with_oauth_through_a_masked_paste() {
    let _port = port_lock();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    let cli = cli(&api);
    let steps: Vec<Step<'_>> = vec![
        // Down to the second choice.
        (
            "How do you want to log in?",
            Box::new(|_| "\x1b[B\r".to_owned()),
        ),
        (
            PASTE_PROMPT,
            Box::new(|screen| {
                format!(
                    "http://127.0.0.1:47653/oauth/callback?{}\r",
                    approved(&screen_state(screen))
                )
            }),
        ),
    ];
    let run = cli.run_tty_with(&["auth", "login", "--plaintext"], steps);
    run.success()
        .stdout_has("OAuth (log in with your browser)")
        .stdout_has("Open this link to log in:")
        .stdout_has("If your browser doesn't come back here on its own, paste the URL it lands on.")
        .stdout_has(
            "Logged in to workspace: Acme (acme)\n  User: Alice Example <alice@example.com>\n  \
             Authorized with OAuth\n  Set as default workspace\n",
        );
    // The paste is masked: neither the code nor the address shows.
    assert!(!run.stdout.contains(CODE), "{run}");
    assert!(!run.stdout.contains("lin_oauth_new"), "{run}");

    let screen = run.stdout.replace('\n', "");
    let state = screen_state(&screen);
    let exchange = &requests_to(&api, "/oauth/token")[..];
    let [exchange] = exchange else {
        panic!("one exchange, got {exchange:?}")
    };
    assert_eq!(exchange.header("authorization"), None);
    let fields = fields(exchange);
    let names: Vec<&str> = fields.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "grant_type",
            "code",
            "redirect_uri",
            "client_id",
            "code_verifier"
        ]
    );
    let value = |name: &str| {
        fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value.as_str())
            .expect("field")
    };
    assert_eq!(value("grant_type"), "authorization_code");
    assert_eq!(value("code"), CODE);
    assert_eq!(
        value("redirect_uri"),
        "http://127.0.0.1:47653/oauth/callback"
    );
    assert_eq!(value("client_id"), CLIENT_ID);
    // The verifier is the one whose challenge the link carried.
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(value("code_verifier").as_bytes()));
    assert!(
        screen.contains(&format!(
            "state={state}&code_challenge={challenge}&code_challenge_method=S256"
        )),
        "{run}"
    );
    assert_eq!(
        api.request("GetViewerAccount").header("authorization"),
        Some("Bearer lin_oauth_new")
    );

    let grant = stored_grant(&cli);
    assert_eq!(grant["client_id"].as_str(), Some(CLIENT_ID));
    // A new login gets a new random id.
    let login_id = grant["login_id"].as_str().expect("login id");
    assert!(
        login_id.len() == 32
            && login_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            && login_id != "0123456789abcdef0123456789abcdef",
        "{login_id}"
    );
    assert_eq!(grant["access_token"].as_str(), Some("lin_oauth_new"));
    assert_eq!(
        grant["refresh_token"].as_str(),
        Some("lin_oauth_new-refresh")
    );
    assert_eq!(grant["scope"], toml::Value::from(vec!["read", "write"]));
    assert_eq!(stored(&cli)["default"].as_str(), Some("acme"));
}

#[test]
fn no_browser_waits_for_the_listener_without_opening_one() {
    let _port = port_lock();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    let cli = cli(&api)
        .env("DISPLAY", ":0")
        .stub_bin("xdg-open", "exit 0")
        .stub_bin("open", "exit 0");
    let (run, _) = run_approved(
        &cli,
        &["auth", "login", "--oauth", "--no-browser", "--plaintext"],
    );
    run.success()
        .stdout_has("Logged in to workspace: Acme (acme)")
        .stdout_has("  Authorized with OAuth\n")
        .stderr_has("Waiting for your browser to come back here…\n");
    // Without a terminal there is nothing to paste into.
    assert!(!run.stderr.contains("paste"), "{run}");
    assert!(cli.calls("xdg-open").is_empty());
    assert!(cli.calls("open").is_empty());
    assert_eq!(
        stored_grant(&cli)["access_token"].as_str(),
        Some("lin_oauth_new")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_desktop_session_opens_the_link_in_the_browser() {
    let _port = port_lock();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    let cli = cli(&api)
        .env("DISPLAY", ":0")
        .stub_bin("xdg-open", "exit 0");
    let (run, url) = run_approved(&cli, &["auth", "login", "--oauth", "--plaintext"]);
    run.success();
    assert_eq!(cli.calls("xdg-open"), [vec![url.to_string()]]);
    let params: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let names: Vec<&str> = params.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "client_id",
            "redirect_uri",
            "response_type",
            "scope",
            "actor",
            "prompt",
            "state",
            "code_challenge",
            "code_challenge_method"
        ]
    );
    assert_eq!(param(&url, "client_id"), CLIENT_ID);
    assert_eq!(
        param(&url, "redirect_uri"),
        "http://127.0.0.1:47653/oauth/callback"
    );
    assert_eq!(param(&url, "response_type"), "code");
    assert_eq!(param(&url, "scope"), "read,write");
    assert_eq!(param(&url, "actor"), "user");
    assert_eq!(param(&url, "prompt"), "consent");
    assert_eq!(param(&url, "code_challenge_method"), "S256");
    assert_eq!(param(&url, "code_challenge").len(), 43);
    assert_eq!(param(&url, "state").len(), 43);
}

#[cfg(target_os = "linux")]
#[test]
fn a_failing_browser_opener_is_only_a_warning() {
    let _port = port_lock();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    let cli = cli(&api)
        .env("DISPLAY", ":0")
        .stub_bin("xdg-open", "exit 3");
    let (run, url) = run_approved(&cli, &["auth", "login", "--oauth", "--plaintext"]);
    run.success()
        .stderr_has("Warning: Could not open a browser; open the link above yourself.");
    // The warning does not repeat the link.
    assert_eq!(run.stderr.matches(url.as_str()).count(), 1, "{run}");
}

#[test]
fn an_ssh_session_never_opens_a_browser() {
    let _port = port_lock();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    let cli = cli(&api)
        .env("DISPLAY", ":0")
        .env("SSH_CONNECTION", "10.0.0.1 50000 10.0.0.2 22")
        .stub_bin("xdg-open", "exit 0")
        .stub_bin("open", "exit 0");
    let (run, _) = run_approved(&cli, &["auth", "login", "--oauth", "--plaintext"]);
    run.success();
    assert!(cli.calls("xdg-open").is_empty());
    assert!(cli.calls("open").is_empty());
}

#[test]
fn a_busy_port_without_a_terminal_fails_before_showing_a_link() {
    let _port = port_lock();
    let _busy = BusyPort::take();
    let api = MockLinear::start();
    for stdin in [None, Some(&b""[..])] {
        let mut cli = cli(&api);
        if let Some(bytes) = stdin {
            cli = cli.stdin(bytes);
        }
        let run = cli.run(&["auth", "login", "--oauth", "--plaintext"]);
        run.failure()
            .stderr_has("Port 47653 is in use and there is no terminal to paste into")
            .stderr_has("Free the port");
        assert!(!run.stderr.contains("oauth/authorize"), "{run}");
    }
    assert!(api.requests().is_empty());
}

#[test]
fn a_busy_port_on_a_terminal_still_takes_a_paste() {
    let _port = port_lock();
    let _busy = BusyPort::take();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    let cli = cli(&api);
    let steps: Vec<Step<'_>> = vec![(
        PASTE_PROMPT,
        Box::new(|screen| format!("{}\r", approved(&screen_state(screen)))),
    )];
    let run = cli.run_tty_with(&["auth", "login", "--oauth", "--plaintext"], steps);
    run.success()
        .stdout_has(
            "Warning: Port 47653 is in use, so your browser cannot return to this machine; \
             paste the URL instead.",
        )
        .stdout_has("After approving, paste the URL your browser lands on.")
        .stdout_has("Logged in to workspace: Acme (acme)");
    assert!(!run.stdout.contains(LISTENING), "{run}");
}

#[test]
fn no_input_on_a_terminal_has_no_paste_route() {
    let _port = port_lock();
    let api = MockLinear::start();
    {
        let _busy = BusyPort::take();
        let run = cli(&api).run_tty(
            &["--no-input", "auth", "login", "--oauth", "--plaintext"],
            &[],
        );
        assert_eq!(run.code, 1, "{run}");
        assert!(
            run.stdout
                .contains("Port 47653 is in use and there is no terminal to paste into"),
            "{run}"
        );
        assert!(!run.stdout.contains("oauth/authorize"), "{run}");
    }
    // With the port free, only the listener can finish the login.
    approves(&api, "lin_oauth_new");
    let cli = cli(&api);
    let steps: Vec<Step<'_>> = vec![(
        LISTENING,
        Box::new(|screen| {
            assert_eq!(redirect(&approved(&screen_state(screen))), 200);
            String::new()
        }),
    )];
    let run = cli.run_tty_with(
        &["--no-input", "auth", "login", "--oauth", "--plaintext"],
        steps,
    );
    run.success()
        .stdout_has("Logged in to workspace: Acme (acme)");
    assert!(!run.stdout.contains(PASTE_PROMPT), "{run}");
}

#[test]
fn a_callback_with_the_wrong_state_is_refused_and_the_wait_goes_on() {
    let _port = port_lock();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    let cli = cli(&api);
    let (run, _) = run_redirecting(&cli, &["auth", "login", "--oauth", "--plaintext"], |url| {
        vec![
            (approved("not-the-state"), 400),
            (approved(&param(url, "state")), 200),
        ]
    });
    run.success()
        .stderr_has("Warning: Ignored a request to the login callback: its state does not match")
        .stdout_has("Logged in to workspace: Acme (acme)");
    assert_eq!(requests_to(&api, "/oauth/token").len(), 1);
}

#[test]
fn a_denial_in_the_browser_is_an_authentication_failure() {
    let _port = port_lock();
    let api = MockLinear::start();
    let cli = cli(&api);
    let (run, _) = run_redirecting(&cli, &["auth", "login", "--oauth", "--plaintext"], |url| {
        vec![(
            format!("error=access_denied&state={}", param(url, "state")),
            200,
        )]
    });
    run.auth_failure()
        .stderr_has("Authorization was denied in the browser")
        .stderr_has("admin approval");
    assert!(api.requests().is_empty());
    assert!(!cli.path(CREDENTIALS).exists());
}

#[test]
fn an_oauth_login_through_another_app_revokes_the_one_it_replaces() {
    let _port = port_lock();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    revokes(&api, &[200, 200]);
    // The stored grant was issued to `stored-client`; this login uses
    // CLIENT_ID.
    let cli = cli(&api).credentials(&oauth_only("lin_oauth_old"));
    // --no-browser: on macOS the sandbox's failing opener would warn.
    let (run, _) = run_approved(
        &cli,
        &["auth", "login", "--oauth", "--no-browser", "--plaintext"],
    );
    run.success()
        .stdout_has("Updated credentials for workspace: Acme (acme)");
    assert!(!run.stderr.contains("Warning"), "{run}");
    let revoked: Vec<String> = requests_to(&api, "/oauth/revoke")
        .iter()
        .map(form)
        .collect();
    assert_eq!(
        revoked,
        [
            "token=lin_oauth_old&token_type_hint=access_token",
            "token=lin_oauth_old-refresh&token_type_hint=refresh_token"
        ]
    );
    assert_eq!(
        stored_grant(&cli)["access_token"].as_str(),
        Some("lin_oauth_new")
    );
}

#[test]
fn a_project_config_workspace_does_not_restrict_the_login() {
    let _port = port_lock();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    let cli = cli(&api)
        .credentials("default = \"beta\"\nbeta = \"key-beta\"\n")
        .file("cwd/.linear.toml", "workspace = \"beta\"\n");
    let (run, _) = run_approved(&cli, &["auth", "login", "--oauth", "--plaintext"]);
    run.success()
        .stdout_has("Logged in to workspace: Acme (acme)");
    assert!(requests_to(&api, "/oauth/revoke").is_empty());
    assert_eq!(
        stored_grant(&cli)["access_token"].as_str(),
        Some("lin_oauth_new")
    );
}

#[test]
fn approving_another_workspace_than_the_one_named_revokes_the_login() {
    let _port = port_lock();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    revokes(&api, &[200, 200]);
    let cli = cli(&api);
    let (run, _) = run_approved(
        &cli,
        &[
            "--workspace",
            "other",
            "auth",
            "login",
            "--oauth",
            "--plaintext",
        ],
    );
    run.auth_failure()
        .stderr_has("You authorized acme, not other")
        .stderr_has("pick other on Linear's consent screen");
    let revoked: Vec<String> = requests_to(&api, "/oauth/revoke")
        .iter()
        .map(form)
        .collect();
    assert_eq!(
        revoked,
        [
            "token=lin_oauth_new&token_type_hint=access_token",
            "token=lin_oauth_new-refresh&token_type_hint=refresh_token"
        ]
    );
    assert!(!cli.path(CREDENTIALS).exists());
    assert!(!run.stderr.contains("lin_oauth_new"), "{run}");
}

#[test]
fn a_refused_code_is_an_authentication_failure_and_stores_nothing() {
    let _port = port_lock();
    let api = MockLinear::start();
    api.on_http_with(
        "POST",
        "/oauth/token",
        400,
        &[("Content-Type", "application/json")],
        json!({ "error": "invalid_grant", "error_description": "secret detail" })
            .to_string()
            .as_bytes(),
    );
    let cli = cli(&api);
    let (run, _) = run_approved(&cli, &["auth", "login", "--oauth", "--plaintext"]);
    run.auth_failure()
        .stderr_has("Linear refused the authorization code");
    assert!(!run.stderr.contains("secret detail"), "{run}");
    assert!(!cli.path(CREDENTIALS).exists());
}

#[test]
fn a_plaintext_credentials_file_needs_plaintext_before_any_link() {
    let _port = port_lock();
    let cli = Cli::new().credentials("default = \"beta\"\nbeta = \"key-beta\"\n");
    let run = cli.run(&["auth", "login", "--oauth"]);
    run.usage_error()
        .stderr_has("Your credentials file stores logins as plaintext")
        .stderr_has("linear auth migrate");
    assert!(!run.stderr.contains("oauth/authorize"), "{run}");
}

#[cfg(target_os = "linux")]
#[test]
fn plaintext_never_copies_another_oauth_login_out_of_the_keyring() {
    let _port = port_lock();
    let keyring = "default = \"acme\"\nworkspaces = [\"acme\", \"beta\"]\noauth = [\"beta\"]\n";
    let cli = secret_tool(Cli::new().credentials(keyring), "");
    let run = cli.run(&["auth", "login", "--oauth", "--plaintext"]);
    run.usage_error()
        .stderr_has("Would write the OAuth login for \"beta\" to a plaintext file");
    assert!(!run.stderr.contains("oauth/authorize"), "{run}");
    assert_eq!(cli.read(CREDENTIALS), keyring);
    assert!(stores_and_clears(&cli).is_empty());
}

#[test]
fn oauth_conflicts_with_a_key() {
    let _port = port_lock();
    Cli::new()
        .run(&["auth", "login", "--oauth", "--key", "lin_x"])
        .usage_error()
        .stderr_has("cannot be used with");
    // --no-browser is for OAuth only.
    Cli::new()
        .run(&["auth", "login", "--no-browser", "--key", "lin_x"])
        .usage_error()
        .stderr_has("cannot be used with");
    Cli::new()
        .stdin(b"lin_piped_key\n")
        .run(&["auth", "login", "--no-browser", "--plaintext"])
        .usage_error()
        .stderr_has("required arguments were not provided")
        .stderr_has("--oauth");
    let run =
        Cli::new()
            .stdin(b"lin_piped_key\n")
            .run(&["auth", "login", "--oauth", "--plaintext"]);
    run.usage_error()
        .stderr_has("--oauth cannot be used with a key on stdin");
    assert!(!run.stderr.contains("oauth/authorize"), "{run}");
}

#[test]
fn a_key_piped_after_the_link_is_shown_still_conflicts_with_oauth() {
    let _port = port_lock();
    let api = MockLinear::start();
    // Longer than the wait before the link: a password manager unlocking.
    let run = cli(&api)
        .stdin_after(Duration::from_secs(1), b"lin_piped_key\n")
        .run(&["auth", "login", "--oauth", "--plaintext"]);
    run.usage_error()
        .stderr_has("oauth/authorize")
        .stderr_has("--oauth cannot be used with a key on stdin");
    assert!(api.requests().is_empty());
}

#[test]
fn an_idle_stdin_pipe_does_not_stop_the_login() {
    let _port = port_lock();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    // Open and empty while the browser returns, then only whitespace.
    let cli = cli(&api).stdin_after(Duration::from_secs(2), b"\n");
    let (run, _) = run_approved(&cli, &["auth", "login", "--oauth", "--plaintext"]);
    run.success();
    assert_eq!(
        stored_grant(&cli)["access_token"].as_str(),
        Some("lin_oauth_new")
    );
}

#[test]
fn a_dotenv_client_id_is_ignored_with_a_warning() {
    let _port = port_lock();
    let run = Cli::new()
        .env_remove("LINEAR_IGNORE_ENV_FILE")
        .file("cwd/.env", "LINEAR_OAUTH_CLIENT_ID=from-dotenv\n")
        .credentials("default = \"beta\"\nbeta = \"key-beta\"\n")
        .run(&["auth", "login", "--oauth"]);
    run.usage_error()
        .stderr_has("Warning: LINEAR_OAUTH_CLIENT_ID in ")
        .stderr_has(".env is ignored. Set it in your environment instead; a repository cannot choose the OAuth app.");
}

/// A fake `secret-tool`: the API key slot of a workspace holds
/// `key-<workspace>`, every OAuth slot holds `oauth_value` (none when
/// empty), a store saves its stdin beside the stub, and a clear succeeds.
#[cfg(target_os = "linux")]
fn secret_tool(cli: Cli, oauth_value: &str) -> Cli {
    cli.stub_bin(
        "secret-tool",
        &format!(
            "[ \"$#\" -eq 0 ] && exit 2\n\
             case \"$1 $3\" in\n\
             'lookup linear-cli') printf 'key-%s' \"$5\"; exit 0;;\n\
             'lookup linear-cli-oauth') [ -n '{oauth_value}' ] || exit 1; printf '%s' '{oauth_value}'; exit 0;;\n\
             'store '*) cat > \"$0.stdin\"; exit 0;;\n\
             'clear '*) exit 0;;\n\
             esac\n\
             exit 1"
        ),
    )
}

/// The `store` and `clear` calls to the fake `secret-tool`, as
/// `[action, service, account]`.
#[cfg(target_os = "linux")]
fn stores_and_clears(cli: &Cli) -> Vec<[String; 3]> {
    cli.calls("secret-tool")
        .into_iter()
        .filter_map(|call| match call.first().map(String::as_str) {
            Some("store") => Some([call[0].clone(), call[4].clone(), call[6].clone()]),
            Some("clear") => Some([call[0].clone(), call[2].clone(), call[4].clone()]),
            _ => None,
        })
        .collect()
}

#[cfg(target_os = "linux")]
#[test]
fn an_oauth_login_replaces_an_api_key_in_the_keyring() {
    let _port = port_lock();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    let cli = secret_tool(
        cli(&api).credentials("default = \"acme\"\nworkspaces = [\"acme\"]\n"),
        "",
    );
    let (run, _) = run_approved(&cli, &["auth", "login", "--oauth"]);
    run.success()
        .stdout_has("Updated credentials for workspace: Acme (acme)")
        .stdout_has("  Authorized with OAuth\n");
    assert_eq!(
        cli.read(CREDENTIALS),
        "default = \"acme\"\nworkspaces = [\"acme\"]\noauth = [\"acme\"]\n"
    );
    assert_eq!(
        stores_and_clears(&cli),
        triples(&[
            ["store", "linear-cli-oauth", "acme"],
            ["clear", "linear-cli", "acme"],
        ])
    );
    let saved = decode(&cli.read("bin/secret-tool.stdin"));
    assert_eq!(saved["access_token"], "lin_oauth_new");
    assert_eq!(saved["client_id"], CLIENT_ID);
}

#[cfg(target_os = "linux")]
#[test]
fn an_api_key_login_revokes_the_oauth_login_it_replaces() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    revokes(&api, &[200, 200]);
    let cli = secret_tool(
        cli(&api).credentials("default = \"acme\"\nworkspaces = [\"acme\"]\noauth = [\"acme\"]\n"),
        &keyring_value("lin_oauth_old", FRESH),
    );
    let run = cli.run(&["auth", "login", "--key", "lin_new"]);
    run.success()
        .stdout_has("Updated credentials for workspace: Acme (acme)");
    assert!(!run.stderr.contains("Warning"), "{run}");
    assert_eq!(
        cli.read(CREDENTIALS),
        "default = \"acme\"\nworkspaces = [\"acme\"]\n"
    );
    assert_eq!(
        stores_and_clears(&cli),
        triples(&[
            ["store", "linear-cli", "acme"],
            ["clear", "linear-cli-oauth", "acme"],
        ])
    );
    let revoked: Vec<String> = requests_to(&api, "/oauth/revoke")
        .iter()
        .map(form)
        .collect();
    assert_eq!(
        revoked,
        [
            "token=lin_oauth_old&token_type_hint=access_token",
            "token=lin_oauth_old-refresh&token_type_hint=refresh_token"
        ]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn an_api_key_login_warns_when_it_cannot_read_the_oauth_login_it_replaces() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    let cli = secret_tool(
        cli(&api).credentials("default = \"acme\"\nworkspaces = [\"acme\"]\noauth = [\"acme\"]\n"),
        "",
    );
    cli.run(&["auth", "login", "--key", "lin_new"])
        .success()
        .stdout_has("Updated credentials for workspace: Acme (acme)")
        .stderr_has(
            "Warning: Could not read the previous OAuth login for workspace \"acme\" to revoke \
             it; it stays authorized at Linear until you revoke it at \
             https://linear.app/settings/account/security.",
        );
    assert_eq!(
        cli.read(CREDENTIALS),
        "default = \"acme\"\nworkspaces = [\"acme\"]\n"
    );
    assert!(requests_to(&api, "/oauth/revoke").is_empty());
}

/// Owned copies of `[action, service, account]` triples, for comparing
/// with [`stores_and_clears`].
#[cfg(target_os = "linux")]
fn triples(calls: &[[&str; 3]]) -> Vec<[String; 3]> {
    calls.iter().map(|call| call.map(str::to_owned)).collect()
}

#[test]
fn an_api_key_login_that_cannot_revoke_the_old_oauth_login_warns() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    revokes(&api, &[500, 500]);
    let cli = cli(&api).credentials(&oauth_only("lin_oauth_old"));
    let run = cli.run(&["auth", "login", "--key", "key-acme"]);
    run.success().stderr_has(
        "Warning: Could not revoke the previous OAuth login for workspace \"acme\" at Linear",
    );
    assert_eq!(
        cli.read(CREDENTIALS),
        "default = \"acme\"\nacme = \"key-acme\"\n"
    );
}

#[test]
fn an_api_key_login_warns_when_the_old_access_token_may_still_work() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    revokes(&api, &[500, 200]);
    let cli = cli(&api).credentials(&oauth_only("lin_oauth_old"));
    cli.run(&["auth", "login", "--key", "key-acme"])
        .success()
        .stderr_has(
            "Warning: Linear did not confirm revoking the current access token; it may keep \
             working until 2099-01-01 00:00 UTC.",
        );
    assert_eq!(
        cli.read(CREDENTIALS),
        "default = \"acme\"\nacme = \"key-acme\"\n"
    );
}

#[test]
fn logout_revokes_the_oauth_login_and_forgets_it() {
    let api = MockLinear::start();
    revokes(&api, &[200, 200]);
    let cli = cli(&api).credentials(&oauth_only("lin_oauth_a"));
    let run = cli.run(&["auth", "logout", "acme", "--yes"]);
    run.success().stdout_has(
        "✓ Removed credentials for workspace acme\n  Revoked the OAuth login at Linear\n",
    );
    assert!(!run.stderr.contains("Warning"), "{run}");
    let revoked: Vec<String> = requests_to(&api, "/oauth/revoke")
        .iter()
        .map(form)
        .collect();
    assert_eq!(
        revoked,
        [
            "token=lin_oauth_a&token_type_hint=access_token",
            "token=lin_oauth_a-refresh&token_type_hint=refresh_token"
        ]
    );
    assert_eq!(cli.read(CREDENTIALS), "");
}

#[test]
fn logout_warns_when_only_the_refresh_token_was_revoked() {
    let api = MockLinear::start();
    revokes(&api, &[500, 200]);
    let cli = cli(&api).credentials(&oauth_only("lin_oauth_a"));
    let run = cli.run(&["auth", "logout", "acme", "--yes"]);
    run.success()
        .stdout_has(
            "✓ Removed credentials for workspace acme\n  The OAuth login can no longer be renewed\n",
        )
        .stderr_has("it may keep working until 2099-01-01 00:00 UTC.");
    // The result does not claim a revocation Linear did not confirm.
    assert!(!run.stdout.contains("Revoked"), "{run}");
    assert_eq!(cli.read(CREDENTIALS), "");
}

#[test]
fn logout_keeps_an_oauth_login_linear_may_not_have_revoked() {
    let api = MockLinear::start();
    revokes(&api, &[500, 503]);
    let credentials = oauth_only("lin_oauth_a");
    let cli = cli(&api).credentials(&credentials);
    let run = cli.run(&["auth", "logout", "acme", "--yes"]);
    run.unavailable()
        .stderr_has("Could not revoke the OAuth login for workspace \"acme\" at Linear")
        .stderr_has("pass --local-only to forget it here")
        .stderr_has("https://linear.app/settings/account/security");
    assert!(!run.stderr.contains("lin_oauth_a"), "{run}");
    assert_eq!(cli.read(CREDENTIALS), credentials);
}

#[test]
fn logout_keeps_an_oauth_login_linear_refused_to_revoke() {
    // A 400 says Linear could not revoke the token, not that it no longer
    // works.
    let api = MockLinear::start();
    revokes(&api, &[400, 400]);
    let credentials = oauth_only("lin_oauth_a");
    let cli = cli(&api).credentials(&credentials);
    cli.run(&["auth", "logout", "acme", "--yes"])
        .unavailable()
        .stderr_has("Could not revoke the OAuth login for workspace \"acme\" at Linear");
    assert_eq!(cli.read(CREDENTIALS), credentials);
}

#[test]
fn logout_forgets_an_oauth_login_linear_already_revoked() {
    // A 401 to revoking the access token does not prove it stopped
    // working: until it expires, the logout warns that it may.
    for statuses in [[401, 401], [401, 200]] {
        let api = MockLinear::start();
        revokes(&api, &statuses);
        let cli = cli(&api).credentials(&oauth_only("lin_oauth_a"));
        let run = cli.run(&["auth", "logout", "acme", "--yes"]);
        run.success()
            .stdout_has("  The OAuth login can no longer be renewed\n")
            .stderr_has("it may keep working until 2099-01-01 00:00 UTC.");
        assert!(!run.stdout.contains("Revoked"), "{run}");
        assert_eq!(cli.read(CREDENTIALS), "");
    }

    // An expired access token cannot.
    let api = MockLinear::start();
    revokes(&api, &[401, 401]);
    let expired = oauth_only("lin_oauth_a").replace(FRESH, "2020-01-01T00:00:00Z");
    let cli = cli(&api).credentials(&expired);
    let run = cli.run(&["auth", "logout", "acme", "--yes"]);
    run.success()
        .stdout_has("  Revoked the OAuth login at Linear\n");
    assert!(!run.stderr.contains("Warning"), "{run}");
    assert_eq!(cli.read(CREDENTIALS), "");
}

#[test]
fn logout_local_only_forgets_without_revoking() {
    let api = MockLinear::start();
    let cli = cli(&api).credentials(&oauth_only("lin_oauth_a"));
    let run = cli.run(&["auth", "logout", "acme", "--local-only", "--yes"]);
    run.success()
        .stdout_has("✓ Removed credentials for workspace acme\n")
        .stderr_has(
            "Warning: acme stays authorized at Linear until you revoke it at \
             https://linear.app/settings/account/security.",
        );
    assert!(!run.stdout.contains("Revoked"), "{run}");
    assert!(api.requests().is_empty());
    assert_eq!(cli.read(CREDENTIALS), "");
    // An API key's logout is always local; the flag changes nothing.
    let cli = Cli::new().credentials("default = \"beta\"\nbeta = \"key-beta\"\n");
    let run = cli.run(&["auth", "logout", "beta", "--local-only", "--yes"]);
    run.success();
    assert_eq!(run.stderr, "");
    assert_eq!(cli.read(CREDENTIALS), "");
}

#[test]
fn logout_never_forgets_an_oauth_login_that_replaced_the_key_it_asked_about() {
    let api = MockLinear::start();
    let cli = cli(&api).credentials("default = \"acme\"\nacme = \"key-acme\"\n");
    let replaced = oauth_only("lin_oauth_a");
    let run = cli.run_tty_with(
        &["auth", "logout", "acme"],
        vec![(
            "Remove credentials for workspace \"acme\"? (y/N)",
            Box::new(|_| {
                std::fs::write(cli.path(CREDENTIALS), &replaced).expect("replace the login");
                "y\r".to_owned()
            }),
        )],
    );
    run.failure()
        .stdout_has("Credentials changed while this command ran");
    assert_eq!(cli.read(CREDENTIALS), replaced);
    assert!(api.requests().is_empty());
}

#[test]
fn logout_refuses_an_endpoint_that_may_not_receive_the_login() {
    let credentials = oauth_only("lin_oauth_a");
    let cli = Cli::new()
        .env("LINEAR_GRAPHQL_ENDPOINT", "https://example.invalid/graphql")
        .credentials(&credentials);
    cli.run(&["auth", "logout", "acme", "--yes"])
        .usage_error()
        .stderr_has("OAuth logins are not sent to https://example.invalid");
    assert_eq!(cli.read(CREDENTIALS), credentials);
}

/// A workspace named like a key of the plaintext layout cannot be stored
/// in it: refused before consent, not after the login is made.
#[test]
fn a_plaintext_login_to_a_reserved_workspace_name_is_refused_before_consent() {
    for name in ["default", "workspaces"] {
        let api = MockLinear::start();
        let cli = cli(&api);
        let run = cli.run(&[
            "--workspace",
            name,
            "auth",
            "login",
            "--oauth",
            "--plaintext",
            "--no-browser",
        ]);
        run.usage_error()
            .stderr_has(&format!(
                "A workspace named \"{name}\" cannot be stored in a plaintext credentials file"
            ))
            .stderr_has("Log in without --plaintext to store it in the system keyring.");
        assert!(!run.stderr.contains("oauth/authorize"), "{run}");
        assert!(!run.stdout.contains("oauth/authorize"), "{run}");
        assert!(api.requests().is_empty());
    }
}

/// The login it replaced is revoked even when reporting the new one fails
/// (here, its stdout is closed and a warning flushes it): the new login is
/// installed by then, and nothing else references the old grant.
#[cfg(target_os = "linux")]
#[test]
fn a_replaced_oauth_login_is_revoked_even_when_the_report_cannot_be_written() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    revokes(&api, &[200, 200]);
    let oauth_value = keyring_value("lin_oauth_old", FRESH);
    // Deleting the OAuth slot fails, which is reported as a warning.
    let cli = cli(&api)
        .credentials("default = \"acme\"\nworkspaces = [\"acme\"]\noauth = [\"acme\"]\n")
        .stub_bin(
            "secret-tool",
            &format!(
                "case \"$1 $3\" in\n\
                 'lookup linear-cli-oauth') printf '%s' '{oauth_value}'; exit 0;;\n\
                 'store '*) cat > /dev/null; exit 0;;\n\
                 'clear '*) echo 'the collection is locked' >&2; exit 1;;\n\
                 esac\n\
                 exit 1"
            ),
        )
        .stdout_closed();
    let run = cli.run(&["auth", "login", "--key", "lin_new"]);
    assert_eq!(
        cli.read(CREDENTIALS),
        "default = \"acme\"\nworkspaces = [\"acme\"]\n",
        "{run}"
    );
    let revoked: Vec<String> = requests_to(&api, "/oauth/revoke")
        .iter()
        .map(form)
        .collect();
    assert_eq!(
        revoked,
        [
            "token=lin_oauth_old&token_type_hint=access_token",
            "token=lin_oauth_old-refresh&token_type_hint=refresh_token"
        ],
        "{run}"
    );
}

/// Converting the keyring's logins to plaintext would write one named like
/// a key of the plaintext layout: refused before consent.
#[test]
fn a_plaintext_login_that_would_convert_a_reserved_workspace_name_is_refused_before_consent() {
    let api = MockLinear::start();
    let file = "default = \"acme\"\nworkspaces = [\"acme\", \"default\"]\n";
    let cli = cli(&api).credentials(file);
    let run = cli.run(&["auth", "login", "--oauth", "--plaintext", "--no-browser"]);
    run.usage_error()
        .stderr_has(
            "Your logins include a workspace named \"default\", which cannot be stored in a \
             plaintext credentials file",
        )
        .stderr_has("Log in without --plaintext, or log out of \"default\" first.");
    assert!(!run.stderr.contains("oauth/authorize"), "{run}");
    assert!(!run.stdout.contains("oauth/authorize"), "{run}");
    assert!(api.requests().is_empty());
    assert_eq!(cli.read(CREDENTIALS), file);
}

/// An OAuth login whose keyring entry is gone cannot be revoked, so the
/// hint names the logout that works without it, and where to revoke it.
#[cfg(target_os = "linux")]
#[test]
fn an_unreadable_oauth_login_points_to_a_local_only_logout_that_works() {
    let api = MockLinear::start();
    let manifest = "default = \"acme\"\nworkspaces = [\"acme\"]\noauth = [\"acme\"]\n";
    let cli = secret_tool(cli(&api).credentials(manifest), "");
    cli.run(&["auth", "whoami"])
        .auth_failure()
        .stderr_has("No usable login for workspace \"acme\"")
        .stderr_has(
            "Run `linear auth login` to log in to it again, or `linear auth logout acme \
             --local-only` to forget it; then revoke the old login at \
             https://linear.app/settings/account/security.",
        );
    // Without --local-only, logout cannot revoke it.
    cli.run(&["auth", "logout", "acme", "--yes"])
        .auth_failure()
        .stderr_has("Pass --local-only to forget it here");
    assert_eq!(cli.read(CREDENTIALS), manifest);
    cli.run(&["auth", "logout", "acme", "--local-only", "--yes"])
        .success()
        .stdout_has("✓ Removed credentials for workspace acme\n");
    assert_eq!(cli.read(CREDENTIALS), "workspaces = []\n");
    assert!(api.requests().is_empty());
}

/// An API key's entry keeps the plain logout hint: forgetting it needs
/// nothing from the keyring.
#[cfg(target_os = "linux")]
#[test]
fn an_unreadable_api_key_keeps_the_plain_logout_hint() {
    let api = MockLinear::start();
    let cli = cli(&api)
        .credentials("default = \"acme\"\nworkspaces = [\"acme\"]\n")
        .stub_bin("secret-tool", "[ \"$#\" -eq 0 ] && exit 2\nexit 1");
    cli.run(&["auth", "whoami"]).auth_failure().stderr_has(
        "Run `linear auth login` to log in to it again, or `linear auth logout acme` to forget it.",
    );
}

/// A failed write over the slot the file already references may have
/// stored the new login anyway: it is not revoked, but the error says that
/// Linear authorized it and where to revoke it.
#[cfg(target_os = "linux")]
#[test]
fn a_login_that_may_be_stored_is_kept_and_the_error_says_where_to_revoke_it() {
    let _port = port_lock();
    let api = MockLinear::start();
    approves(&api, "lin_oauth_new");
    let manifest = "default = \"acme\"\nworkspaces = [\"acme\"]\noauth = [\"acme\"]\n";
    let oauth_value = keyring_value("lin_oauth_old", FRESH);
    let cli = cli(&api).credentials(manifest).stub_bin(
        "secret-tool",
        &format!(
            "[ \"$#\" -eq 0 ] && exit 2\n\
             case \"$1 $3\" in\n\
             'lookup linear-cli-oauth') printf '%s' '{oauth_value}'; exit 0;;\n\
             'store '*) cat > /dev/null; echo 'the collection is locked' >&2; exit 1;;\n\
             esac\n\
             exit 1"
        ),
    );
    let (run, _) = run_approved(&cli, &["auth", "login", "--oauth"]);
    run.failure().stderr_has("Failed to store").stderr_has(
        "Linear has authorized the new login, which may or may not be stored: run `linear \
             auth list` to check, and if it is not there, revoke it at \
             https://linear.app/settings/account/security.",
    );
    assert!(requests_to(&api, "/oauth/revoke").is_empty(), "{run}");
    assert_eq!(cli.read(CREDENTIALS), manifest);
}

/// With no keyring to ask (no `secret-tool` here), neither logout can work:
/// the hints say to restore access, and where to end the login at Linear
/// meanwhile, not to try `--local-only`.
#[cfg(target_os = "linux")]
#[test]
fn an_oauth_login_behind_an_unavailable_keyring_points_to_restoring_it() {
    let api = MockLinear::start();
    let manifest = "default = \"acme\"\nworkspaces = [\"acme\"]\noauth = [\"acme\"]\n";
    let cli = cli(&api).credentials(manifest);
    let restore = "Restore access to the system keyring";
    let revoke = "revoke it at https://linear.app/settings/account/security.";
    let run = cli.run(&["auth", "whoami"]);
    run.auth_failure()
        .stderr_has("No usable login for workspace \"acme\"")
        .stderr_has(restore)
        .stderr_has(revoke);
    assert!(!run.stderr.contains("--local-only"), "{run}");
    let run = cli.run(&["auth", "logout", "acme", "--yes"]);
    run.auth_failure()
        .stderr_has("the system keyring could not be read")
        .stderr_has(restore)
        .stderr_has(revoke);
    assert!(!run.stderr.contains("--local-only"), "{run}");
    assert_eq!(cli.read(CREDENTIALS), manifest);
    assert!(api.requests().is_empty());
}

/// Converting a keyring file to plaintext copies the other workspaces' keys
/// to disk: that notice goes to stderr, and stdout keeps only the result.
#[cfg(target_os = "linux")]
#[test]
fn the_plaintext_conversion_notice_goes_to_stderr() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", login_viewer());
    let cli = secret_tool(
        cli(&api).credentials("default = \"acme\"\nworkspaces = [\"acme\", \"beta\"]\n"),
        "",
    );
    let run = cli.run(&["auth", "login", "--key", "lin_new", "--plaintext"]);
    let notice = "Note: Every workspace's key is now stored as plaintext in the credentials file.";
    run.success()
        .stdout_has("Updated credentials for workspace: Acme (acme)")
        .stderr_has(notice);
    assert!(!run.stdout.contains("plaintext"), "{run}");
    assert_eq!(
        cli.read(CREDENTIALS),
        "default = \"acme\"\nacme = \"lin_new\"\nbeta = \"key-beta\"\n"
    );
}
