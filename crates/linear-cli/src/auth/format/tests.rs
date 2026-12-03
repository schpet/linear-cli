use super::*;
use crate::auth::test_support::{grant, grant_hit, hit, keyring_with, manifest, store};

/// The API key `store` holds for `workspace`.
fn key<'a>(store: &'a CredentialStore, workspace: &str) -> Option<&'a str> {
    match store.credential(workspace)? {
        StoredCredential::ApiKey(secret) => Some(secret.expose()),
        StoredCredential::OAuth(_) => None,
    }
}

#[test]
fn inline_file_order_and_metadata_dedup() {
    let inline =
        manifest("\"10\"='k10'\n\"2\"='k2'\n\"01\"='k01'\n\"-1\"='km'\na='ka'\ndefault='a'")
            .expect("inline");
    assert_eq!(inline.format(), CredentialFormat::Inline);
    assert_eq!(inline.workspaces(), ["10", "2", "01", "-1", "a"]);

    let store = store(inline, &[]);
    assert_eq!(store.default(), Some("a"));
    assert_eq!(key(&store, "2"), Some("k2"));
    let meta = manifest("workspaces=['a','a','b']\ndefault='b'").expect("metadata");
    assert_eq!(meta.format(), CredentialFormat::Metadata);
    assert_eq!(meta.workspaces(), ["a", "b"]);
}

#[test]
fn shape_errors_have_fixed_priority_and_no_secret_text() {
    for text in [
        "a='lin_api_fake'\nworkspaces=['a']",
        "workspaces=['a']\na='lin_api_fake'",
    ] {
        let err = manifest(text).expect_err("mixed");
        assert_eq!(err.kind, CredentialFormatErrorKind::MixedFormat);
        assert!(!format!("{err:?} {err}").contains("lin_api_fake"));
    }
    for text in [
        "workspaces='x'",
        "workspaces=[1]",
        "default=1",
        "a=1\nb='key'",
        "a='key'\ndefault=1",
        "workspaces=['a']\n[t]\nx=1",
        "workspaces=['',1]",
        "a='k'\nworkspaces=1\nx=1",
    ] {
        assert_eq!(
            manifest(text).expect_err("wrong type").kind,
            CredentialFormatErrorKind::WrongType
        );
    }
    assert_eq!(
        manifest("\"\"='key'").expect_err("empty inline").kind,
        CredentialFormatErrorKind::EmptyWorkspace
    );
    assert_eq!(
        manifest("workspaces=['']")
            .expect_err("empty metadata")
            .kind,
        CredentialFormatErrorKind::EmptyWorkspace
    );
    let names = |count: usize| {
        (0..count)
            .map(|i| format!("'w{i}'"))
            .collect::<Vec<_>>()
            .join(",")
    };
    assert_eq!(
        manifest(&format!("workspaces=['',{}]", names(256)))
            .expect_err("empty beats cap")
            .kind,
        CredentialFormatErrorKind::EmptyWorkspace
    );
    assert_eq!(
        manifest(&format!("workspaces=[{}]", names(257)))
            .expect_err("cap")
            .kind,
        CredentialFormatErrorKind::TooManyWorkspaces
    );
    assert_eq!(
        manifest(&format!("workspaces=[{}]", names(256)))
            .expect("at cap")
            .workspaces()
            .len(),
        256
    );
}

#[test]
fn default_warning_precedes_lookup_warnings() {
    let manifest = manifest("default='missing'\nworkspaces=['a','b','c']").expect("metadata");
    assert_eq!(manifest.default(), None);
    assert_eq!(
        manifest.warnings(),
        &[CredentialWarning::InvalidDefault {
            workspace: "missing".to_owned()
        }]
    );
    let store = store(
        manifest,
        &[
            (
                "c",
                LookupResult::Failed(LookupFailureCategory::Unavailable),
            ),
            ("a", LookupResult::Hit(ConfigSecret::new(String::new()))),
        ],
    );
    assert_eq!(key(&store, "a"), Some(""));
    assert!(store.credential("b").is_none());
    assert!(store.credential("c").is_none());
    assert_eq!(
        store.take_warnings(),
        &[
            CredentialWarning::InvalidDefault {
                workspace: "missing".to_owned()
            },
            CredentialWarning::LookupMiss {
                workspace: "b".to_owned()
            },
            CredentialWarning::LookupFailed {
                workspace: "c".to_owned(),
                category: LookupFailureCategory::Unavailable
            },
        ]
    );
}

#[test]
fn inline_defaults_are_not_checked_but_metadata_defaults_are() {
    let inline = manifest("a='lin_api_fake'\ndefault='missing'").expect("inline");
    assert_eq!(inline.default(), Some("missing"));
    assert!(inline.warnings().is_empty());
    let only_default = manifest("default='missing'").expect("default only");
    assert_eq!(only_default.workspaces().len(), 0);
    assert_eq!(
        only_default.warnings(),
        &[CredentialWarning::InvalidDefault {
            workspace: "missing".to_owned()
        }]
    );
    let empty_default = manifest("default=''\nworkspaces=['a']").expect("empty default");
    assert_eq!(empty_default.default(), None);
    assert_eq!(
        empty_default.warnings(),
        &[CredentialWarning::InvalidDefault {
            workspace: String::new()
        }]
    );
}

#[test]
fn debug_output_redacts_every_secret() {
    let marker = "lin_api_fake_unique_marker";
    let inline = manifest(&format!("a='{marker}'")).expect("inline");
    assert!(!format!("{inline:?}").contains(marker));
    let store = store(inline, &[]);
    assert!(!format!("{store:?}").contains(marker));
    let reply = LookupResult::Hit(ConfigSecret::new(marker.to_owned()));
    assert!(!format!("{reply:?}").contains(marker));
}

const GRANT_TABLE: &str = "client_id = 'client-1'\nlogin_id = '0123456789abcdef0123456789abcdef'\naccess_token = 'lin_oauth_o'\n\
                           refresh_token = 'lin_oauth_o-refresh'\n\
                           expires_at = '2030-01-01T00:00:00Z'\nscope = ['read', 'write']\n";

#[test]
fn the_oauth_list_names_listed_workspaces_once() {
    let parsed = manifest("workspaces=['a','o','p']\noauth=['p','o','p']").expect("metadata");
    assert_eq!(parsed.format(), CredentialFormat::Metadata);
    let parts = parsed.parts();
    assert_eq!(
        parts.oauth.iter().map(String::as_str).collect::<Vec<_>>(),
        ["o", "p"]
    );
    assert_eq!(parts.kind("a"), Some(CredentialKind::ApiKey));
    assert_eq!(parts.kind("o"), Some(CredentialKind::OAuth));
    assert_eq!(parts.kind("x"), None);
    assert!(
        manifest("oauth=[]")
            .expect("empty list")
            .parts()
            .oauth
            .is_empty()
    );
    for text in [
        "workspaces=['a']\noauth=['b']",
        "oauth=['a']",
        "workspaces=['a']\noauth=['']",
    ] {
        assert_eq!(
            manifest(text).expect_err("not listed").kind,
            CredentialFormatErrorKind::OAuthNotListed,
            "{text}"
        );
    }
    for text in [
        "workspaces=['a']\noauth='a'",
        "workspaces=['a']\noauth=[1]",
        "workspaces=['a']\noauth=true",
        "workspaces=['a']\n[oauth]\nx=1",
    ] {
        assert_eq!(
            manifest(text).expect_err("wrong type").kind,
            CredentialFormatErrorKind::WrongType,
            "{text}"
        );
    }
    assert_eq!(
        manifest("a='k'\noauth=['a']").expect_err("mixed").kind,
        CredentialFormatErrorKind::MixedFormat
    );
}

#[test]
fn a_plaintext_workspace_may_be_named_oauth() {
    // Releases before OAuth wrote a workspace named `oauth` like any other.
    let parsed = manifest("default='oauth'\na='ka'\noauth='lin_api_fake'").expect("inline");
    assert_eq!(parsed.format(), CredentialFormat::Inline);
    assert_eq!(parsed.workspaces(), ["a", "oauth"]);
    assert!(parsed.parts().oauth.is_empty());
    let keys = store(parsed, &[]);
    assert_eq!(key(&keys, "oauth"), Some("lin_api_fake"));
    assert_eq!(keys.kind("oauth"), Some(CredentialKind::ApiKey));
    assert_eq!(keys.default(), Some("oauth"));

    let parsed = manifest(&format!("a='ka'\n[oauth]\n{GRANT_TABLE}")).expect("inline");
    assert_eq!(parsed.format(), CredentialFormat::Inline);
    let grants = store(parsed, &[]);
    assert_eq!(
        grants.credential("oauth"),
        Some(&StoredCredential::OAuth(grant("lin_oauth_o")))
    );
    assert_eq!(grants.kind("oauth"), Some(CredentialKind::OAuth));
}

#[test]
fn plaintext_files_hold_oauth_tables_beside_api_keys() {
    let parsed = manifest(&format!("default='o'\na='ka'\n[o]\n{GRANT_TABLE}")).expect("inline");
    assert_eq!(parsed.format(), CredentialFormat::Inline);
    assert_eq!(parsed.workspaces(), ["a", "o"]);
    let store = store(parsed, &[]);
    assert_eq!(key(&store, "a"), Some("ka"));
    assert_eq!(
        store.credential("o"),
        Some(&StoredCredential::OAuth(grant("lin_oauth_o")))
    );
    assert_eq!(store.kind("o"), Some(CredentialKind::OAuth));
    assert_eq!(store.default(), Some("o"));
    assert!(store.take_warnings().is_empty());

    for text in [
        // Tables are OAuth grants, which a keyring-layout file never holds.
        format!("workspaces=['o']\n[o]\n{GRANT_TABLE}"),
        format!("oauth=[]\n[o]\n{GRANT_TABLE}"),
        "a=['k']".to_owned(),
        "a=true".to_owned(),
        "a=2026-12-02T00:00:00Z".to_owned(),
    ] {
        assert_eq!(
            manifest(&text).expect_err("wrong type").kind,
            CredentialFormatErrorKind::WrongType,
            "{text}"
        );
    }
    for text in [
        "[o]\nx=1".to_owned(),
        format!("[o]\n{GRANT_TABLE}extra = 1\n"),
        format!(
            "[o]\n{}",
            GRANT_TABLE.replace("'lin_oauth_o'", "'two words'")
        ),
        format!(
            "a = {{ {} }}",
            GRANT_TABLE
                .trim()
                .replace('\n', ", ")
                .replace("2030", "x030")
        ),
    ] {
        assert_eq!(
            manifest(&text).expect_err("invalid grant").kind,
            CredentialFormatErrorKind::InvalidOAuthGrant,
            "{text}"
        );
    }
    assert_eq!(
        manifest("\"\"='k'\n[o]\nx=1")
            .expect_err("empty name first")
            .kind,
        CredentialFormatErrorKind::EmptyWorkspace
    );
}

#[test]
fn keyring_entries_are_read_from_the_slot_the_file_names() {
    let parsed = manifest("workspaces=['a','o','bad']\noauth=['o','bad']").expect("metadata");
    let store = CredentialStore::new(
        parsed,
        keyring_with(&[
            (Slot::ApiKey, "a", hit("ka")),
            (Slot::OAuth, "a", grant_hit(&grant("unused"))),
            (Slot::ApiKey, "o", hit("stale-key")),
            (Slot::OAuth, "o", grant_hit(&grant("lin_oauth_o"))),
            (Slot::OAuth, "bad", hit("lin_api_not_a_grant")),
        ]),
    );
    assert_eq!(key(&store, "a"), Some("ka"));
    assert_eq!(
        store.credential("o"),
        Some(&StoredCredential::OAuth(grant("lin_oauth_o")))
    );
    assert!(store.credential("bad").is_none());
    assert!(store.credential("bad").is_none());
    assert_eq!(
        store.take_warnings(),
        [CredentialWarning::CorruptOAuth {
            workspace: "bad".to_owned()
        }]
    );
    let parts = store.file_parts();
    assert_eq!(parts.format, CredentialFormat::Metadata);
    assert!(parts.oauth.contains("o") && parts.oauth.contains("bad"));
    assert!(parts.inline.is_empty());
}

#[test]
fn reading_a_slot_classifies_what_it_found() {
    let keyring = keyring_with(&[
        (Slot::OAuth, "o", grant_hit(&grant("lin_oauth_o"))),
        (Slot::OAuth, "bad", hit("%%%")),
        (
            Slot::OAuth,
            "down",
            LookupResult::Failed(LookupFailureCategory::Unavailable),
        ),
    ]);
    let read = |workspace| SlotRead::read(keyring.as_ref(), CredentialKind::OAuth, workspace);
    assert!(matches!(
        read("o"),
        SlotRead::Hit(StoredCredential::OAuth(found)) if found == grant("lin_oauth_o")
    ));
    assert!(read("o").warning("o").is_none());
    assert_eq!(
        read("bad").warning("bad"),
        Some(CredentialWarning::CorruptOAuth {
            workspace: "bad".to_owned()
        })
    );
    assert_eq!(
        read("down").warning("down"),
        Some(CredentialWarning::LookupFailed {
            workspace: "down".to_owned(),
            category: LookupFailureCategory::Unavailable
        })
    );
    assert_eq!(
        read("none").warning("none"),
        Some(CredentialWarning::LookupMiss {
            workspace: "none".to_owned()
        })
    );
    assert!(read("none").into_credential().is_none());
}

#[test]
fn debug_output_redacts_oauth_tokens() {
    let inline = manifest(&format!("[o]\n{GRANT_TABLE}")).expect("inline");
    assert!(!format!("{inline:?}").contains("lin_oauth_o"));
    let store = store(inline, &[]);
    assert!(!format!("{store:?} {:?}", store.file_parts()).contains("lin_oauth_o"));
}
