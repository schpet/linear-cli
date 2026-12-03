use std::path::PathBuf;

use super::*;
use crate::client::EndpointUrl;

fn resolved(url: &str, source: EndpointSource) -> ResolvedEndpoint {
    ResolvedEndpoint::new(EndpointUrl::parse(url).expect("endpoint"), source)
}

fn project_env() -> EndpointSource {
    EndpointSource::ProjectEnv {
        path: PathBuf::from("/work/.env"),
    }
}

#[test]
fn the_built_in_client_id_is_valid_and_the_environment_overrides_it() {
    let builtin = client_id(None).expect("a built-in id ships");
    assert_eq!(builtin.as_str(), "5d64302bcae7821bc4bd1e8f1b07e8ec");
    let custom = ClientId::new("my-own-app").expect("client id");
    assert_eq!(client_id(Some(&custom)), Some(custom));
}

#[test]
fn the_authorize_url_carries_every_parameter() {
    let client_id = ClientId::new("abc123").expect("client id");
    let state = pkce::State::from_text("the-state");
    let challenge = pkce::Verifier::from_text("v").challenge();
    let url = authorize_url(&client_id, &state, &challenge);
    assert_eq!(
        url.as_str().split('?').next(),
        Some("https://linear.app/oauth/authorize")
    );
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    let expected = [
        ("client_id", "abc123"),
        ("redirect_uri", "http://127.0.0.1:47653/oauth/callback"),
        ("response_type", "code"),
        ("scope", "read,write"),
        ("actor", "user"),
        ("prompt", "consent"),
        ("state", "the-state"),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(pairs, expected);
    // The redirect URI is percent-encoded, not passed raw.
    assert!(
        url.as_str()
            .contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A47653%2Foauth%2Fcallback")
    );
}

#[test]
fn the_callback_constants_agree() {
    assert_eq!(
        REDIRECT_URI,
        format!("http://{CALLBACK_ADDR}{CALLBACK_PATH}")
    );
    assert_eq!(CALLBACK_ADDR.port(), CALLBACK_PORT);
}

#[test]
fn the_default_endpoint_uses_linear_s_token_endpoints() {
    let default = resolved("https://api.linear.app/graphql", EndpointSource::Default);
    let urls = endpoints(&default).expect("allowed");
    assert_eq!(urls.token().as_str(), "https://api.linear.app/oauth/token");
    assert_eq!(
        urls.revoke().as_str(),
        "https://api.linear.app/oauth/revoke"
    );
    // Naming Linear's own endpoint in the environment is the same thing.
    let named = resolved("https://api.linear.app/graphql", EndpointSource::Env);
    assert_eq!(endpoints(&named).expect("allowed"), urls);
}

#[test]
fn a_loopback_endpoint_from_the_process_environment_keeps_its_origin() {
    for (endpoint, origin) in [
        ("http://127.0.0.1:4321/graphql?x=1", "http://127.0.0.1:4321"),
        (
            "https://localhost:8443/api/graphql",
            "https://localhost:8443",
        ),
        ("http://[::1]:9000/graphql", "http://[::1]:9000"),
        ("http://127.1:9000/graphql", "http://127.0.0.1:9000"),
        ("http://LOCALHOST/graphql", "http://localhost"),
    ] {
        let endpoint = resolved(endpoint, EndpointSource::Env);
        let urls = endpoints(&endpoint).expect("loopback allowed");
        assert_eq!(urls.token().as_str(), format!("{origin}/oauth/token"));
        assert_eq!(urls.revoke().as_str(), format!("{origin}/oauth/revoke"));
    }
}

#[test]
fn other_endpoints_are_refused_naming_the_source_and_host() {
    let cases = [
        (
            resolved("http://127.0.0.1:4321/graphql", project_env()),
            "OAuth logins are not sent to http://127.0.0.1:4321 (LINEAR_GRAPHQL_ENDPOINT from the .env file /work/.env)",
        ),
        (
            resolved("https://api.linear.app/graphql", project_env()),
            "OAuth logins are not sent to https://api.linear.app (LINEAR_GRAPHQL_ENDPOINT from the .env file /work/.env)",
        ),
        (
            resolved("https://proxy.example.com/graphql", EndpointSource::Env),
            "OAuth logins are not sent to https://proxy.example.com (LINEAR_GRAPHQL_ENDPOINT from the process environment)",
        ),
        (
            resolved("http://api.linear.app/graphql", EndpointSource::Env),
            "OAuth logins are not sent to http://api.linear.app (LINEAR_GRAPHQL_ENDPOINT from the process environment)",
        ),
        (
            resolved("https://api.linear.app:8443/graphql", EndpointSource::Env),
            "OAuth logins are not sent to https://api.linear.app:8443 (LINEAR_GRAPHQL_ENDPOINT from the process environment)",
        ),
        (
            resolved("http://127.0.0.2/graphql", EndpointSource::Env),
            "OAuth logins are not sent to http://127.0.0.2 (LINEAR_GRAPHQL_ENDPOINT from the process environment)",
        ),
        (
            resolved("http://localhost.example.com/graphql", EndpointSource::Env),
            "OAuth logins are not sent to http://localhost.example.com (LINEAR_GRAPHQL_ENDPOINT from the process environment)",
        ),
    ];
    for (endpoint, message) in cases {
        let error = endpoints(&endpoint).expect_err("refused");
        assert_eq!(error.to_string(), message);
        assert_eq!(error.exit_code(), 2);
        let hint = error.hint().expect("hint");
        assert!(hint.contains("Unset LINEAR_GRAPHQL_ENDPOINT"), "{hint}");
        assert!(hint.contains("API key"), "{hint}");
    }
}

#[test]
fn only_a_loopback_origin_is_reached_without_a_proxy() {
    let direct = |url: &str, source: EndpointSource| {
        endpoints(&resolved(url, source))
            .expect("allowed")
            .client_config(ClientConfig::default())
            .direct
    };
    assert!(!direct(
        "https://api.linear.app/graphql",
        EndpointSource::Default
    ));
    assert!(!direct(
        "https://api.linear.app/graphql",
        EndpointSource::Env
    ));
    for loopback in [
        "http://127.0.0.1:8080/graphql",
        "https://localhost/graphql",
        "http://[::1]:9/graphql",
    ] {
        assert!(direct(loopback, EndpointSource::Env), "{loopback}");
    }
}
