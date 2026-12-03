use super::*;

fn secret(value: &str) -> ConfigSecret {
    ConfigSecret::new(value.to_owned())
}

fn time(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .expect("valid time")
        .with_timezone(&Utc)
}

fn grant(access: &str, refresh: &str, scope: &[&str]) -> Result<OAuthGrant, InvalidGrant> {
    OAuthGrant::new(
        ClientId::new("client-1").expect("client id"),
        crate::auth::test_support::login_id(),
        secret(access),
        secret(refresh),
        time("2026-12-02T21:58:00Z"),
        scope.iter().map(|name| (*name).to_owned()).collect(),
    )
}

fn sample() -> OAuthGrant {
    grant("lin_oauth_access", "lin_refresh", &["read", "write"]).expect("grant")
}

fn invalid(field: Field, problem: Problem) -> InvalidGrant {
    InvalidGrant::Value(InvalidValue { field, problem })
}

#[test]
fn client_ids_are_short_visible_ascii() {
    assert_eq!(
        ClientId::new("5d64302bcae7821bc4bd1e8f1b07e8ec")
            .expect("valid")
            .as_str(),
        "5d64302bcae7821bc4bd1e8f1b07e8ec"
    );
    assert!(ClientId::new("x".repeat(128)).is_ok());
    for (value, problem) in [
        (String::new(), Problem::Empty),
        ("x".repeat(129), Problem::TooLong),
        ("with space".to_owned(), Problem::Character),
        ("tab\t".to_owned(), Problem::Character),
        ("中".to_owned(), Problem::Character),
    ] {
        assert_eq!(
            value.parse::<ClientId>(),
            Err(InvalidValue {
                field: Field::ClientId,
                problem
            }),
            "{value:?}"
        );
    }
    assert_eq!(
        ClientId::new("").expect_err("empty").to_string(),
        "the client id is empty"
    );
}

#[test]
fn tokens_and_scopes_are_checked() {
    let long = "t".repeat(256);
    assert!(grant(&long, &long, &["read"]).is_ok());
    let too_long = "t".repeat(257);
    for (access, refresh, expected) in [
        ("", "r", invalid(Field::AccessToken, Problem::Empty)),
        ("a b", "r", invalid(Field::AccessToken, Problem::Character)),
        ("a\n", "r", invalid(Field::AccessToken, Problem::Character)),
        (
            too_long.as_str(),
            "r",
            invalid(Field::AccessToken, Problem::TooLong),
        ),
        ("a", "", invalid(Field::RefreshToken, Problem::Empty)),
        ("a", "é", invalid(Field::RefreshToken, Problem::Character)),
        (
            "a",
            too_long.as_str(),
            invalid(Field::RefreshToken, Problem::TooLong),
        ),
    ] {
        assert_eq!(grant(access, refresh, &[]), Err(expected));
    }
    assert_eq!(
        grant("a", "r", &["read", ""]),
        Err(invalid(Field::Scope, Problem::Empty))
    );
    assert_eq!(
        grant("a", "r", &["re ad"]),
        Err(invalid(Field::Scope, Problem::Character))
    );
    let many: Vec<String> = (0..33).map(|i| format!("s{i}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(grant("a", "r", &many), Err(InvalidGrant::TooManyScopes));
    assert!(grant("a", "r", many.get(..32).expect("32 scopes")).is_ok());
}

#[test]
fn the_expiry_is_kept_to_the_second_within_four_digit_years() {
    let precise = time("2026-12-02T21:58:00.987654Z");
    let grant = OAuthGrant::new(
        ClientId::new("c").expect("client id"),
        crate::auth::test_support::login_id(),
        secret("a"),
        secret("r"),
        precise,
        Vec::new(),
    )
    .expect("grant");
    assert_eq!(grant.expires_at(), time("2026-12-02T21:58:00Z"));
    let far = DateTime::<Utc>::MAX_UTC;
    assert_eq!(
        OAuthGrant::new(
            ClientId::new("c").expect("client id"),
            crate::auth::test_support::login_id(),
            secret("a"),
            secret("r"),
            far,
            Vec::new()
        ),
        Err(InvalidGrant::ExpiresAt)
    );
}

#[test]
fn freshness_needs_the_margin_left_before_expiry() {
    let grant = sample();
    let margin = TimeDelta::minutes(5);
    assert!(grant.is_fresh(time("2026-12-02T21:52:59Z"), margin));
    assert!(!grant.is_fresh(time("2026-12-02T21:53:00Z"), margin));
    assert!(!grant.is_fresh(time("2026-12-02T22:00:00Z"), margin));
    assert!(!grant.is_fresh(DateTime::<Utc>::MAX_UTC, margin));
}

#[test]
fn the_keyring_value_is_base64url_of_versioned_compact_json() {
    let grant = sample();
    let value = grant.to_keyring_value().expect("encode");
    let json = URL_SAFE_NO_PAD.decode(value.expose()).expect("base64url");
    assert_eq!(
        String::from_utf8(json).expect("utf-8"),
        r#"{"v":1,"client_id":"client-1","login_id":"0123456789abcdef0123456789abcdef","access_token":"lin_oauth_access","refresh_token":"lin_refresh","expires_at":"2026-12-02T21:58:00Z","scope":["read","write"]}"#
    );
    assert_eq!(
        OAuthGrant::from_keyring_value(value.expose()).expect("decode"),
        grant
    );
    let api_key = StoredCredential::ApiKey(secret("lin_api_x"));
    assert_eq!(
        api_key.to_keyring_value().expect("api key").expose(),
        "lin_api_x"
    );
}

#[test]
fn the_largest_grant_fits_the_keyring_in_the_security_tool_alphabet() {
    // The longest tokens and client id, in characters JSON does not escape,
    // with every scope Linear documents.
    let token: String = ('!'..='~')
        .filter(|c| !matches!(c, '"' | '\\'))
        .cycle()
        .take(256)
        .collect();
    let grant = OAuthGrant::new(
        ClientId::new("c".repeat(128)).expect("client id"),
        crate::auth::test_support::login_id(),
        ConfigSecret::new(token.clone()),
        ConfigSecret::new(token),
        time("9999-12-31T23:59:59Z"),
        [
            "read",
            "write",
            "issues:create",
            "comments:create",
            "timeSchedule:write",
            "admin",
        ]
        .map(str::to_owned)
        .to_vec(),
    )
    .expect("grant");
    let value = grant.to_keyring_value().expect("fits");
    assert!(
        value.expose().len() <= MAX_KEYRING_VALUE_LEN,
        "{} chars",
        value.expose().len()
    );
    assert!(
        value
            .expose()
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')),
        "{}",
        value.expose()
    );
    assert_eq!(
        OAuthGrant::from_keyring_value(value.expose()).expect("decode"),
        grant
    );
}

#[test]
fn a_grant_too_large_for_the_keyring_is_refused_when_encoded() {
    // Quotes double in JSON, pushing valid tokens past the limit.
    let quotes = "\"".repeat(256);
    let grant = grant(&quotes, &quotes, &[]).expect("valid grant");
    assert_eq!(grant.to_keyring_value(), Err(InvalidGrant::TooLarge));
}

#[test]
fn keyring_values_are_read_strictly() {
    let encode = |json: &str| URL_SAFE_NO_PAD.encode(json);
    let fields = r#""client_id":"c","login_id":"0123456789abcdef0123456789abcdef","access_token":"a","refresh_token":"r","expires_at":"2026-12-02T21:58:00Z","scope":[]"#;
    assert!(OAuthGrant::from_keyring_value(&encode(&format!(r#"{{"v":1,{fields}}}"#))).is_ok());
    for (value, expected) in [
        (
            encode(&format!(r#"{{"v":2,{fields}}}"#)),
            InvalidGrant::Version,
        ),
        (
            encode(&format!(r#"{{"v":1,{fields},"extra":1}}"#)),
            InvalidGrant::Shape,
        ),
        (
            encode(r#"{"v":1,"client_id":"c","access_token":"a","refresh_token":"r","scope":[]}"#),
            InvalidGrant::Shape,
        ),
        // Every grant names its login.
        (
            encode(
                &format!(r#"{{"v":1,{fields}}}"#)
                    .replace(r#""login_id":"0123456789abcdef0123456789abcdef","#, ""),
            ),
            InvalidGrant::Shape,
        ),
        (
            encode(&format!(r#"{{"v":"1",{fields}}}"#)),
            InvalidGrant::Shape,
        ),
        (
            encode(&format!(r#"{{"v":1,{fields}}}"#).replace("\"a\"", "\"a b\"")),
            invalid(Field::AccessToken, Problem::Character),
        ),
        (
            encode(&format!(r#"{{"v":1,{fields}}}"#).replace("2026-12-02T21:58:00Z", "tomorrow")),
            InvalidGrant::ExpiresAt,
        ),
        (
            format!("{}=", encode(&format!(r#"{{"v":1,{fields}}}"#))),
            InvalidGrant::Shape,
        ),
        ("lin_api_not_a_grant".to_owned(), InvalidGrant::Shape),
        (String::new(), InvalidGrant::Shape),
    ] {
        assert_eq!(
            OAuthGrant::from_keyring_value(&value),
            Err(expected),
            "{value}"
        );
    }
}

#[test]
fn plaintext_tables_round_trip_and_are_read_strictly() {
    let grant = sample();
    let table = grant.to_table();
    assert_eq!(
        toml::to_string(&table).expect("toml"),
        "client_id = \"client-1\"\nlogin_id = \"0123456789abcdef0123456789abcdef\"\n\
         access_token = \"lin_oauth_access\"\n\
         refresh_token = \"lin_refresh\"\nexpires_at = \"2026-12-02T21:58:00Z\"\n\
         scope = [\"read\", \"write\"]\n"
    );
    assert_eq!(OAuthGrant::from_table(table).expect("read back"), grant);

    let parse = |text: &str| {
        let table: toml::Table = toml::from_str(text).expect("toml");
        OAuthGrant::from_table(table)
    };
    let valid = "client_id = 'c'\nlogin_id = '0123456789abcdef0123456789abcdef'\n\
                 access_token = 'a'\nrefresh_token = 'r'\n\
                 expires_at = '2026-12-02T21:58:00+02:00'\nscope = []\n";
    assert_eq!(
        parse(valid).expect("valid").expires_at(),
        time("2026-12-02T19:58:00Z")
    );
    for (text, expected) in [
        (format!("{valid}extra = 1\n"), InvalidGrant::Shape),
        (
            valid.replace("login_id = '0123456789abcdef0123456789abcdef'\n", ""),
            InvalidGrant::Shape,
        ),
        (valid.replace("scope = []\n", ""), InvalidGrant::Shape),
        (
            valid.replace("scope = []", "scope = 'read'"),
            InvalidGrant::Shape,
        ),
        (
            valid.replace("'2026-12-02T21:58:00+02:00'", "2026-12-02T21:58:00Z"),
            InvalidGrant::Shape,
        ),
        (
            valid.replace("'2026-12-02T21:58:00+02:00'", "'2026-12-02'"),
            InvalidGrant::ExpiresAt,
        ),
        (
            valid.replace("client_id = 'c'", "client_id = ''"),
            invalid(Field::ClientId, Problem::Empty),
        ),
        (
            valid.replace("refresh_token = 'r'", "refresh_token = 1"),
            InvalidGrant::Shape,
        ),
    ] {
        assert_eq!(parse(&text), Err(expected), "{text}");
    }
}

#[test]
fn debug_output_never_shows_a_token() {
    let grant = grant("lin_oauth_unique_access", "lin_unique_refresh", &[]).expect("grant");
    let shown = format!("{grant:?} {:?}", StoredCredential::OAuth(grant.clone()));
    assert!(!shown.contains("unique"), "{shown}");
    assert!(shown.contains("client-1"), "{shown}");
}

#[test]
fn login_ids_are_random_lowercase_hex_and_read_strictly() {
    let first = LoginId::generate().expect("random bytes");
    let second = LoginId::generate().expect("random bytes");
    assert_ne!(first, second);
    for id in [&first, &second] {
        assert_eq!(LoginId::parse(id.as_str().to_owned()).as_ref(), Ok(id));
    }
    let valid = "0123456789abcdef0123456789abcdef";
    for bad in [
        String::new(),
        valid.to_uppercase(),
        valid.chars().skip(1).collect(),
        format!("{valid}0"),
        valid.replace('0', "g"),
        valid.replace('0', " "),
    ] {
        assert_eq!(
            LoginId::parse(bad.clone()),
            Err(InvalidGrant::LoginId),
            "{bad}"
        );
    }
}
