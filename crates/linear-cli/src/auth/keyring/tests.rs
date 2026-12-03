//! A round trip through the real system keyring. Ignored by default because
//! it needs an unlocked keyring; CI runs it with `--ignored`.

use chrono::{DateTime, Utc};

use super::{LookupResult, Slot, native};
use crate::auth::credential::{ClientId, MAX_CLIENT_ID_LEN, MAX_TOKEN_LEN, OAuthGrant};
use crate::config::{ChildEnvOverlay, ConfigSecret};

/// The largest grant the OAuth slot must hold: the longest tokens (in
/// characters JSON does not escape, different for each token) and client
/// id, the latest expiry and every scope Linear documents.
fn largest_grant() -> OAuthGrant {
    let token = |skip: usize| -> String {
        ('!'..='~')
            .filter(|c| !matches!(c, '"' | '\\'))
            .cycle()
            .skip(skip)
            .take(MAX_TOKEN_LEN)
            .collect()
    };
    OAuthGrant::new(
        ClientId::new("c".repeat(MAX_CLIENT_ID_LEN)).expect("client id"),
        crate::auth::test_support::login_id(),
        ConfigSecret::new(token(0)),
        ConfigSecret::new(token(1)),
        DateTime::parse_from_rfc3339("9999-12-31T23:59:59Z")
            .expect("time")
            .with_timezone(&Utc),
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
    .expect("grant")
}

#[test]
#[ignore = "uses the system keyring"]
fn system_keyring_round_trip() {
    let keyring = native(&ChildEnvOverlay::empty());
    let workspace = format!("linear-cli-integration-test-{}", std::process::id());
    assert!(keyring.available(), "no system keyring is available");
    for slot in [Slot::ApiKey, Slot::OAuth] {
        assert!(matches!(keyring.get(slot, &workspace), LookupResult::Miss));
    }

    keyring
        .set(
            Slot::ApiKey,
            &workspace,
            &ConfigSecret::new("lin_api_test_secret".to_owned()),
        )
        .expect("store the key");
    let grant = largest_grant();
    let encoded = grant.to_keyring_value().expect("the grant encodes");
    keyring
        .set(Slot::OAuth, &workspace, &encoded)
        .expect("store the grant");
    let stored = [Slot::ApiKey, Slot::OAuth].map(|slot| keyring.get(slot, &workspace));
    keyring
        .delete(Slot::ApiKey, &workspace)
        .expect("delete the key");
    let oauth_kept = keyring.get(Slot::OAuth, &workspace);
    keyring
        .delete(Slot::OAuth, &workspace)
        .expect("delete the grant");

    match stored {
        [LookupResult::Hit(key), LookupResult::Hit(stored)] => {
            assert_eq!(key.expose(), "lin_api_test_secret");
            assert_eq!(stored.expose(), encoded.expose(), "byte for byte");
            assert_eq!(
                OAuthGrant::from_keyring_value(stored.expose()).expect("decodes"),
                grant
            );
        }
        other => panic!("expected both stored values, got {other:?}"),
    }
    assert!(matches!(oauth_kept, LookupResult::Hit(_)));
    for slot in [Slot::ApiKey, Slot::OAuth] {
        assert!(matches!(keyring.get(slot, &workspace), LookupResult::Miss));
    }
}
