//! The session's renewal decisions, against a scripted token endpoint and a
//! plaintext credentials file in a temporary directory.
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::json;

use super::*;
use crate::auth::credential::{ClientId, LoginId};
use crate::auth::oauth::endpoints;
use crate::auth::test_support::{grant, keyring};
use crate::client::server::{Reply, Request, Server};
use crate::client::{ClientAuth, ClientConfig, EndpointUrl, LinearClient, RequestError};
use crate::config::{ConfigSecret, EndpointSource, ResolvedEndpoint};
use crate::error::ErrorKind;
use crate::graphql::envelope::GraphQlRequest;

const WORKSPACE: &str = "acme";

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .expect("valid time")
        .with_timezone(&Utc)
}

/// A year before the test grants expire.
fn early() -> DateTime<Utc> {
    at("2029-01-01T00:00:00Z")
}

/// Four minutes before the test grants expire: inside the margin.
fn late() -> DateTime<Utc> {
    at("2029-12-31T23:56:00Z")
}

/// A plaintext credentials file in a fresh temporary directory.
struct File {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

impl File {
    /// A file whose default workspace, `acme`, holds `grant` inline.
    fn with_grant(grant: &OAuthGrant) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("credentials.toml");
        let file = Self { _dir: dir, path };
        file.store(grant);
        file
    }

    fn store(&self, grant: &OAuthGrant) {
        let mut table = toml::Table::new();
        table.insert("default".to_owned(), WORKSPACE.into());
        table.insert(WORKSPACE.to_owned(), grant.to_table().into());
        self.write(&toml::to_string(&table).expect("serialize"));
    }

    fn write(&self, contents: &str) {
        std::fs::write(&self.path, contents).expect("write credentials");
    }

    fn stored(&self) -> OAuthGrant {
        let mut table: toml::Table = std::fs::read_to_string(&self.path)
            .expect("read credentials")
            .parse()
            .expect("TOML");
        match table.remove(WORKSPACE) {
            Some(toml::Value::Table(grant)) => OAuthGrant::from_table(grant).expect("a grant"),
            other => panic!("expected a stored grant, got {other:?}"),
        }
    }

    /// Makes every save fail: every temporary name the atomic write tries
    /// (`.<name>.<pid>.<n>.tmp`, `n` below 100) is taken.
    fn block_saves(&self) {
        let directory = self.path.parent().expect("parent");
        for attempt in 0..100 {
            let taken = directory.join(format!(
                ".credentials.toml.{}.{attempt}.tmp",
                std::process::id()
            ));
            std::fs::create_dir(taken).expect("take a temporary name");
        }
    }
}

/// A session for `acme` on `file`, holding `grant`, with the token endpoint
/// at `server` and the clock stopped at `now`.
fn session(file: &File, server: &Server, grant: OAuthGrant, now: DateTime<Utc>) -> OAuthSession {
    session_for(&file.path, server, grant, now, true, true)
}

fn session_for(
    path: &Path,
    server: &Server,
    grant: OAuthGrant,
    now: DateTime<Utc>,
    is_default: bool,
    plaintext: bool,
) -> OAuthSession {
    let endpoint = ResolvedEndpoint::new(
        EndpointUrl::parse(&server.url("/graphql")).expect("endpoint"),
        EndpointSource::Env,
    );
    OAuthSession::new(SessionInit {
        workspace: WORKSPACE.to_owned(),
        is_default,
        plaintext,
        credentials_path: path.to_owned(),
        keyring: keyring(&[]),
        endpoints: endpoints(&endpoint).expect("loopback endpoint"),
        tokens: TokenClient::new(&ClientConfig::default()).expect("token client"),
        grant,
    })
    .with_clock(Box::new(move || now))
    .with_lock_timeout(Duration::from_secs(5))
}

fn tokens(access: &str) -> Reply {
    Reply::json(&json!({
        "access_token": access,
        "refresh_token": format!("{access}-refresh"),
        "token_type": "Bearer",
        "expires_in": 86399,
        "scope": "read write",
    }))
}

fn invalid_grant() -> Reply {
    Reply::status(400, "application/json", r#"{"error":"invalid_grant"}"#)
}

fn form(request: &Request) -> String {
    String::from_utf8(request.body.clone()).expect("a form")
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

fn header_value(header: &AuthHeader) -> &str {
    header.value().expose()
}

#[tokio::test(flavor = "current_thread")]
async fn a_fresh_grant_is_used_without_any_request() {
    let file = File::with_grant(&grant("old"));
    let server = Server::start(vec![]);
    let session = session(&file, &server, grant("old"), early());
    let header = session.header().await.expect("header");
    assert_eq!(header_value(&header), bearer("old"));
    assert_eq!(header.secret().expose(), "old");
    assert!(server.finish().is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn an_expiring_grant_is_refreshed_saved_and_used() {
    let file = File::with_grant(&grant("old"));
    let server = Server::start(vec![tokens("new")]);
    let session = session(&file, &server, grant("old"), late());
    let header = session.header().await.expect("header");
    assert_eq!(header_value(&header), bearer("new"));
    let requests = server.finish();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/oauth/token");
    assert_eq!(
        form(&requests[0]),
        "grant_type=refresh_token&refresh_token=old-refresh&client_id=client-1"
    );
    let stored = file.stored();
    assert_eq!(stored.access_token().expose(), "new");
    assert_eq!(stored.refresh_token().expose(), "new-refresh");
    assert_eq!(stored.client_id().as_str(), "client-1");
    assert_eq!(
        stored.expires_at(),
        at("2029-12-31T23:56:00Z") + TimeDelta::seconds(86399)
    );
    assert_eq!(session.current(), stored);
    // The renewed grant is fresh: no further request.
    let again = Server::start(vec![]);
    assert_eq!(
        header_value(&session.header().await.expect("header")),
        bearer("new")
    );
    assert!(again.finish().is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn a_grant_another_process_renewed_is_adopted_without_a_request() {
    let file = File::with_grant(&grant("old"));
    let renewed = OAuthGrant::new(
        ClientId::new("client-1").expect("client id"),
        crate::auth::test_support::login_id(),
        ConfigSecret::new("theirs".to_owned()),
        ConfigSecret::new("theirs-refresh".to_owned()),
        at("2031-01-01T00:00:00Z"),
        vec!["read".to_owned()],
    )
    .expect("grant");
    file.store(&renewed);
    let server = Server::start(vec![]);
    let session = session(&file, &server, grant("old"), late());
    let header = session.header().await.expect("header");
    assert_eq!(header_value(&header), bearer("theirs"));
    assert!(server.finish().is_empty());
    assert_eq!(session.current(), renewed);
}

#[tokio::test(flavor = "current_thread")]
async fn a_stored_grant_of_another_login_is_neither_adopted_nor_renewed() {
    let file = File::with_grant(&grant("old"));
    let another_login = || LoginId::parse("f".repeat(32)).expect("login id");
    for (client, login_id, expires_at) in [
        // Another login through another OAuth app, fresh or expiring.
        (
            "client-2",
            crate::auth::test_support::login_id(),
            "2031-01-01T00:00:00Z",
        ),
        (
            "client-2",
            crate::auth::test_support::login_id(),
            "2029-12-31T23:57:00Z",
        ),
        // Another login through the same app, perhaps by another user.
        ("client-1", another_login(), "2031-01-01T00:00:00Z"),
        ("client-1", another_login(), "2029-12-31T23:57:00Z"),
    ] {
        let other = OAuthGrant::new(
            ClientId::new(client).expect("client id"),
            login_id,
            ConfigSecret::new("theirs".to_owned()),
            ConfigSecret::new("theirs-refresh".to_owned()),
            at(expires_at),
            vec!["read".to_owned()],
        )
        .expect("grant");
        file.store(&other);
        let server = Server::start(vec![]);
        let session = session(&file, &server, grant("old"), late());
        let error = session.header().await.expect_err("changed");
        assert_eq!(
            error.to_string(),
            "Credentials changed while this command ran"
        );
        assert!(server.finish().is_empty(), "{expires_at}");
        assert_eq!(session.current(), grant("old"));
        assert_eq!(file.stored(), other);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_newer_but_expiring_stored_grant_is_refreshed_with_its_own_refresh_token() {
    let file = File::with_grant(&grant("theirs"));
    let server = Server::start(vec![tokens("new")]);
    let session = session(&file, &server, grant("old"), late());
    session.header().await.expect("header");
    let requests = server.finish();
    assert_eq!(requests.len(), 1);
    assert!(
        form(&requests[0]).contains("&refresh_token=theirs-refresh&"),
        "{}",
        form(&requests[0])
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_removed_or_switched_workspace_is_a_change_to_run_again() {
    for contents in [
        "default = \"beta\"\nbeta = \"key-beta\"\n",
        "default = \"acme\"\nacme = \"lin_api_key\"\n",
    ] {
        let file = File::with_grant(&grant("old"));
        file.write(contents);
        let server = Server::start(vec![]);
        let session = session(&file, &server, grant("old"), late());
        let error = session.header().await.expect_err("changed");
        assert_eq!(
            error.to_string(),
            "Credentials changed while this command ran",
            "{contents}"
        );
        assert_eq!(error.hint(), Some("Run the command again."));
        assert!(server.finish().is_empty());
        assert_eq!(std::fs::read_to_string(&file.path).expect("read"), contents);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_network_failure_is_retried_once_with_the_same_refresh_token() {
    let file = File::with_grant(&grant("old"));
    let server = Server::start(vec![Reply::Hangup, tokens("new")]);
    let session = session(&file, &server, grant("old"), late());
    let header = session.header().await.expect("header");
    assert_eq!(header_value(&header), bearer("new"));
    let requests = server.finish();
    assert_eq!(requests.len(), 2);
    assert_eq!(form(&requests[0]), form(&requests[1]));
    assert_eq!(file.stored().access_token().expose(), "new");
}

#[tokio::test(flavor = "current_thread")]
async fn a_second_network_failure_is_unavailable() {
    let file = File::with_grant(&grant("old"));
    let server = Server::start(vec![Reply::Hangup, Reply::Hangup]);
    let session = session(&file, &server, grant("old"), late());
    let error = session.header().await.expect_err("unreachable");
    assert_eq!(error.exit_code(), 5);
    assert!(
        error
            .to_string()
            .starts_with("Failed to renew the OAuth login for workspace \"acme\": "),
        "{error}"
    );
    assert_eq!(server.finish().len(), 2);
    assert_eq!(file.stored(), grant("old"));
}

#[tokio::test(flavor = "current_thread")]
async fn an_invalid_grant_asks_to_log_in_again() {
    // `plaintext` only says which command to suggest; the file is plaintext.
    for (is_default, plaintext, command) in [
        (true, false, "linear auth login --oauth"),
        (false, false, "linear auth login --oauth --workspace acme"),
        (true, true, "linear auth login --oauth --plaintext"),
        (
            false,
            true,
            "linear auth login --oauth --plaintext --workspace acme",
        ),
    ] {
        let file = File::with_grant(&grant("old"));
        let server = Server::start(vec![invalid_grant()]);
        let session = session_for(
            &file.path,
            &server,
            grant("old"),
            late(),
            is_default,
            plaintext,
        );
        let error = session.header().await.expect_err("refused");
        assert_eq!(error.exit_code(), 4);
        assert_eq!(
            error.to_string(),
            "The OAuth login for workspace \"acme\" has expired or was revoked"
        );
        assert_eq!(
            error.hint(),
            Some(format!("Run `{command}` to log in again.").as_str())
        );
        assert_eq!(server.finish().len(), 1);
        // The login is kept until the user logs in again or out.
        assert_eq!(file.stored(), grant("old"));
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_rate_limited_refresh_is_unavailable_and_names_the_wait() {
    let file = File::with_grant(&grant("old"));
    let server = Server::start(vec![
        Reply::status(429, "application/json", "{}").header("retry-after", "42"),
    ]);
    let session = session(&file, &server, grant("old"), late());
    let error = session.header().await.expect_err("rate limited");
    assert_eq!(error.exit_code(), 5);
    assert!(
        error.to_string().contains("retry after 42 seconds"),
        "{error}"
    );
    assert_eq!(server.finish().len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn a_renewal_that_cannot_be_saved_fails_without_showing_tokens() {
    let file = File::with_grant(&grant("old"));
    file.block_saves();
    let server = Server::start(vec![tokens("lin_oauth_rotated")]);
    let session = session(&file, &server, grant("old"), late());
    let error = session.header().await.expect_err("not saved");
    assert!(matches!(error.kind(), ErrorKind::Failed(Failure::General)));
    let text = error.to_string();
    assert!(
        text.starts_with(
            "The OAuth login for workspace \"acme\" was renewed at Linear but could not be saved: "
        ),
        "{text}"
    );
    assert!(
        error
            .hint()
            .is_some_and(|hint| hint.contains("`linear auth login --oauth --plaintext`")),
        "{error:?}"
    );
    assert!(
        !format!("{error:?}").contains("lin_oauth_rotated"),
        "{error:?}"
    );
    assert_eq!(server.finish().len(), 1);
    assert_eq!(file.stored(), grant("old"));
}

#[tokio::test(flavor = "current_thread")]
async fn a_stale_mark_renews_a_grant_that_has_not_expired() {
    let file = File::with_grant(&grant("old"));
    let server = Server::start(vec![tokens("new")]);
    let session = session(&file, &server, grant("old"), early());
    let used = session.header().await.expect("header");
    session.mark_stale(&used);
    let header = session.header().await.expect("header");
    assert_eq!(header_value(&header), bearer("new"));
    assert_eq!(server.finish().len(), 1);
    assert_eq!(file.stored().access_token().expose(), "new");
}

#[tokio::test(flavor = "current_thread")]
async fn only_one_renewal_follows_stale_marks() {
    let file = File::with_grant(&grant("old"));
    let server = Server::start(vec![tokens("new")]);
    let session = session(&file, &server, grant("old"), early());
    let first = session.header().await.expect("header");
    session.mark_stale(&first);
    let second = session.header().await.expect("header");
    assert_eq!(header_value(&second), bearer("new"));
    // Linear rejects the renewed token too: that needs a new login.
    session.mark_stale(&second);
    let third = session.header().await.expect("header");
    assert_eq!(header_value(&third), bearer("new"));
    assert_eq!(server.finish().len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn a_stale_mark_for_a_replaced_token_is_ignored() {
    let file = File::with_grant(&grant("old"));
    let server = Server::start(vec![tokens("new")]);
    let session = session(&file, &server, grant("old"), late());
    let old = AuthHeader::bearer(&grant("old"));
    session.header().await.expect("renewed");
    // A request sent with the old token fails after the renewal.
    session.mark_stale(&old);
    let header = session.header().await.expect("header");
    assert_eq!(header_value(&header), bearer("new"));
    assert_eq!(server.finish().len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn concurrent_requests_renew_once() {
    let file = File::with_grant(&grant("old"));
    let server = Server::start(vec![tokens("new")]);
    let session = session(&file, &server, grant("old"), late());
    let (first, second) = tokio::join!(session.header(), session.header());
    assert_eq!(header_value(&first.expect("first")), bearer("new"));
    assert_eq!(header_value(&second.expect("second")), bearer("new"));
    assert_eq!(server.finish().len(), 1);
}

/// A client authenticating through `session`, sending GraphQL to `server`.
fn client(server: &Server, session: OAuthSession) -> LinearClient {
    LinearClient::new(
        EndpointUrl::parse(&server.url("/graphql")).expect("endpoint"),
        ClientAuth::OAuth(std::sync::Arc::new(session)),
        ClientConfig::default(),
    )
    .expect("client")
}

fn probe() -> GraphQlRequest {
    GraphQlRequest {
        query: "{ viewer { id } }".to_owned(),
        variables: None,
        operation_name: None,
    }
}

fn graphql(status: u16, body: &serde_json::Value) -> Reply {
    Reply::status(status, "application/json", body.to_string())
}

#[tokio::test(flavor = "current_thread")]
async fn a_rejected_request_is_not_replayed_and_the_next_one_renews_first() {
    let file = File::with_grant(&grant("old"));
    let rejected = json!({
        "data": null,
        "errors": [{
            "message": "Authentication required",
            "extensions": { "code": "AUTHENTICATION_ERROR" },
        }],
    });
    let server = Server::start(vec![
        graphql(400, &rejected),
        tokens("new"),
        graphql(200, &json!({ "data": { "viewer": { "id": "user-1" } } })),
    ]);
    let session = session(&file, &server, grant("old"), early());
    let client = client(&server, session);
    let failure = client
        .execute_request::<serde_json::Value>(&probe())
        .await
        .expect_err("rejected");
    assert!(
        matches!(failure, RequestError::OAuthRejected { .. }),
        "{failure:?}"
    );
    let error = Error::from(failure);
    assert_eq!(error.exit_code(), 4);
    assert_eq!(error.to_string(), "Authentication required");
    // The session's own login command: its file is plaintext.
    assert_eq!(
        error.hint(),
        Some(
            "If this keeps happening, run `linear auth login --oauth --plaintext` to log in again."
        )
    );
    client
        .execute_request::<serde_json::Value>(&probe())
        .await
        .expect("renewed");
    let requests = server.finish();
    let seen: Vec<_> = requests
        .iter()
        .map(|request| (request.path.as_str(), request.header("authorization")))
        .collect();
    assert_eq!(
        seen,
        [
            ("/graphql", Some("Bearer old")),
            ("/oauth/token", None),
            ("/graphql", Some("Bearer new")),
        ]
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_permission_error_does_not_renew() {
    let file = File::with_grant(&grant("old"));
    let forbidden = json!({
        "data": null,
        "errors": [{ "message": "Forbidden", "extensions": { "code": "FORBIDDEN" } }],
    });
    let server = Server::start(vec![
        graphql(400, &forbidden),
        graphql(200, &json!({ "data": { "viewer": { "id": "user-1" } } })),
    ]);
    let client = client(&server, session(&file, &server, grant("old"), early()));
    let failure = client
        .execute_request::<serde_json::Value>(&probe())
        .await
        .expect_err("forbidden");
    assert!(
        matches!(failure, RequestError::GraphQl { .. }),
        "{failure:?}"
    );
    assert_eq!(Error::from(failure).hint(), None);
    client
        .execute_request::<serde_json::Value>(&probe())
        .await
        .expect("same token");
    let requests = server.finish();
    assert!(
        requests
            .iter()
            .all(|request| request.header("authorization") == Some("Bearer old")),
        "{requests:?}"
    );
}

/// A keyring whose every call blocks its thread for `delay`, the way a
/// keyring helper waiting on a locked keyring does, holding one OAuth slot.
struct SlowKeyring {
    delay: Duration,
    slot: Mutex<ConfigSecret>,
    /// When the first lookup returned.
    looked_up: Mutex<Option<std::time::Instant>>,
}

impl Keyring for SlowKeyring {
    fn get(&self, _: crate::auth::keyring::Slot, _: &str) -> crate::auth::keyring::LookupResult {
        std::thread::sleep(self.delay);
        self.looked_up
            .lock()
            .expect("lock")
            .get_or_insert_with(std::time::Instant::now);
        crate::auth::keyring::LookupResult::Hit(self.slot.lock().expect("lock").clone())
    }
    fn set(&self, _: crate::auth::keyring::Slot, _: &str, secret: &ConfigSecret) -> Result<()> {
        std::thread::sleep(self.delay);
        *self.slot.lock().expect("lock") = secret.clone();
        Ok(())
    }
    fn delete(&self, _: crate::auth::keyring::Slot, _: &str) -> Result<()> {
        unreachable!("a renewal never deletes")
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_slow_keyring_does_not_stall_the_runtime_during_a_renewal() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("credentials.toml");
    std::fs::write(
        &path,
        "default = \"acme\"\nworkspaces = [\"acme\"]\noauth = [\"acme\"]\n",
    )
    .expect("write credentials");
    let keyring = std::sync::Arc::new(SlowKeyring {
        delay: Duration::from_millis(400),
        slot: Mutex::new(grant("old").to_keyring_value().expect("encodes")),
        looked_up: Mutex::new(None),
    });
    let server = Server::start(vec![tokens("new")]);
    let endpoint = ResolvedEndpoint::new(
        EndpointUrl::parse(&server.url("/graphql")).expect("endpoint"),
        EndpointSource::Env,
    );
    let shared: Box<dyn Keyring> = Box::new(SharedKeyring(std::sync::Arc::clone(&keyring)));
    let session = OAuthSession::new(SessionInit {
        workspace: WORKSPACE.to_owned(),
        is_default: true,
        plaintext: false,
        credentials_path: path,
        keyring: shared,
        endpoints: endpoints(&endpoint).expect("loopback endpoint"),
        tokens: TokenClient::new(&ClientConfig::default()).expect("token client"),
        grant: grant("old"),
    })
    .with_clock(Box::new(late))
    .with_lock_timeout(Duration::from_secs(5));
    // Another request's timer on the same single-threaded runtime.
    let ticked = async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        std::time::Instant::now()
    };
    let (header, ticked) = tokio::join!(session.header(), ticked);
    assert_eq!(header_value(&header.expect("header")), bearer("new"));
    let looked_up = keyring
        .looked_up
        .lock()
        .expect("lock")
        .expect("the slot was read");
    assert!(ticked < looked_up, "the timer waited for the keyring");
    let saved = keyring.slot.lock().expect("lock").clone();
    assert_eq!(
        OAuthGrant::from_keyring_value(saved.expose())
            .expect("a grant")
            .access_token()
            .expose(),
        "new"
    );
    assert_eq!(server.finish().len(), 1);
}

/// Hands a test's [`SlowKeyring`] to a session while the test keeps it.
struct SharedKeyring(std::sync::Arc<SlowKeyring>);

impl Keyring for SharedKeyring {
    fn get(
        &self,
        slot: crate::auth::keyring::Slot,
        workspace: &str,
    ) -> crate::auth::keyring::LookupResult {
        self.0.get(slot, workspace)
    }
    fn set(
        &self,
        slot: crate::auth::keyring::Slot,
        workspace: &str,
        secret: &ConfigSecret,
    ) -> Result<()> {
        self.0.set(slot, workspace, secret)
    }
    fn delete(&self, slot: crate::auth::keyring::Slot, workspace: &str) -> Result<()> {
        self.0.delete(slot, workspace)
    }
}
