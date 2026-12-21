//! Trust in project hooks: a digest of the hook's definition and bundle
//! (every file in its program's directory), and the user's decision about
//! that digest, kept outside the checkout.
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::{Hook, Origin};
use crate::error::{Error, Result};
use crate::platform::private_file;

/// The most files a bundle may hold.
const MAX_FILES: usize = 1_000;
/// The most bytes a bundle's files may hold together.
const MAX_BYTES: u64 = 8 * 1024 * 1024;
/// The most bytes a file naming a repository may hold.
const MAX_POINTER_BYTES: u64 = 16 * 1024;

use super::config::OWN_DIRECTORY_HINT;

/// The first record of every digest: what follows, and in which format.
///
/// Future optional fields of a hook's definition add no record while they
/// hold their default, and a record of their own, distinguished from every
/// other, once they don't. So an approval survives an upgrade that adds a
/// field nobody set, and this tag changes only with the format itself.
const DIGEST_FORMAT: &[u8] = b"linear-hook-trust/1";

/// Whether a hook may run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Trusted,
    Declined,
    NeedsTrust,
}

/// What the user decided about a project hook's digest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Approve,
    Decline,
}

impl Decision {
    fn word(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Decline => "decline",
        }
    }
}

/// The files of a project hook's bundle and their digest.
pub struct Bundle {
    /// Relative to the program's directory, in digest order.
    pub files: Vec<PathBuf>,
    /// Lowercase hex SHA-256.
    pub digest: String,
}

/// Where trust decisions live: `hook-trust` in the Linear config
/// directory, one file per decision.
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// The store inside `config_dir`, the directory of the credentials file.
    pub fn new(config_dir: &Path) -> Self {
        Self {
            dir: config_dir.join("hook-trust"),
        }
    }

    /// The recorded decision for `digest` of `hook`; nothing is created.
    fn read(&self, checkout: &Path, config: &Path, id: &str, digest: &str) -> Result<Status> {
        match fs::symlink_metadata(&self.dir) {
            Err(error) if crate::config::absent(&error) => return Ok(Status::NeedsTrust),
            Err(error) => return Err(self.io_error(&error)),
            Ok(_) => {}
        }
        self.check_outside(checkout)?;
        let path = self.dir.join(key(checkout, config, id, digest)?);
        match fs::read(&path) {
            Ok(content) if content == Decision::Approve.word().as_bytes() => Ok(Status::Trusted),
            Ok(content) if content == Decision::Decline.word().as_bytes() => Ok(Status::Declined),
            Ok(_) => Err(
                Error::new(format!("Malformed hook trust record {}", shown(&path)))
                    .with_hint(format!("Delete it and run `linear hook trust {id}` again.")),
            ),
            Err(error) if crate::config::absent(&error) => Ok(Status::NeedsTrust),
            Err(error) => Err(self.io_error(&error)),
        }
    }

    /// Records `decision` about `digest` of the project hook `id`.
    pub fn record(
        &self,
        checkout: &Path,
        config: &Path,
        id: &str,
        digest: &str,
        decision: Decision,
    ) -> Result<()> {
        // Before anything is created, so a refused store leaves no trace.
        self.check_outside(checkout)?;
        private_file::private_dir(&self.dir).map_err(|error| self.io_error(&error))?;
        let path = self.dir.join(key(checkout, config, id, digest)?);
        private_file::write_atomic(&path, decision.word().as_bytes())
            .map_err(|error| self.io_error(&error))
    }

    /// Fails when the store resolves inside `checkout`, where the project
    /// could plant its own decisions. The store need not exist yet: its
    /// nearest existing ancestor is resolved.
    fn check_outside(&self, checkout: &Path) -> Result<()> {
        let absolute = std::path::absolute(&self.dir).map_err(|error| self.io_error(&error))?;
        let existing = absolute
            .ancestors()
            .find(|dir| fs::symlink_metadata(dir).is_ok())
            .ok_or_else(|| Error::new(format!("{} does not exist", shown(&absolute))))?;
        let rest = absolute
            .strip_prefix(existing)
            .expect("an ancestor is a prefix");
        let dir = canonical(existing)?.join(rest);
        // The project's files are in the main checkout as well.
        let checkout = canonical(checkout)?;
        for root in [main_checkout(&checkout), checkout] {
            if dir.starts_with(&root) {
                return Err(Error::new(format!(
                    "The hook trust store {} is inside the checkout {}",
                    shown(&dir),
                    shown(&root)
                ))
                .with_hint("Set XDG_CONFIG_HOME or HOME to a directory outside the repository."));
            }
        }
        Ok(())
    }

    fn io_error(&self, error: &io::Error) -> Error {
        Error::new(format!(
            "Failed to use the hook trust store {}: {error}",
            shown(&self.dir)
        ))
    }
}

/// Whether `hook` may run. A global hook always may; a project hook
/// needs a recorded approval of its current digest. Without a `store` no
/// decision can have been recorded.
pub fn status(hook: &Hook, store: Option<&Store>) -> Result<Status> {
    let Origin::Project { config, checkout } = &hook.origin else {
        return Ok(Status::Trusted);
    };
    let digest = bundle(hook)?.digest;
    match store {
        Some(store) => store.read(checkout, config, &hook.id, &digest),
        None => Ok(Status::NeedsTrust),
    }
}

/// The record's file name: a hash of the main checkout, the declaring config
/// as it would be there, the ID and the digest.
fn key(checkout: &Path, config: &Path, id: &str, digest: &str) -> Result<String> {
    let checkout = canonical(checkout)?;
    let config = in_main_checkout(&canonical(config)?, &checkout)?;
    let mut hasher = Sha256::new();
    for part in [
        main_checkout(&checkout).as_os_str().as_encoded_bytes(),
        config.as_os_str().as_encoded_bytes(),
        id.as_bytes(),
        digest.as_bytes(),
    ] {
        hasher.update(part);
        hasher.update(b"\0");
    }
    Ok(hex(&hasher.finalize()))
}

fn canonical(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path)
        .map_err(|error| Error::new(format!("Failed to resolve {}: {error}", shown(path))))
}

/// Where `path` would be if `checkout` were its repository's main checkout, so
/// a decision holds in every git worktree and jj workspace of a repository. A
/// path outside `checkout` stays as it is.
fn in_main_checkout(path: &Path, checkout: &Path) -> Result<PathBuf> {
    match path.strip_prefix(checkout) {
        Ok(relative) => Ok(main_checkout(&canonical(checkout)?).join(relative)),
        Err(_) => Ok(path.to_path_buf()),
    }
}

/// The checkout whose trust decisions `checkout`, a canonical path, shares:
/// the main one of a git worktree (the repository itself when that is bare),
/// or the original workspace of a jj workspace. Anything else, a pointer that
/// can't be followed included, is on its own.
fn main_checkout(checkout: &Path) -> PathBuf {
    // `.git` wins: a git clone can hold a committed `.jj`.
    let is_git = fs::symlink_metadata(checkout.join(".git")).is_ok();
    let origin = if is_git { None } else { jj_origin(checkout) };
    let origin = origin.unwrap_or_else(|| checkout.to_path_buf());
    git_main(&origin).unwrap_or(origin)
}

/// The main checkout or bare repository of the git worktree `checkout`, whose
/// `.git` file names `<repository>/worktrees/<name>`. Anyone can write such a
/// file, so that directory must name `checkout` back.
fn git_main(checkout: &Path) -> Option<PathBuf> {
    let dot_git = checkout.join(".git");
    let worktree = pointer(&dot_git, "gitdir: ")?;
    let common = pointer(&worktree.join("commondir"), "")?;
    if pointer(&worktree.join("gitdir"), "")? != dot_git
        || worktree.parent()? != common.join("worktrees")
    {
        return None;
    }
    if common.ends_with(".git") {
        return common.parent().map(Path::to_path_buf);
    }
    // A checkout's own files can look like a bare repository's.
    let bare = common.join("HEAD").is_file() && !common.join(".git").exists();
    bare.then_some(common)
}

/// The original workspace of the jj workspace `checkout`, whose `.jj/repo` is
/// a file naming the original's `.jj/repo` directory.
fn jj_origin(checkout: &Path) -> Option<PathBuf> {
    let repo = pointer(&checkout.join(".jj/repo"), "")?;
    if !repo.is_dir() || !repo.ends_with(".jj/repo") {
        return None;
    }
    repo.ancestors().nth(2).map(Path::to_path_buf)
}

/// The canonical path that `file` holds after `prefix`, relative to the
/// file's directory.
fn pointer(file: &Path, prefix: &str) -> Option<PathBuf> {
    // Not a directory, a pipe that would block, or a file too big for a path.
    let metadata = fs::metadata(file).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_POINTER_BYTES {
        return None;
    }
    let content = fs::read_to_string(file).ok()?;
    let path = content.strip_prefix(prefix)?.trim_end_matches(['\r', '\n']);
    fs::canonicalize(file.parent()?.join(path)).ok()
}

/// Hashes `hook`'s definition and every file in its program's directory.
pub fn bundle(hook: &Hook) -> Result<Bundle> {
    let fail = |message: String| Error::new(format!("Hook {}: {message}", hook.id));
    let program = &hook.program;
    if !fs::symlink_metadata(program).is_ok_and(|metadata| metadata.is_file()) {
        return Err(fail(format!(
            "its program {} is not a file",
            shown(program)
        )));
    }
    let root = program
        .parent()
        .ok_or_else(|| fail(format!("{} has no directory", shown(program))))?;
    // The directory itself, like everything in it, must not be a link
    // to somewhere else.
    if fs::symlink_metadata(root).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(fail(format!("{} is a symlink", shown(root))).with_hint(OWN_DIRECTORY_HINT));
    }
    let mut files = Vec::new();
    let mut bytes = 0;
    walk(root, Path::new(""), &mut files, &mut bytes)
        .map_err(|message| fail(message).with_hint(OWN_DIRECTORY_HINT))?;
    files.sort_by(|a, b| {
        a.0.as_os_str()
            .as_encoded_bytes()
            .cmp(b.0.as_os_str().as_encoded_bytes())
    });
    // Files may have grown since they were listed; the budget holds anyway.
    let mut remaining = MAX_BYTES;
    let mut contents = Vec::with_capacity(files.len());
    for (relative, executable) in &files {
        let path = root.join(relative);
        let mut content = Vec::new();
        fs::File::open(&path)
            .and_then(|file| {
                file.take(remaining.saturating_add(1))
                    .read_to_end(&mut content)
            })
            .map_err(|error| fail(format!("cannot read {}: {error}", shown(&path))))?;
        let length = u64::try_from(content.len()).expect("a length fits in 64 bits");
        remaining = remaining.checked_sub(length).ok_or_else(|| {
            fail(format!(
                "its directory {} holds more than {} MiB",
                shown(root),
                MAX_BYTES / 1024 / 1024
            ))
            .with_hint(OWN_DIRECTORY_HINT)
        })?;
        contents.push(BundleFile {
            relative: relative.as_os_str().as_encoded_bytes(),
            executable: *executable,
            content,
        });
    }
    let ops = hook.ops();
    let named = match &hook.origin {
        Origin::Project { checkout, .. } => in_main_checkout(program, checkout)?,
        Origin::Global => program.clone(),
    };
    let digest = digest(
        [
            hook.id.as_bytes(),
            ops.as_bytes(),
            hook.phase.name().as_bytes(),
            named.as_os_str().as_encoded_bytes(),
        ],
        &contents,
    );
    Ok(Bundle {
        files: files.into_iter().map(|(relative, _)| relative).collect(),
        digest,
    })
}

/// One file of a bundle, as the digest reads it.
struct BundleFile<'a> {
    /// Its path relative to the program's directory.
    relative: &'a [u8],
    executable: bool,
    content: Vec<u8>,
}

/// The lowercase hex SHA-256 of the format tag, the `definition` records
/// (ID, operations, phase, program) and each file's path, exec bit and
/// contents, every record framed with its length.
fn digest(definition: [&[u8]; 4], files: &[BundleFile<'_>]) -> String {
    let mut hasher = Sha256::new();
    frame(&mut hasher, DIGEST_FORMAT);
    for record in definition {
        frame(&mut hasher, record);
    }
    for file in files {
        frame(&mut hasher, file.relative);
        frame(&mut hasher, &[u8::from(file.executable)]);
        frame(&mut hasher, &file.content);
    }
    hex(&hasher.finalize())
}

/// One length-prefixed record.
fn frame(hasher: &mut Sha256, record: &[u8]) {
    let length = u64::try_from(record.len()).expect("a length fits in 64 bits");
    hasher.update(length.to_le_bytes());
    hasher.update(record);
}

/// Adds the regular files under `root.join(relative)` to `files`, with their
/// exec bits, failing on a symlink, a special file or a bundle over the caps.
fn walk(
    root: &Path,
    relative: &Path,
    files: &mut Vec<(PathBuf, bool)>,
    bytes: &mut u64,
) -> std::result::Result<(), String> {
    let dir = root.join(relative);
    let entries =
        fs::read_dir(&dir).map_err(|error| format!("cannot list {}: {error}", shown(&dir)))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot list {}: {error}", shown(&dir)))?;
        let relative = relative.join(entry.file_name());
        let path = root.join(&relative);
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("cannot read {}: {error}", shown(&path)))?;
        let kind = metadata.file_type();
        if kind.is_dir() {
            walk(root, &relative, files, bytes)?;
        } else if kind.is_file() {
            *bytes = bytes.saturating_add(metadata.len());
            files.push((relative, executable(&metadata)));
            if files.len() > MAX_FILES || *bytes > MAX_BYTES {
                return Err(format!(
                    "its directory {} holds more than {MAX_FILES} files or {} MiB",
                    shown(root),
                    MAX_BYTES / 1024 / 1024
                ));
            }
        } else if kind.is_symlink() {
            return Err(format!("{} is a symlink", shown(&path)));
        } else {
            return Err(format!("{} is not a regular file", shown(&path)));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_: &fs::Metadata) -> bool {
    false
}

/// `path` with control characters escaped, so a file name cannot hide or
/// rewrite lines of what the user reads.
pub fn shown(path: &Path) -> String {
    path.display().to_string().escape_debug().to_string()
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests;
