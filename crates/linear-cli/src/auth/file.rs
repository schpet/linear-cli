//! Reading the credentials file, with a size limit.
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::path::Path;

use crate::auth::keyring::Keyring;
use crate::auth::{
    CredentialFormatErrorKind, CredentialKind, CredentialManifest, CredentialStore, FileParts,
    SlotRead, parse_credentials,
};
use crate::config::{MAX_CONFIG_BYTES, RawConfigFile, parse_config_tier};
use crate::error::{Error, Result};

/// Reads and parses the credentials file at `path`. A missing file (or no
/// known path) is an empty store; keyring entries are read later, on demand.
pub fn load(path: Option<&Path>, keyring: Box<dyn Keyring>) -> Result<CredentialStore> {
    let manifest = match path {
        Some(path) => manifest(path)?,
        None => CredentialManifest::empty(),
    };
    Ok(CredentialStore::new(manifest, keyring))
}

/// The file at `path` as it is on disk now, read again for a change to it.
/// The warnings reading it gives (an invalid default) are dropped.
pub(crate) fn read_parts(path: &Path) -> Result<FileParts> {
    Ok(manifest(path)?.into_parts())
}

/// One workspace as the credentials file and keyring hold it now.
#[derive(Debug)]
pub enum Reloaded {
    /// The file does not list the workspace.
    Absent,
    /// The file lists the workspace with a credential of `kind`; `credential`
    /// is what reading it found.
    Present {
        kind: CredentialKind,
        credential: SlotRead,
    },
}

/// Reads the file at `path` and `workspace`'s credential again, bypassing
/// every cache. For use while holding the store lock, as
/// [`crate::auth::mutation::Locked::reload`] does, so nothing changes them
/// in between.
pub fn reload(path: &Path, keyring: &dyn Keyring, workspace: &str) -> Result<Reloaded> {
    let parts = read_parts(path)?;
    let Some(kind) = parts.kind(workspace) else {
        return Ok(Reloaded::Absent);
    };
    let credential = match parts.inline.get(workspace) {
        Some(credential) => SlotRead::Hit(credential.clone()),
        None => SlotRead::read(keyring, kind, workspace),
    };
    Ok(Reloaded::Present { kind, credential })
}

fn manifest(path: &Path) -> Result<CredentialManifest> {
    let Some(bytes) = read(path).map_err(|error| invalid(path, error))? else {
        return Ok(CredentialManifest::empty());
    };
    let tier = parse_config_tier(RawConfigFile {
        path: path.to_path_buf(),
        bytes,
    })
    .map_err(|error| invalid(path, error.kind.to_string()))?;
    parse_credentials(tier).map_err(|error| {
        invalid(
            path,
            match error.kind {
                CredentialFormatErrorKind::MixedFormat => "mixed credential formats",
                CredentialFormatErrorKind::WrongType => "invalid value type",
                CredentialFormatErrorKind::EmptyWorkspace => "empty workspace name",
                CredentialFormatErrorKind::TooManyWorkspaces => "too many workspaces",
                CredentialFormatErrorKind::OAuthNotListed => {
                    "oauth names a workspace that workspaces does not list"
                }
                CredentialFormatErrorKind::InvalidOAuthGrant => "invalid OAuth login",
            },
        )
    })
}

fn invalid(path: &Path, detail: impl std::fmt::Display) -> Error {
    Error::new(format!(
        "invalid credentials file {}: {detail}",
        path.display()
    ))
    .with_hint("Fix or remove the credentials file, then run `linear auth login`.")
}

/// The file's bytes, or `None` when it does not exist.
fn read(path: &Path) -> std::result::Result<Option<Vec<u8>>, String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A FIFO in place of the file must not block startup.
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("read failed: {}", error.kind())),
    };
    let metadata = file
        .metadata()
        .map_err(|error| format!("read failed: {}", error.kind()))?;
    if !metadata.is_file() {
        return Err("not a regular file".to_owned());
    }
    if metadata.len() > MAX_CONFIG_BYTES {
        return Err("too large".to_owned());
    }
    let mut bytes = Vec::new();
    file.take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("read failed: {}", error.kind()))?;
    if u64::try_from(bytes.len()).is_ok_and(|len| len > MAX_CONFIG_BYTES) {
        return Err("too large".to_owned());
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::keyring::{LookupFailureCategory, LookupResult, Slot};
    use crate::auth::test_support::{grant, grant_hit, hit, keyring, keyring_with};
    use crate::auth::{CredentialWarning, StoredCredential};

    /// Reads `path` with a keyring that cannot be reached.
    fn read(path: &Path) -> Result<CredentialStore> {
        let unavailable = LookupResult::Failed(LookupFailureCategory::Unavailable);
        load(
            Some(path),
            keyring(&[("a", unavailable.clone()), ("b", unavailable)]),
        )
    }

    fn failure(path: &Path) -> String {
        read(path).expect_err("unreadable file").to_string()
    }

    #[test]
    fn a_missing_file_is_an_empty_store_and_other_unreadable_paths_fail() {
        let dir = tempfile::tempdir().expect("temp dir");
        let missing = read(&dir.path().join("missing")).expect("missing file");
        assert!(missing.workspaces().is_empty());
        let file = dir.path().join("credentials.toml");
        std::fs::write(&file, b"default = 'demo'\n").expect("write");
        assert!(read(&file).is_ok());
        // Windows refuses to open a directory before checking its file kind.
        let directory_error = if cfg!(windows) {
            "read failed"
        } else {
            "not a regular file"
        };
        assert!(failure(dir.path()).contains(directory_error));
        #[cfg(unix)]
        assert!(failure(&file.join("child")).contains("read failed"));
        std::fs::write(&file, vec![b'x'; 1024 * 1024 + 1]).expect("write");
        assert!(failure(&file).contains("too large"));
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_refused_without_blocking() {
        let dir = tempfile::tempdir().expect("temp dir");
        let fifo = dir.path().join("fifo");
        let status = std::process::Command::new("/usr/bin/mkfifo")
            .arg(&fifo)
            .status()
            .expect("run mkfifo");
        assert!(status.success());
        assert!(failure(&fifo).contains("not a regular file"));
    }

    #[test]
    fn keyring_entries_are_read_only_when_a_key_is_needed() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("credentials.toml");
        std::fs::write(&file, b"default = 'a'\nworkspaces = ['a', 'b']\n").expect("write");
        let store = read(&file).expect("store");
        assert!(store.take_warnings().is_empty());
        assert!(store.credential("b").is_none());
        assert_eq!(
            store.take_warnings(),
            [CredentialWarning::LookupFailed {
                workspace: "b".to_owned(),
                category: LookupFailureCategory::Unavailable,
            }]
        );
    }

    #[test]
    fn oauth_format_errors_are_named() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("credentials.toml");
        std::fs::write(&file, b"workspaces = ['a']\noauth = ['b']\n").expect("write");
        assert!(failure(&file).contains("oauth names a workspace that workspaces does not list"));
        std::fs::write(&file, b"[a]\nclient_id = 'c'\n").expect("write");
        assert!(failure(&file).contains("invalid OAuth login"));
    }

    #[test]
    fn reload_reads_the_file_and_slot_again_every_time() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("credentials.toml");
        let keyring = keyring_with(&[
            (Slot::ApiKey, "a", hit("ka")),
            (Slot::OAuth, "o", grant_hit(&grant("lin_oauth_o"))),
            (Slot::OAuth, "bad", hit("not-a-grant")),
        ]);
        let reload = |workspace| super::reload(&file, keyring.as_ref(), workspace).expect("reload");
        assert!(matches!(reload("o"), Reloaded::Absent));
        std::fs::write(
            &file,
            b"workspaces = ['a', 'o', 'bad']\noauth = ['o', 'bad']\n",
        )
        .expect("write");
        assert!(matches!(
            reload("o"),
            Reloaded::Present {
                kind: CredentialKind::OAuth,
                credential: SlotRead::Hit(StoredCredential::OAuth(found)),
            } if found == grant("lin_oauth_o")
        ));
        assert!(matches!(
            reload("a"),
            Reloaded::Present {
                kind: CredentialKind::ApiKey,
                credential: SlotRead::Hit(StoredCredential::ApiKey(key)),
            } if key.expose() == "ka"
        ));
        assert!(matches!(
            reload("bad"),
            Reloaded::Present {
                kind: CredentialKind::OAuth,
                credential: SlotRead::Corrupt,
            }
        ));
        assert!(matches!(reload("x"), Reloaded::Absent));

        // A plaintext file's grant comes from the file, not the keyring.
        std::fs::write(
            &file,
            b"[o]\nclient_id = 'client-1'\nlogin_id = '0123456789abcdef0123456789abcdef'\naccess_token = 'lin_oauth_new'\n\
              refresh_token = 'lin_oauth_new-refresh'\nexpires_at = '2030-01-01T00:00:00Z'\n\
              scope = ['read', 'write']\n",
        )
        .expect("write");
        assert!(matches!(
            reload("o"),
            Reloaded::Present {
                kind: CredentialKind::OAuth,
                credential: SlotRead::Hit(StoredCredential::OAuth(found)),
            } if found == grant("lin_oauth_new")
        ));
        std::fs::write(&file, b"workspaces = 1\n").expect("write");
        let error = super::reload(&file, keyring.as_ref(), "o").expect_err("invalid");
        assert!(
            error.to_string().contains("invalid credentials file"),
            "{error}"
        );
    }
}
