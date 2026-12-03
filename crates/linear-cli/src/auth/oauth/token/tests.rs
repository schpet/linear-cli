use std::net::TcpListener;

use chrono::TimeZone;
use serde_json::json;

use super::*;
use crate::auth::oauth::endpoints;
use crate::client::EndpointUrl;
use crate::client::server::{Reply, Server};
use crate::config::{EndpointSource, ResolvedEndpoint};

fn endpoints_at(url: &str) -> OAuthEndpoints {
    endpoints(&ResolvedEndpoint::new(
        EndpointUrl::parse(url).expect("endpoint"),
        EndpointSource::Env,
    ))
    .expect("loopback endpoint")
}

fn endpoints_for(server: &Server) -> OAuthEndpoints {
    endpoints_at(&server.url("/graphql"))
}

fn client() -> TokenClient {
    TokenClient::new(&ClientConfig::default()).expect("client")
}

fn client_id() -> ClientId {
    ClientId::new("the-client").expect("client id")
}

fn tokens(scope: Value) -> Value {
    json!({
        "access_token": "lin_oauth_access",
        "refresh_token": "lin_refresh",
        "token_type": "Bearer",
        "expires_in": 86399,
        "scope": scope,
        "extra": {"ignored": true},
    })
}

/// Serves `replies` and returns the result of one `exchange` against them.
async fn exchange_with(replies: Vec<Reply>) -> Result<TokenSet, OAuthFailure> {
    let server = Server::start(replies);
    let result = client()
        .exchange(
            &endpoints_for(&server),
            &client_id(),
            &AuthCode::from_text("the-code"),
            &Verifier::from_text("the-verifier"),
        )
        .await;
    server.finish();
    result
}

async fn refresh_with(replies: Vec<Reply>) -> Result<TokenSet, OAuthFailure> {
    let server = Server::start(replies);
    let result = client()
        .refresh(
            &endpoints_for(&server),
            &client_id(),
            &ConfigSecret::new("old-refresh".to_owned()),
        )
        .await;
    server.finish();
    result
}

fn protocol(result: Result<TokenSet, OAuthFailure>) -> ProtocolCategory {
    match result {
        Err(OAuthFailure::Protocol { category }) => category,
        other => panic!("expected a protocol failure, got {other:?}"),
    }
}

fn error_reply(status: u16, body: &Value) -> Reply {
    Reply::status(status, "application/json", body.to_string())
}

#[tokio::test(flavor = "current_thread")]
async fn exchange_sends_exactly_the_pkce_form() {
    let server = Server::start(vec![Reply::json(&tokens(json!("read write")))]);
    let tokens = client()
        .exchange(
            &endpoints_for(&server),
            &client_id(),
            &AuthCode::from_text("the-code"),
            &Verifier::from_text("the-verifier"),
        )
        .await
        .expect("exchange");
    let requests = server.finish();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/oauth/token");
    assert_eq!(
        request.header("content-type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(request.header("accept"), Some("application/json"));
    assert_eq!(request.header("authorization"), None, "no Basic auth");
    let body = String::from_utf8(request.body.clone()).expect("form");
    assert_eq!(
        body,
        "grant_type=authorization_code&code=the-code\
         &redirect_uri=http%3A%2F%2F127.0.0.1%3A47653%2Foauth%2Fcallback\
         &client_id=the-client&code_verifier=the-verifier"
    );
    assert!(!body.contains("client_secret"));
    assert_eq!(tokens.access_token.expose(), "lin_oauth_access");
    assert_eq!(tokens.refresh_token.expose(), "lin_refresh");
    assert_eq!(tokens.expires_in, Duration::from_secs(86399));
    assert_eq!(tokens.scope, ["read", "write"]);
}

#[tokio::test(flavor = "current_thread")]
async fn refresh_sends_the_refresh_form() {
    let server = Server::start(vec![Reply::json(&tokens(json!("read")))]);
    client()
        .refresh(
            &endpoints_for(&server),
            &client_id(),
            &ConfigSecret::new("old+refresh/token".to_owned()),
        )
        .await
        .expect("refresh");
    let requests = server.finish();
    let request = &requests[0];
    assert_eq!(request.path, "/oauth/token");
    assert_eq!(request.header("authorization"), None);
    assert_eq!(
        String::from_utf8(request.body.clone()).expect("form"),
        "grant_type=refresh_token&refresh_token=old%2Brefresh%2Ftoken&client_id=the-client"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn scope_may_be_a_string_or_an_array() {
    let cases = [
        (json!("read write"), vec!["read", "write"]),
        (json!(" read  write "), vec!["read", "write"]),
        (json!("read,write"), vec!["read,write"]),
        (
            json!(["read", "write", "admin"]),
            vec!["read", "write", "admin"],
        ),
        (json!([]), vec![]),
        (json!(""), vec![]),
        (Value::Null, vec![]),
    ];
    for (scope, expected) in cases {
        let tokens = exchange_with(vec![Reply::json(&tokens(scope.clone()))])
            .await
            .expect("exchange");
        assert_eq!(tokens.scope, expected, "{scope}");
    }
    for scope in [
        json!(42),
        json!(["read", 1]),
        json!([""]),
        json!({"read": true}),
    ] {
        let category = protocol(exchange_with(vec![Reply::json(&tokens(scope.clone()))]).await);
        assert_eq!(category, ProtocolCategory::Scope, "{scope}");
    }
    let too_many: Vec<String> = (0..=MAX_SCOPES).map(|n| format!("s{n}")).collect();
    let category = protocol(exchange_with(vec![Reply::json(&tokens(json!(too_many)))]).await);
    assert_eq!(category, ProtocolCategory::Scope);
}

#[tokio::test(flavor = "current_thread")]
async fn token_responses_are_parsed_strictly() {
    let with = |change: &dyn Fn(&mut serde_json::Map<String, Value>)| {
        let Value::Object(mut fields) = tokens(json!("read")) else {
            unreachable!()
        };
        change(&mut fields);
        Value::Object(fields)
    };
    let long_token = "a".repeat(MAX_TOKEN_LEN + 1);
    let cases: Vec<(Value, ProtocolCategory)> = vec![
        (
            with(&|f| {
                f.insert("token_type".into(), json!("mac"));
            }),
            ProtocolCategory::TokenType,
        ),
        (
            with(&|f| {
                f.remove("token_type");
            }),
            ProtocolCategory::TokenType,
        ),
        (
            with(&|f| {
                f.remove("refresh_token");
            }),
            ProtocolCategory::RefreshToken,
        ),
        (
            with(&|f| {
                f.insert("refresh_token".into(), json!(""));
            }),
            ProtocolCategory::RefreshToken,
        ),
        (
            with(&|f| {
                f.remove("access_token");
            }),
            ProtocolCategory::AccessToken,
        ),
        (
            with(&|f| {
                f.insert("access_token".into(), json!("has space"));
            }),
            ProtocolCategory::AccessToken,
        ),
        (
            with(&|f| {
                f.insert("access_token".into(), json!(long_token));
            }),
            ProtocolCategory::AccessToken,
        ),
        (
            with(&|f| {
                f.insert("access_token".into(), json!(7));
            }),
            ProtocolCategory::AccessToken,
        ),
        (
            with(&|f| {
                f.insert("expires_in".into(), json!(0));
            }),
            ProtocolCategory::ExpiresIn,
        ),
        (
            with(&|f| {
                f.insert("expires_in".into(), json!(-5));
            }),
            ProtocolCategory::ExpiresIn,
        ),
        (
            with(&|f| {
                f.insert("expires_in".into(), json!(3600.5));
            }),
            ProtocolCategory::ExpiresIn,
        ),
        (
            with(&|f| {
                f.insert("expires_in".into(), json!("3600"));
            }),
            ProtocolCategory::ExpiresIn,
        ),
        (
            with(&|f| {
                f.insert("expires_in".into(), json!(u64::MAX));
            }),
            ProtocolCategory::ExpiresIn,
        ),
        (
            with(&|f| {
                f.insert("expires_in".into(), json!(MAX_EXPIRES_IN_SECS + 1));
            }),
            ProtocolCategory::ExpiresIn,
        ),
        (
            with(&|f| {
                f.remove("expires_in");
            }),
            ProtocolCategory::ExpiresIn,
        ),
        (json!(["not", "an", "object"]), ProtocolCategory::Body),
    ];
    for (body, category) in cases {
        let result = exchange_with(vec![Reply::json(&body)]).await;
        assert_eq!(protocol(result), category, "{body}");
    }
    let category = protocol(exchange_with(vec![Reply::status(200, "text/html", "<html>")]).await);
    assert_eq!(category, ProtocolCategory::Body);
    // Case does not matter for the token type.
    let lower = with(&|f| {
        f.insert("token_type".into(), json!("bearer"));
    });
    exchange_with(vec![Reply::json(&lower)])
        .await
        .expect("lowercase bearer");
    let longest = with(&|f| {
        f.insert("expires_in".into(), json!(MAX_EXPIRES_IN_SECS));
    });
    exchange_with(vec![Reply::json(&longest)])
        .await
        .expect("the longest expiry");
}

#[test]
fn a_token_set_becomes_a_grant_with_checked_arithmetic() {
    let set = TokenSet {
        access_token: ConfigSecret::new("access".to_owned()),
        refresh_token: ConfigSecret::new("refresh".to_owned()),
        expires_in: Duration::from_secs(86399),
        scope: vec!["read".to_owned(), "write".to_owned()],
    };
    let started = Utc.with_ymd_and_hms(2026, 12, 2, 10, 0, 0).unwrap();
    let grant = set
        .clone()
        .into_grant(client_id(), crate::auth::test_support::login_id(), started)
        .expect("grant");
    assert_eq!(grant.client_id(), &client_id());
    assert_eq!(grant.access_token().expose(), "access");
    assert_eq!(grant.refresh_token().expose(), "refresh");
    assert_eq!(
        grant.expires_at(),
        Utc.with_ymd_and_hms(2026, 12, 3, 9, 59, 59).unwrap()
    );
    assert_eq!(grant.scope(), ["read", "write"]);

    let overflow = TokenSet {
        expires_in: Duration::from_secs(u64::MAX),
        ..set.clone()
    };
    assert!(matches!(
        overflow.into_grant(client_id(), crate::auth::test_support::login_id(), started),
        Err(OAuthFailure::Protocol {
            category: ProtocolCategory::ExpiresIn
        })
    ));
    let past_9999 = TokenSet {
        expires_in: Duration::from_secs(MAX_EXPIRES_IN_SECS),
        ..set
    };
    let late = Utc.with_ymd_and_hms(9999, 6, 1, 0, 0, 0).unwrap();
    assert!(matches!(
        past_9999.into_grant(client_id(), crate::auth::test_support::login_id(), late),
        Err(OAuthFailure::Protocol {
            category: ProtocolCategory::Grant(InvalidGrant::ExpiresAt)
        })
    ));
}

#[tokio::test(flavor = "current_thread")]
async fn oauth_errors_are_classified_by_their_code() {
    let cases: Vec<(Reply, &str)> = vec![
        (
            error_reply(
                400,
                &json!({"error": "invalid_grant", "error_description": "SECRET"}),
            ),
            "InvalidGrant",
        ),
        (
            error_reply(401, &json!({"error": "invalid_client"})),
            "InvalidClient",
        ),
        (
            error_reply(
                400,
                &json!({"error": "invalid_request", "error_description": "Refresh token expired"}),
            ),
            "InvalidGrant",
        ),
        (
            error_reply(
                400,
                &json!({"error": "invalid_request", "error_description": "The refresh token was revoked."}),
            ),
            "InvalidGrant",
        ),
    ];
    for (reply, expected) in cases {
        let failure = refresh_with(vec![reply]).await.expect_err("failure");
        assert_eq!(format!("{failure:?}"), expected);
    }
    let category = protocol(
        refresh_with(vec![error_reply(
            400,
            &json!({"error": "invalid_request", "error_description": "missing parameter"}),
        )])
        .await,
    );
    assert_eq!(
        category,
        ProtocolCategory::Error("invalid_request".to_owned())
    );
    let category =
        protocol(refresh_with(vec![error_reply(400, &json!({"error": "<script>SECRET"}))]).await);
    assert_eq!(category, ProtocolCategory::Status(StatusCode::BAD_REQUEST));
    let category =
        protocol(refresh_with(vec![Reply::status(403, "text/plain", "forbidden SECRET")]).await);
    assert_eq!(category, ProtocolCategory::Status(StatusCode::FORBIDDEN));
    let category =
        protocol(refresh_with(vec![Reply::json(&json!({"ok": true})).header("x", "y")]).await);
    assert_eq!(category, ProtocolCategory::AccessToken);
}

#[tokio::test(flavor = "current_thread")]
async fn rate_limits_server_errors_and_network_failures_are_unavailable() {
    let limited = refresh_with(vec![
        Reply::status(429, "text/plain", "slow down").header("retry-after", "7"),
    ])
    .await
    .expect_err("rate limited");
    assert!(matches!(
        limited,
        OAuthFailure::RateLimited {
            retry_after: Some(wait)
        } if wait == Duration::from_secs(7)
    ));
    let error = Error::from(limited);
    assert_eq!(error.exit_code(), 5);
    assert_eq!(
        error.to_string(),
        "Linear's OAuth endpoint rate limited the request; retry after 7 seconds"
    );

    let unknown = refresh_with(vec![Reply::status(429, "text/plain", "")])
        .await
        .expect_err("rate limited");
    assert!(matches!(
        unknown,
        OAuthFailure::RateLimited { retry_after: None }
    ));

    // The server gave up waiting for the request: a timeout, not a token
    // response to make sense of.
    for body in ["", r#"{"error":"timeout"}"#] {
        let timeout = refresh_with(vec![Reply::status(408, "application/json", body)])
            .await
            .expect_err("timed out");
        assert!(matches!(timeout, OAuthFailure::Timeout), "{timeout:?}");
        assert_eq!(Error::from(timeout).exit_code(), 5);
    }

    let server = refresh_with(vec![Reply::status(503, "text/plain", "down")])
        .await
        .expect_err("server");
    assert!(matches!(server, OAuthFailure::Server { status } if status == 503));
    assert_eq!(
        Error::from(server).to_string(),
        "Linear's OAuth endpoint failed with HTTP 503"
    );

    let closed = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/graphql", closed.local_addr().expect("address"));
    drop(closed);
    let network = client()
        .refresh(
            &endpoints_at(&url),
            &client_id(),
            &ConfigSecret::new("old".to_owned()),
        )
        .await
        .expect_err("connection refused");
    assert!(
        matches!(network, OAuthFailure::Network { .. }),
        "{network:?}"
    );
    let error = Error::from(network);
    assert_eq!(error.exit_code(), 5);
    assert!(
        error
            .to_string()
            .starts_with("Could not reach Linear's OAuth endpoint")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_redirect_is_never_followed() {
    let elsewhere = Server::start(vec![Reply::json(&tokens(json!("read")))]);
    let redirect =
        Reply::status(307, "text/plain", "").header("location", &elsewhere.url("/oauth/token"));
    let failure = exchange_with(vec![redirect]).await.expect_err("redirect");
    assert!(matches!(failure, OAuthFailure::Redirected));
    assert!(elsewhere.finish().is_empty(), "the form went nowhere else");
    assert_eq!(Error::from(failure).exit_code(), 5);
}

#[tokio::test(flavor = "current_thread")]
async fn an_oversized_response_is_refused() {
    let padding = "x".repeat(ResponseCap::TOKEN.bytes());
    let mut body = tokens(json!("read"));
    body["padding"] = json!(padding);
    let category = protocol(exchange_with(vec![Reply::json(&body)]).await);
    assert_eq!(category, ProtocolCategory::TooLarge);
}

#[tokio::test(flavor = "current_thread")]
async fn revocation_outcomes_follow_the_status() {
    let revoke = |reply: Reply, hint: TokenHint| async move {
        let server = Server::start(vec![reply]);
        let outcome = client()
            .revoke(
                &endpoints_for(&server),
                &ConfigSecret::new("tok&en".to_owned()),
                hint,
            )
            .await;
        (outcome, server.finish())
    };
    let (outcome, requests) =
        revoke(Reply::status(200, "text/plain", ""), TokenHint::AccessToken).await;
    assert!(matches!(outcome, RevokeOutcome::Revoked));
    assert_eq!(requests[0].path, "/oauth/revoke");
    assert_eq!(requests[0].header("authorization"), None);
    assert_eq!(
        String::from_utf8(requests[0].body.clone()).expect("form"),
        "token=tok%26en&token_type_hint=access_token"
    );
    let (_, requests) = revoke(
        Reply::status(200, "text/plain", ""),
        TokenHint::RefreshToken,
    )
    .await;
    assert_eq!(
        String::from_utf8(requests[0].body.clone()).expect("form"),
        "token=tok%26en&token_type_hint=refresh_token"
    );
    let (outcome, _) = revoke(
        error_reply(401, &json!({"error": "invalid_token"})),
        TokenHint::AccessToken,
    )
    .await;
    assert!(matches!(outcome, RevokeOutcome::AlreadyInvalid));
    let indeterminate = [
        (
            Reply::status(429, "text/plain", "").header("retry-after", "3"),
            "RateLimited",
        ),
        (Reply::status(500, "text/plain", ""), "Server"),
        (Reply::status(502, "text/plain", ""), "Server"),
        (Reply::status(408, "text/plain", ""), "Timeout"),
        (
            Reply::status(307, "text/plain", "").header("location", "http://127.0.0.1:1/"),
            "Redirected",
        ),
        (Reply::status(308, "text/plain", ""), "Redirected"),
        (
            error_reply(400, &json!({"error": "invalid_request"})),
            "Protocol",
        ),
        (Reply::status(403, "text/plain", ""), "Protocol"),
        (Reply::status(404, "text/plain", ""), "Protocol"),
        (Reply::status(204, "text/plain", ""), "Protocol"),
    ];
    for (reply, expected) in indeterminate {
        let (outcome, _) = revoke(reply, TokenHint::AccessToken).await;
        let RevokeOutcome::Indeterminate(failure) = outcome else {
            panic!("expected indeterminate for {expected}, got {outcome:?}");
        };
        assert!(format!("{failure:?}").starts_with(expected), "{failure:?}");
    }
    let closed = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/graphql", closed.local_addr().expect("address"));
    drop(closed);
    let outcome = client()
        .revoke(
            &endpoints_at(&url),
            &ConfigSecret::new("token".to_owned()),
            TokenHint::AccessToken,
        )
        .await;
    assert!(matches!(
        outcome,
        RevokeOutcome::Indeterminate(OAuthFailure::Network { .. })
    ));
}

#[test]
fn failures_map_to_exit_statuses_without_showing_secrets() {
    let cases: Vec<(OAuthFailure, u8)> = vec![
        (OAuthFailure::InvalidGrant, 4),
        (OAuthFailure::InvalidClient, 4),
        (OAuthFailure::RateLimited { retry_after: None }, 5),
        (
            OAuthFailure::Server {
                status: StatusCode::BAD_GATEWAY,
            },
            5,
        ),
        (OAuthFailure::Timeout, 5),
        (OAuthFailure::Redirected, 5),
        (
            OAuthFailure::Protocol {
                category: ProtocolCategory::TokenType,
            },
            1,
        ),
    ];
    for (failure, exit) in cases {
        let error = Error::from(failure);
        assert_eq!(error.exit_code(), exit, "{error}");
    }
    let invalid_grant = Error::from(OAuthFailure::InvalidGrant);
    assert_eq!(
        invalid_grant.hint(),
        Some("Run `linear auth login` to authenticate.")
    );
    let invalid_client = Error::from(OAuthFailure::InvalidClient);
    let hint = invalid_client.hint().expect("hint");
    assert!(hint.contains("LINEAR_OAUTH_CLIENT_ID"), "{hint}");
    assert!(hint.contains(REDIRECT_URI), "{hint}");
    assert_eq!(
        Error::from(OAuthFailure::Timeout).to_string(),
        "Linear's OAuth endpoint timed out (requests are given 30 seconds)"
    );
    assert_eq!(
        Error::from(OAuthFailure::Protocol {
            category: ProtocolCategory::Error("unsupported_grant_type".to_owned())
        })
        .to_string(),
        "Linear's OAuth endpoint sent an unusable response: the error unsupported_grant_type"
    );
}
