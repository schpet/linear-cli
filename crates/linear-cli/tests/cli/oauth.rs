//! Commands authenticating with a stored OAuth login: the Bearer header,
//! renewing an expiring grant (once, across processes), what Linear's
//! refusals do, which endpoints may receive a token, and the read-side
//! `auth` commands.
#[cfg(target_os = "linux")]
use base64::Engine;
#[cfg(target_os = "linux")]
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};

use crate::harness::viewer;
use crate::issue_comment::file_upload;
use crate::support::{Cli, MockLinear, Request};

const CREDENTIALS: &str = "home/.config/linear/credentials.toml";
/// Long after any test runs.
pub const FRESH: &str = "2099-01-01T00:00:00Z";
/// Long before any test runs.
pub const EXPIRED: &str = "2020-01-01T00:00:00Z";

/// `acme`'s OAuth login as a plaintext table, issued to `stored-client`,
/// with access token `access` (refresh token `<access>-refresh`).
fn grant_table(access: &str, expires_at: &str) -> String {
    format!(
        "[acme]\nclient_id = \"stored-client\"\nlogin_id = \"0123456789abcdef0123456789abcdef\"\naccess_token = \"{access}\"\n\
         refresh_token = \"{access}-refresh\"\nexpires_at = \"{expires_at}\"\n\
         scope = [\"read\", \"write\"]\n"
    )
}

/// A plaintext credentials file with `acme`'s OAuth login as the default.
pub fn oauth_only(access: &str, expires_at: &str) -> String {
    format!("default = \"acme\"\n\n{}", grant_table(access, expires_at))
}

/// `beta`'s API key as the default, and `acme`'s OAuth login.
fn mixed(access: &str, expires_at: &str) -> String {
    format!(
        "default = \"beta\"\nbeta = \"key-beta\"\n\n{}",
        grant_table(access, expires_at)
    )
}

/// A sandbox pointed at `api` (a loopback endpoint in the process
/// environment, which may receive OAuth tokens) with `credentials`. A
/// different `LINEAR_OAUTH_CLIENT_ID` shows that a renewal uses the stored
/// client id.
fn cli(api: &MockLinear, credentials: &str) -> Cli {
    Cli::new()
        .endpoint(api)
        .env("LINEAR_OAUTH_CLIENT_ID", "env-client")
        .credentials(credentials)
}

pub fn token_body(access: &str) -> Value {
    json!({
        "access_token": access,
        "refresh_token": format!("{access}-refresh"),
        "token_type": "Bearer",
        "expires_in": 86399,
        "scope": "read write",
    })
}

/// Answers the next refresh with tokens `access` and `<access>-refresh`.
pub fn renews_to(api: &MockLinear, access: &str) {
    api.on_http_with(
        "POST",
        "/oauth/token",
        200,
        &[("Content-Type", "application/json")],
        token_body(access).to_string().as_bytes(),
    );
}

fn token_requests(api: &MockLinear) -> Vec<Request> {
    api.requests()
        .into_iter()
        .filter(|request| request.path == "/oauth/token")
        .collect()
}

pub fn form(request: &Request) -> String {
    String::from_utf8(request.body.clone()).expect("a form")
}

/// `acme`'s stored grant, as the plaintext file holds it now.
fn stored(cli: &Cli) -> toml::Table {
    let mut file: toml::Table = cli.read(CREDENTIALS).parse().expect("TOML");
    match file.remove("acme") {
        Some(toml::Value::Table(grant)) => grant,
        other => panic!("expected acme's grant, got {other:?}"),
    }
}

fn stored_text(grant: &toml::Table, field: &str) -> String {
    grant
        .get(field)
        .and_then(toml::Value::as_str)
        .unwrap_or_else(|| panic!("{field} in {grant:?}"))
        .to_owned()
}

fn authorization(request: &Request) -> Option<&str> {
    request.header("authorization")
}

#[test]
fn a_fresh_login_sends_its_access_token_as_bearer_without_renewing() {
    let api = MockLinear::start();
    api.on("AuthStatus", viewer());
    let cli = cli(&api, &oauth_only("lin_oauth_fresh", FRESH));
    cli.run(&["auth", "whoami"])
        .success()
        .stdout_has("Acme")
        .stdout_has("Auth: OAuth\n");
    assert_eq!(
        authorization(&api.request("AuthStatus")),
        Some("Bearer lin_oauth_fresh")
    );
    assert!(token_requests(&api).is_empty());
    assert_eq!(cli.read(CREDENTIALS), oauth_only("lin_oauth_fresh", FRESH));
}

#[test]
fn whoami_names_an_api_key_login() {
    let api = MockLinear::start();
    api.on("AuthStatus", viewer());
    Cli::for_api(&api)
        .run(&["auth", "whoami"])
        .success()
        .stdout_has("Auth: API key\n");
}

#[test]
fn an_expired_login_is_renewed_once_and_saved_before_the_request() {
    let api = MockLinear::start();
    renews_to(&api, "lin_oauth_new");
    api.on("AuthStatus", viewer());
    let cli = cli(&api, &oauth_only("lin_oauth_old", EXPIRED));
    let run = cli.run(&["auth", "whoami"]);
    run.success();
    let requests = api.requests();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert_eq!(requests[0].path, "/oauth/token");
    assert_eq!(
        form(&requests[0]),
        "grant_type=refresh_token&refresh_token=lin_oauth_old-refresh&client_id=stored-client"
    );
    assert_eq!(authorization(&requests[0]), None);
    assert!(!form(&requests[0]).contains("client_secret"));
    assert_eq!(
        authorization(&api.request("AuthStatus")),
        Some("Bearer lin_oauth_new")
    );
    let grant = stored(&cli);
    assert_eq!(stored_text(&grant, "access_token"), "lin_oauth_new");
    assert_eq!(
        stored_text(&grant, "refresh_token"),
        "lin_oauth_new-refresh"
    );
    assert_eq!(stored_text(&grant, "client_id"), "stored-client");
    // A renewal is the same login.
    assert_eq!(
        stored_text(&grant, "login_id"),
        "0123456789abcdef0123456789abcdef"
    );
    assert!(
        stored_text(&grant, "expires_at").as_str() > "2026-",
        "{grant:?}"
    );
    for text in [&run.stdout, &run.stderr] {
        assert!(!text.contains("lin_oauth"), "{run}");
    }
}

#[test]
fn an_expired_or_revoked_login_asks_to_log_in_again_without_a_request() {
    let api = MockLinear::start();
    api.on_http_with(
        "POST",
        "/oauth/token",
        400,
        &[("Content-Type", "application/json")],
        br#"{"error":"invalid_grant","error_description":"lin_oauth_old-refresh is revoked"}"#,
    );
    let cli = cli(&api, &oauth_only("lin_oauth_old", EXPIRED));
    let run = cli.run(&["auth", "whoami"]);
    run.auth_failure()
        .stderr_has("The OAuth login for workspace \"acme\" has expired or was revoked")
        .stderr_has("Run `linear auth login --oauth --plaintext` to log in again.");
    assert!(!run.stderr.contains("lin_oauth_old"), "{run}");
    assert_eq!(token_requests(&api).len(), 1);
    assert_eq!(cli.read(CREDENTIALS), oauth_only("lin_oauth_old", EXPIRED));
}

#[test]
fn the_login_hint_names_a_workspace_that_is_not_the_default() {
    let api = MockLinear::start();
    api.on_http_with(
        "POST",
        "/oauth/token",
        400,
        &[("Content-Type", "application/json")],
        br#"{"error":"invalid_grant"}"#,
    );
    cli(&api, &mixed("lin_oauth_old", EXPIRED))
        .run(&["auth", "whoami", "--workspace", "acme"])
        .auth_failure()
        .stderr_has(
            "Run `linear auth login --oauth --plaintext --workspace acme` to log in again.",
        );
}

#[test]
fn a_rate_limited_renewal_is_unavailable() {
    let api = MockLinear::start();
    api.on_http_with(
        "POST",
        "/oauth/token",
        429,
        &[("Content-Type", "application/json"), ("Retry-After", "7")],
        b"{}",
    );
    cli(&api, &oauth_only("lin_oauth_old", EXPIRED))
        .run(&["auth", "whoami"])
        .unavailable()
        .stderr_has("Failed to renew the OAuth login for workspace \"acme\"")
        .stderr_has("retry after 7 seconds");
}

fn graphql_error(code: &str) -> String {
    json!({
        "data": null,
        "errors": [{
            "message": "Not allowed",
            "extensions": { "code": code, "userPresentableMessage": "Not allowed" },
        }],
    })
    .to_string()
}

#[test]
fn a_rejected_access_token_fails_without_a_replay_or_a_renewal() {
    let api = MockLinear::start();
    api.on_raw("AuthStatus", 400, &graphql_error("AUTHENTICATION_ERROR"));
    let run = cli(&api, &oauth_only("lin_oauth_fresh", FRESH)).run(&["auth", "whoami"]);
    run.auth_failure().stderr_has("Not allowed").stderr_has(
        "If this keeps happening, run `linear auth login --oauth --plaintext` to log in again.",
    );
    assert_eq!(api.operations(), ["AuthStatus"]);
}

#[test]
fn a_permission_error_is_not_treated_as_a_rejected_login() {
    let api = MockLinear::start();
    api.on_raw("AuthStatus", 400, &graphql_error("FORBIDDEN"));
    let run = cli(&api, &oauth_only("lin_oauth_fresh", FRESH)).run(&["auth", "whoami"]);
    run.auth_failure().stderr_has("Not allowed");
    assert!(!run.stderr.contains("If this keeps happening"), "{run}");
    assert_eq!(api.operations(), ["AuthStatus"]);
}

#[test]
fn parallel_commands_renew_an_expired_login_once() {
    let api = MockLinear::start();
    renews_to(&api, "lin_oauth_new");
    for _ in 0..4 {
        api.on("AuthStatus", viewer());
    }
    let cli = cli(&api, &oauth_only("lin_oauth_old", EXPIRED));
    let runs: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| cli.run(&["auth", "whoami"])))
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("run"))
            .collect()
    });
    for run in &runs {
        run.success();
    }
    assert_eq!(token_requests(&api).len(), 1);
    let headers: Vec<_> = api
        .requests()
        .iter()
        .filter(|request| request.operation.as_deref() == Some("AuthStatus"))
        .map(|request| authorization(request).map(str::to_owned))
        .collect();
    assert_eq!(headers, vec![Some("Bearer lin_oauth_new".to_owned()); 4]);
    assert_eq!(stored_text(&stored(&cli), "access_token"), "lin_oauth_new");
}

#[test]
fn an_endpoint_from_a_dotenv_file_never_receives_a_login() {
    let api = MockLinear::start();
    let run = Cli::new()
        .env_remove("LINEAR_IGNORE_ENV_FILE")
        .file(
            "cwd/.env",
            &format!("LINEAR_GRAPHQL_ENDPOINT={}\n", api.url()),
        )
        .credentials(&oauth_only("lin_oauth_old", EXPIRED))
        .run(&["auth", "whoami"]);
    run.usage_error()
        .stderr_has("OAuth logins are not sent to")
        .stderr_has("(LINEAR_GRAPHQL_ENDPOINT from the .env file ")
        .stderr_has("Unset LINEAR_GRAPHQL_ENDPOINT, or use an API key.");
    assert!(api.requests().is_empty());
}

#[test]
fn a_remote_custom_endpoint_never_receives_a_login() {
    let run = Cli::new()
        .env("LINEAR_GRAPHQL_ENDPOINT", "https://example.invalid/graphql")
        .credentials(&oauth_only("lin_oauth_fresh", FRESH))
        .run(&["auth", "whoami"]);
    run.usage_error()
        .stderr_has("OAuth logins are not sent to https://example.invalid")
        .stderr_has("(LINEAR_GRAPHQL_ENDPOINT from the process environment)");
}

#[test]
fn token_prints_the_key_or_the_access_token_and_header_the_whole_line() {
    let api_key = Cli::new().credentials(&mixed("lin_oauth_fresh", FRESH));
    let fresh = Cli::new().credentials(&oauth_only("lin_oauth_fresh", FRESH));
    for (cli, args, expected) in [
        (&api_key, &["auth", "token"][..], "key-beta"),
        (
            &api_key,
            &["auth", "token", "--header"][..],
            "Authorization: key-beta",
        ),
        (&fresh, &["auth", "token"][..], "lin_oauth_fresh"),
        (
            &fresh,
            &["auth", "token", "--header"][..],
            "Authorization: Bearer lin_oauth_fresh",
        ),
        (
            &api_key,
            &["auth", "token", "--header", "--workspace", "acme"][..],
            "Authorization: Bearer lin_oauth_fresh",
        ),
    ] {
        let run = cli.run(args);
        assert_eq!(run.success().stdout, format!("{expected}\n"), "{args:?}");
    }
    let env = Cli::new().env("LINEAR_API_KEY", "lin_env");
    assert_eq!(
        env.run(&["auth", "token", "--header"]).success().stdout,
        "Authorization: lin_env\n"
    );
}

#[test]
fn token_renews_an_expiring_access_token_first() {
    let api = MockLinear::start();
    renews_to(&api, "lin_oauth_new");
    let cli = cli(&api, &oauth_only("lin_oauth_old", EXPIRED));
    assert_eq!(
        cli.run(&["auth", "token"]).success().stdout,
        "lin_oauth_new\n"
    );
    assert_eq!(token_requests(&api).len(), 1);
    assert_eq!(stored_text(&stored(&cli), "access_token"), "lin_oauth_new");
}

#[test]
fn list_shows_how_each_workspace_is_authenticated_and_renews_an_expired_login() {
    let api = MockLinear::start();
    renews_to(&api, "lin_oauth_new");
    let mut beta = crate::auth::login_viewer();
    beta["viewer"]["organization"]["name"] = json!("Beta Org");
    api.on("GetViewerAccount", crate::auth::login_viewer())
        .on("GetViewerAccount", beta);
    let cli = cli(&api, &mixed("lin_oauth_old", EXPIRED));
    let run = cli.run(&["auth", "list"]);
    run.success();
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert!(
        lines[0].contains("WORKSPACE") && lines[0].contains("AUTH"),
        "{run}"
    );
    let row = |workspace: &str| {
        lines
            .iter()
            .find(|line| line.split_whitespace().any(|word| word == workspace))
            .unwrap_or_else(|| panic!("no {workspace} row\n{run}"))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert!(row("acme").starts_with("acme oauth "), "{run}");
    assert!(row("beta").starts_with("* beta api key "), "{run}");
    assert_eq!(token_requests(&api).len(), 1);
    let mut headers: Vec<_> = api
        .requests()
        .iter()
        .filter(|request| request.operation.as_deref() == Some("GetViewerAccount"))
        .map(|request| authorization(request).unwrap_or_default().to_owned())
        .collect();
    headers.sort();
    assert_eq!(headers, ["Bearer lin_oauth_new", "key-beta"]);
    assert_eq!(stored_text(&stored(&cli), "access_token"), "lin_oauth_new");
}

#[test]
fn list_fails_on_a_client_configuration_error_as_for_an_api_key() {
    for credentials in [
        oauth_only("lin_oauth_fresh", FRESH),
        mixed("lin_oauth_fresh", FRESH),
    ] {
        let api = MockLinear::start();
        let run = cli(&api, &credentials)
            .env("SSL_CERT_FILE", "/nonexistent/ca.pem")
            .run(&["auth", "list"]);
        assert_ne!(run.code, 0, "{run}");
        run.stderr_has("SSL_CERT_FILE");
        assert_eq!(run.stdout, "", "{run}");
        assert!(api.requests().is_empty());
    }
}

#[test]
fn list_shows_a_refused_endpoint_in_the_oauth_row() {
    let api = MockLinear::start();
    api.on("GetViewerAccount", crate::auth::login_viewer());
    let run = Cli::new()
        .env_remove("LINEAR_IGNORE_ENV_FILE")
        .file(
            "cwd/.env",
            &format!("LINEAR_GRAPHQL_ENDPOINT={}\n", api.url()),
        )
        .credentials(&mixed("lin_oauth_fresh", FRESH))
        .run(&["auth", "list"]);
    run.success()
        .stdout_has("OAuth logins are not sent to")
        .stdout_has("Acme");
    assert_eq!(
        api.request("GetViewerAccount").header("authorization"),
        Some("key-beta")
    );
}

#[test]
fn list_shows_a_failed_renewal_in_its_row() {
    let api = MockLinear::start();
    api.on_http_with(
        "POST",
        "/oauth/token",
        400,
        &[("Content-Type", "application/json")],
        br#"{"error":"invalid_grant"}"#,
    );
    api.on("GetViewerAccount", crate::auth::login_viewer());
    let run = cli(&api, &mixed("lin_oauth_old", EXPIRED)).run(&["auth", "list"]);
    run.success()
        .stdout_has("The OAuth login for workspace \"acme\" has expired or was revoked")
        .stdout_has("Acme");
}

#[test]
fn api_sends_the_access_token_and_keeps_the_raw_response() {
    let api = MockLinear::start();
    api.on("Probe", json!({ "viewer": { "id": "user-1" } }));
    let run = cli(&api, &oauth_only("lin_oauth_fresh", FRESH))
        .run(&["api", "query Probe { viewer { id } }"]);
    assert_eq!(
        run.success().json(),
        json!({ "data": { "viewer": { "id": "user-1" } } })
    );
    assert_eq!(
        authorization(&api.request("Probe")),
        Some("Bearer lin_oauth_fresh")
    );
}

#[test]
fn api_prints_a_rejected_token_response_as_it_is() {
    let api = MockLinear::start();
    let body = graphql_error("AUTHENTICATION_ERROR");
    api.on_raw("Probe", 400, &body);
    let run = cli(&api, &oauth_only("lin_oauth_fresh", FRESH))
        .run(&["api", "query Probe { viewer { id } }"]);
    // An HTTP error status: the body goes to stderr, as it is.
    run.auth_failure();
    assert_eq!(run.stdout, "");
    assert_eq!(run.stderr, format!("{body}\n"));
    assert!(token_requests(&api).is_empty());
}

#[test]
fn signed_uploads_never_carry_the_access_token() {
    let api = MockLinear::start();
    api.on(
        "GetIssueId",
        json!({ "issue": { "id": "00000000-0000-4000-9000-000000000001" } }),
    )
    .on(
        "FileUpload",
        file_upload(&api, "notes.txt", "/signed/notes.txt"),
    )
    .on_http("PUT", "/signed/notes.txt", 200, b"")
    .on(
        "AttachmentCreate",
        json!({
            "attachmentCreate": {
                "success": true,
                "attachment": {
                    "id": "attachment-1",
                    "url": "https://uploads.linear.app/acme/notes.txt",
                    "title": "notes.txt"
                }
            }
        }),
    );
    cli(&api, &oauth_only("lin_oauth_fresh", FRESH))
        .file("cwd/notes.txt", "some notes\n")
        .run(&["issue", "attach", "eng-1", "notes.txt"])
        .success();
    for request in api.requests() {
        let expected = match request.method.as_str() {
            "PUT" => None,
            _ => Some("Bearer lin_oauth_fresh"),
        };
        assert_eq!(authorization(&request), expected, "{request:?}");
    }
}

#[test]
fn private_upload_downloads_carry_the_access_token() {
    use crate::network::{tls_fixture, tls_listener};
    let response = "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nContent-Type: image/png\r\n\
                    Connection: close\r\n\r\nPNGDATA"
        .to_owned();
    let (port, server) = tls_listener(true, response);
    let api = MockLinear::start();
    let mut issue = crate::issue_read::issue(false);
    issue["description"] = json!("See ![diagram](https://uploads.linear.app/acme/diagram.png).");
    api.on("GetIssueDetails", json!({ "issue": issue }));
    cli(&api, &oauth_only("lin_oauth_fresh", FRESH))
        .env("HTTPS_PROXY", &format!("http://127.0.0.1:{port}"))
        .env("SSL_CERT_FILE", &tls_fixture("test-ca.pem"))
        .run(&["issue", "view", "ENG-1", "--no-comments", "--no-pager"])
        .success();
    let observed = server.join().expect("TLS proxy");
    assert!(
        observed
            .connect
            .as_deref()
            .is_some_and(|head| head.starts_with("CONNECT uploads.linear.app:443 ")),
        "{:?}",
        observed.connect
    );
    let request = observed.request.to_ascii_lowercase();
    assert!(request.starts_with("get /acme/diagram.png "), "{request}");
    assert!(
        request.contains("\r\nauthorization: bearer lin_oauth_fresh\r\n"),
        "{request}"
    );
    assert_eq!(
        authorization(&api.request("GetIssueDetails")),
        Some("Bearer lin_oauth_fresh")
    );
}

#[test]
fn config_uses_an_oauth_default_workspace() {
    let api = MockLinear::start();
    api.on(
        "GetViewer",
        json!({ "viewer": { "organization": { "urlKey": "acme" } } }),
    )
    .on(
        "ResolveTeam",
        crate::team::resolved("team-eng-id", "ENG", "Engineering"),
    );
    let cli = cli(&api, &oauth_only("lin_oauth_fresh", FRESH));
    cli.run(&["config", "--team", "ENG", "--sort", "manual"])
        .success()
        .stdout_has("Configuration written to");
    assert_eq!(
        authorization(&api.request("GetViewer")),
        Some("Bearer lin_oauth_fresh")
    );
    assert!(
        cli.read("cwd/.linear.toml")
            .contains("workspace = \"acme\"")
    );
}

#[test]
fn default_switches_to_and_from_an_oauth_workspace() {
    let cli = Cli::new().credentials(&mixed("lin_oauth_fresh", FRESH));
    cli.run(&["auth", "default", "acme"])
        .success()
        .stdout_has("Default workspace set to: acme");
    assert!(cli.read(CREDENTIALS).starts_with("default = \"acme\"\n"));
    assert_eq!(
        cli.run(&["auth", "token"]).success().stdout,
        "lin_oauth_fresh\n"
    );
    cli.run(&["auth", "default", "beta"]).success();
    assert_eq!(cli.read(CREDENTIALS), mixed("lin_oauth_fresh", FRESH));
}

/// The value a keyring slot holds for `acme`'s grant with access token
/// `access`: unpadded base64url of the grant's JSON.
#[cfg(target_os = "linux")]
pub fn keyring_value(access: &str, expires_at: &str) -> String {
    URL_SAFE_NO_PAD.encode(
        json!({
            "v": 1,
            "client_id": "stored-client",
            "login_id": "0123456789abcdef0123456789abcdef",
            "access_token": access,
            "refresh_token": format!("{access}-refresh"),
            "expires_at": expires_at,
            "scope": ["read", "write"],
        })
        .to_string(),
    )
}

/// The grant JSON in a keyring value.
#[cfg(target_os = "linux")]
pub fn decode(value: &str) -> Value {
    let json = URL_SAFE_NO_PAD.decode(value.trim()).expect("base64url");
    serde_json::from_slice(&json).expect("grant JSON")
}

/// A fake `secret-tool` whose OAuth slot for `acme` holds `value`; a store
/// saves its stdin beside the stub.
#[cfg(target_os = "linux")]
fn keyring_with_grant(cli: Cli, value: &str) -> Cli {
    cli.stub_bin(
        "secret-tool",
        &format!(
            "[ \"$#\" -eq 0 ] && exit 2\n\
             if [ \"$1 $3 $5\" = 'lookup linear-cli-oauth acme' ]; then printf '%s' '{value}'; exit 0; fi\n\
             if [ \"$1\" = store ]; then cat > \"$0.stdin\"; exit 0; fi\n\
             exit 1"
        ),
    )
}

#[cfg(target_os = "linux")]
#[test]
fn a_renewal_rewrites_the_keyring_slot() {
    const KEYRING: &str = "default = \"acme\"\nworkspaces = [\"acme\"]\noauth = [\"acme\"]\n";
    let api = MockLinear::start();
    renews_to(&api, "lin_oauth_new");
    api.on("AuthStatus", viewer());
    let cli = keyring_with_grant(cli(&api, KEYRING), &keyring_value("lin_oauth_old", EXPIRED));
    cli.run(&["auth", "whoami"]).success();
    assert_eq!(
        authorization(&api.request("AuthStatus")),
        Some("Bearer lin_oauth_new")
    );
    assert_eq!(cli.read(CREDENTIALS), KEYRING);
    let stores: Vec<_> = cli
        .calls("secret-tool")
        .into_iter()
        .filter(|call| call.first().map(String::as_str) == Some("store"))
        .collect();
    assert_eq!(
        stores,
        [vec![
            "store",
            "--label",
            "linear-cli-oauth: acme",
            "service",
            "linear-cli-oauth",
            "account",
            "acme"
        ]]
    );
    let saved = decode(&cli.read("bin/secret-tool.stdin"));
    assert_eq!(saved["access_token"], "lin_oauth_new");
    assert_eq!(saved["refresh_token"], "lin_oauth_new-refresh");
    assert_eq!(saved["client_id"], "stored-client");
}

#[cfg(target_os = "linux")]
#[test]
fn migrate_moves_a_plaintext_login_to_its_keyring_slot() {
    let cli = keyring_with_grant(Cli::new().credentials(&mixed("lin_oauth_fresh", FRESH)), "");
    cli.run(&["auth", "migrate"])
        .success()
        .stdout_has("Migrated 2 workspace(s) to system keyring:");
    assert_eq!(
        cli.read(CREDENTIALS),
        "default = \"beta\"\nworkspaces = [\"acme\", \"beta\"]\noauth = [\"acme\"]\n"
    );
    let stores: Vec<Vec<String>> = cli
        .calls("secret-tool")
        .into_iter()
        .filter(|call| call.first().map(String::as_str) == Some("store"))
        .collect();
    assert!(
        stores.iter().any(
            |call| call.get(4).map(String::as_str) == Some("linear-cli-oauth")
                && call.get(6).map(String::as_str) == Some("acme")
        ),
        "{stores:?}"
    );
}

/// The real Secret Service, end to end: a plaintext login is migrated to
/// the keyring, renewed there, read by `auth token` and `auth list`, then
/// forgotten by `auth logout --local-only`. CI runs it with `--ignored`
/// against an unlocked keyring.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "uses the system keyring"]
fn system_keyring_oauth_round_trip() {
    let workspace = format!("linear-cli-oauth-test-{}", std::process::id());
    let api = MockLinear::start();
    let credentials = oauth_only("lin_oauth_old", EXPIRED).replace("acme", &workspace);
    let cli = cli(&api, &credentials).system_keyring();
    let _cleanup = LogOut {
        cli: &cli,
        workspace: &workspace,
    };

    cli.run(&["auth", "migrate"])
        .success()
        .stdout_has(&format!("  {workspace}\n"));
    assert_eq!(
        cli.read(CREDENTIALS),
        format!(
            "default = \"{workspace}\"\nworkspaces = [\"{workspace}\"]\noauth = [\"{workspace}\"]\n"
        )
    );
    let migrated = lookup(&workspace).expect("migrated grant");
    assert_eq!(decode(&migrated)["access_token"], "lin_oauth_old");

    renews_to(&api, "lin_oauth_new");
    api.on("AuthStatus", viewer());
    cli.run(&["auth", "whoami"]).success();
    assert_eq!(
        authorization(&api.request("AuthStatus")),
        Some("Bearer lin_oauth_new")
    );
    let renewed = decode(&lookup(&workspace).expect("renewed grant"));
    assert_eq!(renewed["access_token"], "lin_oauth_new");
    assert_eq!(renewed["refresh_token"], "lin_oauth_new-refresh");

    assert_eq!(
        cli.run(&["auth", "token"]).success().stdout,
        "lin_oauth_new\n"
    );
    api.on("GetViewerAccount", crate::auth::login_viewer());
    let run = cli.run(&["auth", "list"]);
    run.success().stdout_has("oauth").stdout_has("Acme");
    assert_eq!(token_requests(&api).len(), 1);

    cli.run(&["auth", "logout", &workspace, "--local-only", "--yes"])
        .success()
        .stdout_has(&format!("Removed credentials for workspace {workspace}"))
        .stderr_has("stays authorized at Linear");
    assert_eq!(lookup(&workspace), None, "the slot is gone");
    assert!(!cli.read(CREDENTIALS).contains(&workspace));
}

/// The real keyring's OAuth slot for `workspace`, if any.
#[cfg(target_os = "linux")]
fn lookup(workspace: &str) -> Option<String> {
    let output = std::process::Command::new("secret-tool")
        .args([
            "lookup",
            "service",
            "linear-cli-oauth",
            "account",
            workspace,
        ])
        .output()
        .expect("run secret-tool");
    output
        .status
        .success()
        .then(|| String::from_utf8(output.stdout).expect("UTF-8"))
}

/// Logs a test workspace out of the real keyring (`auth logout
/// --local-only`) if the test fails before it does, so no slot is left
/// behind.
#[cfg(target_os = "linux")]
struct LogOut<'a> {
    cli: &'a Cli,
    workspace: &'a str,
}

#[cfg(target_os = "linux")]
impl Drop for LogOut<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() && lookup(self.workspace).is_some() {
            self.cli
                .run(&["auth", "logout", self.workspace, "--local-only", "--yes"]);
        }
    }
}
