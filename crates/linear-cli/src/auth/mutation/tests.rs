//! Adding, removing and migrating stored credentials, and the files written.
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use super::*;
use crate::auth::keyring::LookupResult;
use crate::auth::test_support::grant;
use crate::config::ConfigSecret;

/// A credentials file in a fresh temporary directory.
struct File {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

impl File {
    fn new(contents: Option<&str>) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("linear").join("credentials.toml");
        if let Some(contents) = contents {
            std::fs::create_dir_all(path.parent().expect("parent")).expect("create dir");
            std::fs::write(&path, contents).expect("write credentials");
        }
        Self { _dir: dir, path }
    }

    fn read(&self) -> String {
        std::fs::read_to_string(&self.path).expect("read credentials")
    }

    fn write(&self, contents: &str) {
        std::fs::write(&self.path, contents).expect("write credentials");
    }

    fn parts(&self) -> FileParts {
        file::read_parts(&self.path).expect("valid credentials")
    }

    fn credentials<'k>(&self, keyring: &'k FakeKeyring) -> Credentials<'k> {
        Credentials::new(&self.path, keyring)
    }
}

fn secret(value: &str) -> ConfigSecret {
    ConfigSecret::new(value.to_owned())
}

fn api_key(value: &str) -> StoredCredential {
    StoredCredential::ApiKey(secret(value))
}

fn oauth(access: &str) -> StoredCredential {
    StoredCredential::OAuth(grant(access))
}

/// The keyring entry name a [`FakeKeyring`] logs: the workspace for an API
/// key, `oauth <workspace>` for a grant.
fn entry_name(slot: Slot, workspace: &str) -> String {
    match slot {
        Slot::ApiKey => workspace.to_owned(),
        Slot::OAuth => format!("oauth {workspace}"),
    }
}

/// A `RefCell`-like cell that is `Sync`, as keyrings must be.
#[derive(Default)]
struct RefCell<T>(Mutex<T>);

impl<T> RefCell<T> {
    fn borrow(&self) -> MutexGuard<'_, T> {
        self.0.lock().expect("fake keyring lock")
    }

    fn borrow_mut(&self) -> MutexGuard<'_, T> {
        self.borrow()
    }

    fn replace(&self, value: T) -> T {
        std::mem::replace(&mut *self.borrow(), value)
    }
}

/// A keyring that records stores and deletes (as `store <entry>` and
/// `delete <entry>`), fails the calls listed in `fail`, and with `watch` set
/// records that file's contents at each call.
#[derive(Default)]
struct FakeKeyring {
    calls: RefCell<Vec<String>>,
    entries: RefCell<BTreeMap<String, String>>,
    fail: Vec<&'static str>,
    watch: Option<PathBuf>,
    seen: RefCell<Vec<String>>,
}

impl FakeKeyring {
    fn with(entries: &[(&str, &str)]) -> Self {
        let keyring = Self::default();
        keyring.entries.replace(
            entries
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        );
        keyring
    }

    fn entry(&self, name: &str) -> Option<String> {
        self.entries.borrow().get(name).cloned()
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }

    fn call(&self, call: String) -> Result<()> {
        if let Some(path) = &self.watch {
            self.seen
                .borrow_mut()
                .push(std::fs::read_to_string(path).unwrap_or_default());
        }
        let refused = self.fail.iter().any(|fail| *fail == call);
        self.calls.borrow_mut().push(call);
        if refused {
            return Err(Error::new("keyring refused"));
        }
        Ok(())
    }
}

impl Keyring for FakeKeyring {
    fn get(&self, slot: Slot, workspace: &str) -> LookupResult {
        match self.entries.borrow().get(&entry_name(slot, workspace)) {
            Some(value) => LookupResult::Hit(secret(value)),
            None => LookupResult::Miss,
        }
    }
    fn set(&self, slot: Slot, workspace: &str, secret: &ConfigSecret) -> Result<()> {
        let name = entry_name(slot, workspace);
        self.call(format!("store {name}"))?;
        self.entries
            .borrow_mut()
            .insert(name, secret.expose().to_owned());
        Ok(())
    }
    fn delete(&self, slot: Slot, workspace: &str) -> Result<()> {
        let name = entry_name(slot, workspace);
        self.call(format!("delete {name}"))?;
        self.entries.borrow_mut().remove(&name);
        Ok(())
    }
}

/// Adds `credential` the way `auth login` does: the storage is decided on
/// the file first, then checked again by the add.
fn add(
    file: &File,
    keyring: &FakeKeyring,
    workspace: &str,
    credential: StoredCredential,
    plaintext: bool,
) -> Result<Added, AddError> {
    let expected =
        storage(&file.parts(), None, credential.kind(), plaintext).map_err(|error| AddError {
            error,
            installed: Installed::No,
        })?;
    file.credentials(keyring)
        .add(workspace, credential, plaintext, expected)
}

fn encoded(credential: &StoredCredential) -> String {
    credential
        .to_keyring_value()
        .expect("encodes")
        .expose()
        .to_owned()
}

const INLINE: &str = "default = \"beta\"\nacme = \"key-acme\"\nbeta = \"key-beta\"\n";
const KEYRING: &str = "default = \"beta\"\nworkspaces = [\"acme\", \"beta\"]\n";
/// `beta` holds an OAuth grant.
const KEYRING_OAUTH: &str =
    "default = \"acme\"\nworkspaces = [\"acme\", \"beta\"]\noauth = [\"beta\"]\n";
/// `beta`'s grant as a plaintext table.
const GRANT_TABLE: &str = "[beta]\nclient_id = \"client-1\"\nlogin_id = \"0123456789abcdef0123456789abcdef\"\naccess_token = \"lin_oauth_b\"\n\
     refresh_token = \"lin_oauth_b-refresh\"\nexpires_at = \"2030-01-01T00:00:00Z\"\n\
     scope = [\"read\", \"write\"]\n";

#[test]
fn first_login_stores_the_key_in_the_keyring_and_lists_the_workspace() {
    let file = File::new(None);
    let keyring = FakeKeyring::default();
    let added = add(&file, &keyring, "acme", api_key("key-acme"), false).expect("should succeed");
    assert!(!added.existed);
    assert_eq!(added.storage, Storage::Keyring);
    assert_eq!(added.workspaces, ["acme"]);
    assert_eq!(file.read(), "default = \"acme\"\nworkspaces = [\"acme\"]\n");
    assert_eq!(keyring.entry("acme").as_deref(), Some("key-acme"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file.path)
            .expect("should succeed")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn plaintext_files_stay_plaintext_and_are_sorted_with_quoted_names() {
    let file = File::new(Some("z = \"key-z\"\n"));
    let keyring = FakeKeyring::default();
    assert_eq!(
        storage(&file.parts(), None, CredentialKind::ApiKey, false).expect("storage"),
        Storage::MatchingPlaintext
    );
    for (name, key) in [("10", "key-10"), ("2", "key-2"), ("中", "key-unicode")] {
        add(&file, &keyring, name, api_key(key), false).expect("should succeed");
    }
    assert_eq!(
        file.read(),
        "10 = \"key-10\"\n2 = \"key-2\"\nz = \"key-z\"\n\"中\" = \"key-unicode\"\n"
    );
    assert!(keyring.calls().is_empty());
    // A workspace named `oauth` may be (see
    // `a_plaintext_workspace_named_oauth_survives_rewrites`).
    for reserved in ["default", "workspaces"] {
        let error = add(&file, &keyring, reserved, api_key("key"), false).expect_err("reserved");
        assert!(
            error.error.to_string().contains("cannot be stored"),
            "{}",
            error.error
        );
        assert_eq!(error.installed, Installed::No);
        assert_eq!(error.error.exit_code(), 2);
    }
}

/// A reserved name is refused before anything is asked or sent whenever
/// the login would land in a plaintext file, and allowed in the keyring.
#[test]
fn reserved_names_are_refused_up_front_only_for_plaintext_files() {
    let plaintext = File::new(Some(INLINE)).parts();
    let keyring = File::new(Some(KEYRING)).parts();
    for name in ["default", "workspaces"] {
        let cases = [
            (
                &plaintext,
                CredentialKind::ApiKey,
                false,
                "linear auth migrate",
            ),
            (
                &plaintext,
                CredentialKind::ApiKey,
                true,
                "without --plaintext",
            ),
            (
                &plaintext,
                CredentialKind::OAuth,
                true,
                "without --plaintext",
            ),
            (
                &keyring,
                CredentialKind::ApiKey,
                true,
                "without --plaintext",
            ),
            (&keyring, CredentialKind::OAuth, true, "without --plaintext"),
        ];
        for (parts, kind, flag, hint) in cases {
            let error = storage(parts, Some(name), kind, flag).expect_err("reserved");
            assert_eq!(error.exit_code(), 2, "{error}");
            assert_eq!(
                error.to_string(),
                format!(
                    "A workspace named \"{name}\" cannot be stored in a plaintext credentials file"
                )
            );
            assert!(
                error.hint().is_some_and(|text| text.contains(hint)),
                "{error:?}"
            );
        }
        for kind in [CredentialKind::ApiKey, CredentialKind::OAuth] {
            assert_eq!(
                storage(&keyring, Some(name), kind, false).expect("keyring"),
                Storage::Keyring
            );
        }
    }
}

/// Converting to plaintext writes every listed workspace there, so one
/// with a reserved name stops it before anything is asked or sent.
#[test]
fn a_conversion_to_plaintext_checks_every_listed_name() {
    for name in ["default", "workspaces"] {
        let parts = File::new(Some(&format!(
            "default = \"acme\"\nworkspaces = [\"acme\", \"{name}\"]\n"
        )))
        .parts();
        for (kind, workspace) in [
            (CredentialKind::ApiKey, None),
            (CredentialKind::ApiKey, Some("beta")),
            (CredentialKind::OAuth, Some("")),
        ] {
            let error = storage(&parts, workspace, kind, true).expect_err("reserved");
            assert_eq!(error.exit_code(), 2, "{error}");
            assert_eq!(
                error.to_string(),
                format!(
                    "Your logins include a workspace named \"{name}\", which cannot be stored \
                     in a plaintext credentials file"
                )
            );
            assert_eq!(
                error.hint(),
                Some(
                    format!("Log in without --plaintext, or log out of \"{name}\" first.").as_str()
                )
            );
            assert_eq!(
                storage(&parts, workspace, kind, false).expect("keyring"),
                Storage::Keyring
            );
        }
    }
}

/// Two OAuth logins in the keyring make a conversion impossible for any
/// workspace, so it is refused before the workspace is known; one leaves
/// it possible (for that workspace) until it is.
#[test]
fn an_impossible_conversion_is_refused_before_the_workspace_is_known() {
    let two = File::new(Some(
        "workspaces = [\"a\", \"b\", \"c\"]\noauth = [\"a\", \"b\"]\n",
    ))
    .parts();
    let error = storage(&two, None, CredentialKind::ApiKey, true).expect_err("impossible");
    assert_eq!(error.exit_code(), 2);
    assert_eq!(
        error.to_string(),
        "Would write another workspace's OAuth login to a plaintext file"
    );
    assert_eq!(
        storage(&two, None, CredentialKind::ApiKey, false).expect("keyring"),
        Storage::Keyring
    );
    let one = File::new(Some("workspaces = [\"a\", \"c\"]\noauth = [\"a\"]\n")).parts();
    assert_eq!(
        storage(&one, None, CredentialKind::ApiKey, true).expect("possible for a"),
        Storage::Plaintext
    );
    assert!(storage(&one, Some("c"), CredentialKind::ApiKey, true).is_err());
}

#[test]
fn written_files_read_back_the_same() {
    for contents in [INLINE, KEYRING, KEYRING_OAUTH] {
        let file = File::new(Some(contents));
        let keyring = FakeKeyring::default();
        file.credentials(&keyring)
            .set_default("acme")
            .expect("should succeed");
        let expected = contents.replace("default = \"beta\"", "default = \"acme\"");
        assert_eq!(file.read(), expected);
        let reread = file.parts();
        assert_eq!(reread.default.as_deref(), Some("acme"));
        assert_eq!(reread.workspaces, ["acme", "beta"]);
    }
}

#[test]
fn plaintext_key_added_to_a_keyring_file_moves_every_key_into_the_file() {
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring::with(&[("acme", "key-acme"), ("beta", "key-beta")]);
    let added = add(&file, &keyring, "gamma", api_key("key-gamma"), true).expect("should succeed");
    assert!(added.converted);
    assert_eq!(added.storage, Storage::Plaintext);
    assert_eq!(file.parts().format, CredentialFormat::Inline);
    assert_eq!(
        file.read(),
        "default = \"beta\"\nacme = \"key-acme\"\nbeta = \"key-beta\"\ngamma = \"key-gamma\"\n"
    );
    assert!(keyring.calls().is_empty());
}

#[test]
fn plaintext_conversion_fails_without_writing_when_a_keyring_key_is_unreadable() {
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring::with(&[("acme", "key-acme")]);
    let error = add(&file, &keyring, "gamma", api_key("key-gamma"), true).expect_err("should fail");
    assert!(
        error.error.to_string().contains("\"beta\""),
        "{}",
        error.error
    );
    assert_eq!(error.installed, Installed::No);
    assert_eq!(file.read(), KEYRING);
}

#[test]
fn keyring_failure_on_add_leaves_the_file_alone() {
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring {
        fail: vec!["store gamma"],
        ..FakeKeyring::default()
    };
    let error =
        add(&file, &keyring, "gamma", api_key("key-gamma"), false).expect_err("should fail");
    assert!(
        error
            .error
            .to_string()
            .starts_with("Failed to store API key in system keyring for workspace \"gamma\""),
        "{}",
        error.error
    );
    assert_eq!(error.installed, Installed::No);
    assert_eq!(file.read(), KEYRING);
}

#[test]
fn a_failed_rewrite_of_the_slot_in_use_may_have_replaced_it() {
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring {
        fail: vec!["store acme"],
        ..FakeKeyring::default()
    };
    let error = add(&file, &keyring, "acme", api_key("key-new"), false).expect_err("should fail");
    assert_eq!(error.installed, Installed::Unknown);
    assert_eq!(file.read(), KEYRING);
}

#[test]
fn removing_the_default_picks_the_next_workspace() {
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring::default();
    let removed = file
        .credentials(&keyring)
        .remove("beta", CredentialKind::ApiKey)
        .expect("should succeed");
    assert_eq!(removed.kind, CredentialKind::ApiKey);
    assert_eq!(removed.default.as_deref(), Some("acme"));
    assert_eq!(keyring.calls(), ["delete beta"]);
    assert_eq!(file.read(), "default = \"acme\"\nworkspaces = [\"acme\"]\n");

    let file = File::new(Some(INLINE));
    file.credentials(&keyring)
        .remove("acme", CredentialKind::ApiKey)
        .expect("should succeed");
    assert_eq!(file.read(), "default = \"beta\"\nbeta = \"key-beta\"\n");
    let removed = file
        .credentials(&keyring)
        .remove("beta", CredentialKind::ApiKey)
        .expect("should succeed");
    assert_eq!(removed.default, None);
    assert_eq!(file.read(), "");
    assert_eq!(keyring.calls(), ["delete beta"]);
}

#[test]
fn keyring_failure_on_remove_leaves_the_file_alone() {
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring {
        fail: vec!["delete acme"],
        ..FakeKeyring::default()
    };
    file.credentials(&keyring)
        .remove("acme", CredentialKind::ApiKey)
        .expect_err("should fail");
    assert_eq!(file.read(), KEYRING);
}

#[test]
fn removing_an_oauth_workspace_deletes_its_grant_slot() {
    let file = File::new(Some(KEYRING_OAUTH));
    let keyring = FakeKeyring::with(&[("oauth beta", &encoded(&oauth("lin_oauth_b")))]);
    let removed = file
        .credentials(&keyring)
        .remove("beta", CredentialKind::OAuth)
        .expect("should succeed");
    assert_eq!(removed.kind, CredentialKind::OAuth);
    assert_eq!(keyring.calls(), ["delete oauth beta"]);
    assert_eq!(file.read(), "default = \"acme\"\nworkspaces = [\"acme\"]\n");

    let file = File::new(Some(&format!(
        "default = \"acme\"\nacme = \"key-acme\"\n\n{GRANT_TABLE}"
    )));
    let removed = file
        .credentials(&keyring)
        .remove("beta", CredentialKind::OAuth)
        .expect("should succeed");
    assert_eq!(removed.kind, CredentialKind::OAuth);
    assert_eq!(file.read(), "default = \"acme\"\nacme = \"key-acme\"\n");
    assert_eq!(keyring.calls(), ["delete oauth beta"]);
}

#[test]
fn a_workspace_gone_from_the_file_is_an_error_not_a_crash() {
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring::default();
    for error in [
        file.credentials(&keyring)
            .set_default("gamma")
            .expect_err("gone"),
        file.credentials(&keyring)
            .remove("gamma", CredentialKind::ApiKey)
            .map(|_| ())
            .expect_err("gone"),
    ] {
        assert_eq!(error.to_string(), "Workspace \"gamma\" is no longer stored");
    }
    assert!(keyring.calls().is_empty());
    assert_eq!(file.read(), KEYRING);
}

#[test]
fn a_plaintext_workspace_named_oauth_survives_rewrites() {
    // As releases before OAuth wrote it.
    let file = File::new(Some("default = \"oauth\"\noauth = \"key-oauth\"\n"));
    let keyring = FakeKeyring::default();
    add(&file, &keyring, "acme", api_key("key-acme"), false).expect("added");
    assert_eq!(
        file.read(),
        "default = \"oauth\"\nacme = \"key-acme\"\noauth = \"key-oauth\"\n"
    );
    add(&file, &keyring, "oauth", oauth("lin_oauth_b"), true).expect("grant");
    let with_grant = format!(
        "default = \"oauth\"\nacme = \"key-acme\"\n\n{}",
        GRANT_TABLE.replace("[beta]", "[oauth]")
    );
    assert_eq!(file.read(), with_grant);
    assert_eq!(
        file.credentials(&keyring)
            .remove("acme", CredentialKind::ApiKey)
            .expect("removed")
            .default
            .as_deref(),
        Some("oauth")
    );
    assert_eq!(
        file.read(),
        format!(
            "default = \"oauth\"\n\n{}",
            GRANT_TABLE.replace("[beta]", "[oauth]")
        )
    );
    assert!(keyring.calls().is_empty());
}

#[test]
fn removing_a_workspace_whose_kind_changed_removes_nothing() {
    let keyring = FakeKeyring::default();
    for (contents, workspace, expected) in [
        (KEYRING_OAUTH, "beta", CredentialKind::ApiKey),
        (KEYRING_OAUTH, "acme", CredentialKind::OAuth),
        (GRANT_TABLE, "beta", CredentialKind::ApiKey),
    ] {
        let file = File::new(Some(contents));
        let error = file
            .credentials(&keyring)
            .remove(workspace, expected)
            .map(|_| ())
            .expect_err("changed");
        assert_eq!(
            error.to_string(),
            "Credentials changed while this command ran"
        );
        assert_eq!(file.read(), contents);
    }
    assert!(keyring.calls().is_empty());
}

#[test]
fn migrate_moves_plaintext_keys_into_the_keyring() {
    let file = File::new(Some(INLINE));
    let keyring = FakeKeyring::default();
    let migrated = file
        .credentials(&keyring)
        .migrate()
        .expect("should succeed");
    assert_eq!(migrated, ["acme", "beta"]);
    assert_eq!(file.read(), KEYRING);
    assert_eq!(keyring.entry("acme").as_deref(), Some("key-acme"));
    assert_eq!(keyring.entry("beta").as_deref(), Some("key-beta"));
    assert!(
        file.credentials(&keyring)
            .migrate()
            .expect("nothing to do")
            .is_empty()
    );
}

#[test]
fn migrate_moves_plaintext_grants_to_their_own_slots() {
    let file = File::new(Some(&format!(
        "default = \"acme\"\nacme = \"key-acme\"\n\n{GRANT_TABLE}"
    )));
    let keyring = FakeKeyring::default();
    let migrated = file
        .credentials(&keyring)
        .migrate()
        .expect("should succeed");
    assert_eq!(migrated, ["acme", "beta"]);
    assert_eq!(keyring.calls(), ["store acme", "store oauth beta"]);
    assert_eq!(file.read(), KEYRING_OAUTH);
    assert_eq!(
        keyring.entry("oauth beta"),
        Some(encoded(&oauth("lin_oauth_b")))
    );
}

#[test]
fn failed_migration_removes_the_entries_it_wrote() {
    let file = File::new(Some(INLINE));
    let keyring = FakeKeyring {
        fail: vec!["store beta"],
        ..FakeKeyring::default()
    };
    let error = file
        .credentials(&keyring)
        .migrate()
        .expect_err("should fail");
    assert!(error.to_string().contains("\"beta\""), "{error}");
    assert_eq!(keyring.calls(), ["store acme", "store beta", "delete acme"]);
    assert!(keyring.entries.borrow().is_empty());
    assert_eq!(file.read(), INLINE);

    let contents = format!("acme = \"key-acme\"\n\n{GRANT_TABLE}");
    let file = File::new(Some(&contents));
    let keyring = FakeKeyring {
        fail: vec!["store oauth beta"],
        ..FakeKeyring::default()
    };
    let error = file
        .credentials(&keyring)
        .migrate()
        .expect_err("should fail");
    assert!(
        error.to_string().contains("Failed to store OAuth login"),
        "{error}"
    );
    assert_eq!(
        keyring.calls(),
        ["store acme", "store oauth beta", "delete acme"]
    );
    assert_eq!(file.read(), contents);
}

#[cfg(unix)]
#[test]
fn saving_closes_an_open_file_to_others_and_keeps_a_symlink() {
    use std::os::unix::fs::PermissionsExt;
    let file = File::new(Some(INLINE));
    let real = file.path.with_file_name("real.toml");
    std::fs::rename(&file.path, &real).expect("move");
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    std::os::unix::fs::symlink(&real, &file.path).expect("symlink");
    let keyring = FakeKeyring::default();
    file.credentials(&keyring)
        .set_default("acme")
        .expect("save");
    assert!(
        std::fs::symlink_metadata(&file.path)
            .expect("stat")
            .file_type()
            .is_symlink()
    );
    assert!(file.read().starts_with("default = \"acme\"\n"));
    let mode = std::fs::metadata(&real).expect("stat").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn every_change_waits_for_the_store_lock() {
    let file = File::new(Some(INLINE));
    let keyring = FakeKeyring::default();
    let held = StoreLock::acquire(&file.path, Duration::ZERO).expect("lock");
    let credentials = file
        .credentials(&keyring)
        .with_lock_timeout(Duration::from_millis(150));
    let expected = storage(&file.parts(), None, CredentialKind::ApiKey, false).expect("storage");
    let added = credentials
        .add("gamma", api_key("key-gamma"), false, expected)
        .expect_err("locked");
    assert_eq!(added.installed, Installed::No);
    for error in [
        added.error,
        credentials
            .remove("acme", CredentialKind::ApiKey)
            .map(|_| ())
            .expect_err("locked"),
        credentials.set_default("acme").expect_err("locked"),
        credentials.migrate().map(|_| ()).expect_err("locked"),
        credentials.lock().map(|_| ()).expect_err("locked"),
    ] {
        assert_eq!(error.exit_code(), 5, "{error}");
    }
    assert_eq!(file.read(), INLINE);
    assert!(keyring.calls().is_empty());
    drop(held);
    credentials.set_default("acme").expect("unlocked");
}

#[test]
fn changes_apply_to_the_file_as_it_is_now() {
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring::default();
    let credentials = file.credentials(&keyring);
    // Another process adds a workspace after this one read the file.
    file.write("default = \"beta\"\nworkspaces = [\"acme\", \"beta\", \"zeta\"]\n");
    credentials
        .add("gamma", api_key("key-gamma"), false, Storage::Keyring)
        .expect("should succeed");
    assert_eq!(
        file.read(),
        "default = \"beta\"\nworkspaces = [\"acme\", \"beta\", \"gamma\", \"zeta\"]\n"
    );
}

#[test]
fn a_storage_decision_the_file_no_longer_supports_changes_nothing() {
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring::default();
    let expected = storage(&file.parts(), None, CredentialKind::ApiKey, false).expect("storage");
    assert_eq!(expected, Storage::Keyring);
    file.write(INLINE);
    let error = file
        .credentials(&keyring)
        .add("gamma", api_key("key-gamma"), false, expected)
        .expect_err("changed");
    assert_eq!(
        error.error.to_string(),
        "Credentials changed while this command ran"
    );
    assert_eq!(error.installed, Installed::No);
    assert!(keyring.calls().is_empty());
    assert_eq!(file.read(), INLINE);
}

#[test]
fn an_oauth_login_goes_into_a_plaintext_file_only_when_asked() {
    let file = File::new(Some(INLINE));
    let keyring = FakeKeyring::default();
    let refused =
        storage(&file.parts(), Some("gamma"), CredentialKind::OAuth, false).expect_err("refused");
    assert_eq!(refused.exit_code(), 2);
    assert_eq!(
        refused.to_string(),
        "Your credentials file stores logins as plaintext"
    );
    assert_eq!(
        refused.hint(),
        Some("Run `linear auth migrate` to move them to the keyring, or pass --plaintext.")
    );
    // Checked again under the lock, whatever was decided before.
    let error = file
        .credentials(&keyring)
        .add(
            "gamma",
            oauth("lin_oauth_g"),
            false,
            Storage::MatchingPlaintext,
        )
        .expect_err("refused");
    assert_eq!(error.error.exit_code(), 2);
    assert_eq!(error.installed, Installed::No);
    assert_eq!(file.read(), INLINE);

    let added = add(&file, &keyring, "beta", oauth("lin_oauth_b"), true).expect("plaintext");
    assert_eq!(added.storage, Storage::Plaintext);
    assert!(!added.converted);
    assert_eq!(
        file.read(),
        format!("default = \"beta\"\nacme = \"key-acme\"\n\n{GRANT_TABLE}")
    );
    assert!(keyring.calls().is_empty());
    // Replacing that grant with an API key hands the grant back to revoke.
    let added = add(&file, &keyring, "beta", api_key("key-beta"), false).expect("api key");
    assert_eq!(added.storage, Storage::MatchingPlaintext);
    assert_eq!(added.superseded, Some(grant("lin_oauth_b")));
    assert_eq!(file.read(), INLINE);
}

#[test]
fn plaintext_never_moves_another_workspaces_grant_out_of_the_keyring() {
    let file = File::new(Some(KEYRING_OAUTH));
    let keyring = FakeKeyring::with(&[
        ("acme", "key-acme"),
        ("oauth beta", &encoded(&oauth("lin_oauth_b"))),
    ]);
    for credential in [api_key("key-gamma"), oauth("lin_oauth_g")] {
        let error = add(&file, &keyring, "gamma", credential, true).expect_err("refused");
        assert_eq!(error.error.exit_code(), 2);
        assert_eq!(error.installed, Installed::No);
        assert_eq!(
            error.error.to_string(),
            "Would write the OAuth login for \"beta\" to a plaintext file"
        );
        assert_eq!(
            error.error.hint(),
            Some("Log out of \"beta\" first, or log in without --plaintext.")
        );
    }
    assert_eq!(file.read(), KEYRING_OAUTH);
    assert!(keyring.calls().is_empty());

    // The workspace whose grant it is may replace it with a plaintext key.
    let added = add(&file, &keyring, "beta", api_key("key-beta"), true).expect("own grant");
    assert!(added.converted);
    assert_eq!(added.superseded, Some(grant("lin_oauth_b")));
    assert!(added.warnings.is_empty());
    assert_eq!(
        file.read(),
        "default = \"acme\"\nacme = \"key-acme\"\nbeta = \"key-beta\"\n"
    );
    assert_eq!(keyring.calls(), ["delete oauth beta"]);
}

/// `grant(access)`, issued to the OAuth client `client` instead.
fn grant_for(client: &str, access: &str) -> OAuthGrant {
    let grant = grant(access);
    OAuthGrant::new(
        crate::auth::credential::ClientId::new(client).expect("client id"),
        grant.login_id().clone(),
        grant.access_token().clone(),
        grant.refresh_token().clone(),
        grant.expires_at(),
        grant.scope().to_vec(),
    )
    .expect("valid grant")
}

/// Every grant is its own authorization, so a new login of any client (the
/// same app, perhaps for another user, or another app) hands the grant it
/// replaces back to revoke.
#[test]
fn a_new_grant_hands_the_old_grant_back_to_revoke() {
    let other = || StoredCredential::OAuth(grant_for("client-2", "lin_oauth_new"));
    // Keyring.
    let file = File::new(Some(KEYRING_OAUTH));
    let keyring = FakeKeyring::with(&[("oauth beta", &encoded(&oauth("lin_oauth_b")))]);
    let added = add(&file, &keyring, "beta", oauth("lin_oauth_same"), false).expect("same");
    assert_eq!(added.superseded, Some(grant("lin_oauth_b")));
    let added = add(&file, &keyring, "beta", other(), false).expect("other client");
    assert_eq!(added.superseded, Some(grant("lin_oauth_same")));
    assert!(added.warnings.is_empty());
    assert_eq!(keyring.calls(), ["store oauth beta", "store oauth beta"]);
    assert_eq!(file.read(), KEYRING_OAUTH);

    // Plaintext.
    let file = File::new(Some(GRANT_TABLE));
    let keyring = FakeKeyring::default();
    let added = add(&file, &keyring, "beta", oauth("lin_oauth_same"), true).expect("same");
    assert_eq!(added.superseded, Some(grant("lin_oauth_b")));
    let added = add(&file, &keyring, "beta", other(), true).expect("other client");
    assert_eq!(added.superseded, Some(grant("lin_oauth_same")));
    assert!(keyring.calls().is_empty());

    // Keyring to plaintext: the grant leaves its slot and is revoked.
    let file = File::new(Some(KEYRING_OAUTH));
    let keyring = FakeKeyring::with(&[
        ("acme", "key-acme"),
        ("oauth beta", &encoded(&oauth("lin_oauth_b"))),
    ]);
    let added = add(&file, &keyring, "beta", other(), true).expect("other client");
    assert!(added.converted);
    assert_eq!(added.superseded, Some(grant("lin_oauth_b")));
    assert_eq!(keyring.calls(), ["delete oauth beta"]);
}

#[test]
fn a_plaintext_oauth_login_deletes_the_api_key_slot_it_replaces() {
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring::with(&[("acme", "key-acme"), ("beta", "key-beta")]);
    let added = add(&file, &keyring, "acme", oauth("lin_oauth_a"), true).expect("plaintext");
    assert!(added.converted);
    assert!(added.superseded.is_none());
    assert!(added.warnings.is_empty());
    assert_eq!(keyring.calls(), ["delete acme"]);
    assert_eq!(keyring.entry("acme"), None);
    assert!(file.read().contains("[acme]"), "{}", file.read());

    // A failed delete leaves an unreferenced entry: a warning, not a failure.
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring {
        fail: vec!["delete acme"],
        ..FakeKeyring::with(&[("acme", "key-acme"), ("beta", "key-beta")])
    };
    let added = add(&file, &keyring, "acme", oauth("lin_oauth_a"), true).expect("plaintext");
    assert!(matches!(
        added.warnings.as_slice(),
        [ChangeWarning::StaleEntry {
            kind: CredentialKind::ApiKey,
            ..
        }]
    ));
    assert!(file.read().contains("[acme]"), "{}", file.read());
}

#[test]
fn an_unreadable_grant_is_replaced_with_a_warning_that_it_stays_authorized() {
    let unreadable = || {
        [
            FakeKeyring::default(),
            FakeKeyring::with(&[("oauth beta", "not a grant")]),
        ]
    };
    for keyring in unreadable() {
        let file = File::new(Some(KEYRING_OAUTH));
        let added = add(&file, &keyring, "beta", api_key("key-beta"), false).expect("replaced");
        assert!(added.superseded.is_none());
        assert_eq!(
            added.warnings,
            [ChangeWarning::UnreadableGrant {
                workspace: "beta".to_owned()
            }]
        );
        assert_eq!(
            added.warnings[0].to_string(),
            "Could not read the previous OAuth login for workspace \"beta\" to revoke it; it \
             stays authorized at Linear until you revoke it at \
             https://linear.app/settings/account/security."
        );
        assert_eq!(
            file.read(),
            "default = \"acme\"\nworkspaces = [\"acme\", \"beta\"]\n"
        );
        assert_eq!(keyring.calls(), ["store beta", "delete oauth beta"]);
    }
    // A new grant replacing it warns the same way.
    for keyring in unreadable() {
        let file = File::new(Some(KEYRING_OAUTH));
        let added = add(&file, &keyring, "beta", oauth("lin_oauth_new"), false).expect("grant");
        assert!(added.superseded.is_none());
        assert_eq!(
            added.warnings,
            [ChangeWarning::UnreadableGrant {
                workspace: "beta".to_owned()
            }]
        );
        assert_eq!(file.read(), KEYRING_OAUTH);
        assert_eq!(keyring.calls(), ["store oauth beta"]);
    }
}

#[test]
fn replacing_a_credential_of_the_same_kind_is_one_keyring_write() {
    // Written by hand: not how this release would format it.
    let contents = "workspaces = ['beta', 'acme'] # mine\ndefault = 'beta'\noauth = ['beta']\n";
    let file = File::new(Some(contents));
    let keyring = FakeKeyring::default();
    let added = add(&file, &keyring, "acme", api_key("key-new"), false).expect("api key");
    assert!(added.existed);
    assert!(added.superseded.is_none());
    let added = add(&file, &keyring, "beta", oauth("lin_oauth_new"), false).expect("grant");
    assert!(added.existed);
    assert_eq!(keyring.calls(), ["store acme", "store oauth beta"]);
    assert_eq!(file.read(), contents);
    assert_eq!(
        keyring.entry("oauth beta"),
        Some(encoded(&oauth("lin_oauth_new")))
    );
}

#[test]
fn an_oauth_login_into_an_empty_store_is_listed_as_oauth() {
    let file = File::new(None);
    let keyring = FakeKeyring::default();
    add(&file, &keyring, "acme", oauth("lin_oauth_a"), false).expect("grant");
    assert_eq!(
        file.read(),
        "default = \"acme\"\nworkspaces = [\"acme\"]\noauth = [\"acme\"]\n"
    );
    assert_eq!(keyring.calls(), ["store oauth acme"]);
}

#[test]
fn switching_kinds_writes_the_new_slot_then_the_file_then_deletes_the_old_slot() {
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring {
        watch: Some(file.path.clone()),
        ..FakeKeyring::with(&[("acme", "key-acme")])
    };
    let added = add(&file, &keyring, "acme", oauth("lin_oauth_a"), false).expect("switch");
    assert!(added.existed);
    assert!(added.superseded.is_none());
    assert!(added.warnings.is_empty());
    let switched = "default = \"beta\"\nworkspaces = [\"acme\", \"beta\"]\noauth = [\"acme\"]\n";
    assert_eq!(keyring.calls(), ["store oauth acme", "delete acme"]);
    assert_eq!(*keyring.seen.borrow(), [KEYRING, switched]);
    assert_eq!(file.read(), switched);
    assert_eq!(keyring.entry("acme"), None);
    assert_eq!(
        keyring.entry("oauth acme"),
        Some(encoded(&oauth("lin_oauth_a")))
    );

    // And back: the file is again exactly an API-key-only file, and the
    // grant is handed back to revoke.
    let added = add(&file, &keyring, "acme", api_key("key-acme"), false).expect("switch back");
    assert_eq!(added.superseded, Some(grant("lin_oauth_a")));
    assert_eq!(
        keyring.calls(),
        [
            "store oauth acme",
            "delete acme",
            "store acme",
            "delete oauth acme"
        ]
    );
    assert_eq!(file.read(), KEYRING);
}

#[test]
fn an_old_slot_that_cannot_be_deleted_is_a_warning() {
    let file = File::new(Some(KEYRING));
    let keyring = FakeKeyring {
        fail: vec!["delete acme"],
        ..FakeKeyring::with(&[("acme", "key-acme")])
    };
    let added = add(&file, &keyring, "acme", oauth("lin_oauth_a"), false).expect("switch");
    assert_eq!(
        added.warnings,
        [ChangeWarning::StaleEntry {
            workspace: "acme".to_owned(),
            kind: CredentialKind::ApiKey,
            error: "keyring refused".to_owned(),
        }]
    );
    assert_eq!(
        added.warnings.first().expect("warning").to_string(),
        "Could not delete the old API key for workspace \"acme\" from the system keyring: keyring refused"
    );
    assert_eq!(file.parts().kind("acme"), Some(CredentialKind::OAuth));
}

/// Makes saving `file` fail while reading it still works: every temporary
/// name `private_file::write_atomic` tries for it (`.<name>.<pid>.<n>.tmp`,
/// `n` below 100) is taken.
fn block_saves(file: &File) {
    let directory = file.path.parent().expect("parent");
    for attempt in 0..100 {
        let taken = directory.join(format!(
            ".credentials.toml.{}.{attempt}.tmp",
            std::process::id()
        ));
        std::fs::create_dir(taken).expect("take a temporary name");
    }
}

#[test]
fn a_failed_save_is_decided_by_what_the_file_says() {
    // A new workspace's slot is deleted again: nothing references it.
    let file = File::new(Some(KEYRING));
    block_saves(&file);
    let keyring = FakeKeyring::default();
    let error = add(&file, &keyring, "gamma", oauth("lin_oauth_g"), false).expect_err("save fails");
    assert_eq!(error.installed, Installed::No);
    assert!(
        error
            .error
            .to_string()
            .contains("the new OAuth login was not stored"),
        "{}",
        error.error
    );
    assert_eq!(keyring.calls(), ["store oauth gamma", "delete oauth gamma"]);
    assert_eq!(file.read(), KEYRING);

    // A kind switch keeps the old slot, which the file still references.
    let keyring = FakeKeyring::with(&[("acme", "key-acme")]);
    let error = add(&file, &keyring, "acme", oauth("lin_oauth_a"), false).expect_err("save fails");
    assert_eq!(error.installed, Installed::No);
    assert_eq!(keyring.calls(), ["store oauth acme", "delete oauth acme"]);
    assert_eq!(keyring.entry("acme").as_deref(), Some("key-acme"));

    // A plaintext add changes nothing.
    let keyring = FakeKeyring::with(&[("acme", "key-acme"), ("beta", "key-beta")]);
    let error = add(&file, &keyring, "gamma", api_key("key-gamma"), true).expect_err("save fails");
    assert_eq!(error.installed, Installed::No);
    assert!(keyring.calls().is_empty());
    assert_eq!(file.read(), KEYRING);
}

#[test]
fn a_failed_save_after_which_the_file_references_the_credential_is_a_warning() {
    // Re-adding the only workspace names it the default, a file change; the
    // file already references the slot that was rewritten.
    let file = File::new(Some("workspaces = [\"acme\"]\n"));
    block_saves(&file);
    let keyring = FakeKeyring::default();
    let added = add(&file, &keyring, "acme", api_key("key-new"), false).expect("in place");
    assert!(matches!(
        added.warnings.as_slice(),
        [ChangeWarning::SaveReported { error }] if error.contains("Failed to write credentials file")
    ));
    assert_eq!(keyring.calls(), ["store acme"]);
    assert_eq!(keyring.entry("acme").as_deref(), Some("key-new"));
}

#[test]
fn a_refreshed_grant_replaces_the_stored_one_under_a_held_lock() {
    let file = File::new(Some(KEYRING_OAUTH));
    let keyring = FakeKeyring::with(&[("oauth beta", &encoded(&oauth("lin_oauth_b")))]);
    let credentials = file.credentials(&keyring);
    let locked = credentials.lock().expect("lock");
    assert!(matches!(
        locked.reload("beta").expect("reload"),
        Reloaded::Present {
            kind: CredentialKind::OAuth,
            credential: SlotRead::Hit(StoredCredential::OAuth(found)),
        } if found == grant("lin_oauth_b")
    ));
    locked
        .update_oauth("beta", &grant("lin_oauth_new"))
        .expect("update");
    drop(locked);
    assert_eq!(keyring.calls(), ["store oauth beta"]);
    assert_eq!(
        keyring.entry("oauth beta"),
        Some(encoded(&oauth("lin_oauth_new")))
    );
    assert_eq!(file.read(), KEYRING_OAUTH);

    let locked = credentials.lock().expect("lock");
    for workspace in ["acme", "gone"] {
        let error = locked
            .update_oauth(workspace, &grant("lin_oauth_new"))
            .expect_err("not an OAuth workspace");
        assert_eq!(
            error.to_string(),
            "Credentials changed while this command ran"
        );
    }
    drop(locked);

    let contents = format!("default = \"acme\"\nacme = \"key-acme\"\n\n{GRANT_TABLE}");
    let file = File::new(Some(&contents));
    let keyring = FakeKeyring::default();
    file.credentials(&keyring)
        .lock()
        .expect("lock")
        .update_oauth("beta", &grant("lin_oauth_new"))
        .expect("update");
    assert_eq!(
        file.read(),
        contents.replace("lin_oauth_b", "lin_oauth_new")
    );
    assert!(keyring.calls().is_empty());
}

#[test]
fn async_code_waits_for_the_lock_on_the_runtime_timer() {
    let file = File::new(Some(KEYRING_OAUTH));
    let keyring = FakeKeyring::with(&[("oauth beta", &encoded(&oauth("lin_oauth_b")))]);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let held = StoreLock::acquire(&file.path, Duration::ZERO).expect("lock");
    let credentials = file
        .credentials(&keyring)
        .with_lock_timeout(Duration::from_millis(150));
    let error = runtime
        .block_on(credentials.lock_async())
        .map(|_| ())
        .expect_err("held");
    assert_eq!(error.exit_code(), 5);
    drop(held);
    let locked = runtime
        .block_on(credentials.lock_async())
        .expect("released");
    assert!(matches!(
        locked.reload("acme").expect("reload"),
        Reloaded::Present {
            kind: CredentialKind::ApiKey,
            credential: SlotRead::Miss,
        }
    ));
    assert!(matches!(
        locked.reload("gone").expect("reload"),
        Reloaded::Absent
    ));
}
