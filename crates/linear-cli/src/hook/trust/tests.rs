use std::fs;
use std::path::Path;

use super::*;
use crate::hook::{Op, Phase};

fn hook(dir: &Path) -> Hook {
    Hook {
        id: "intake".to_owned(),
        on: vec![Op::IssueCreate],
        phase: Phase::Check,
        program: dir.join("run"),
        origin: Origin::Project {
            config: dir.join("linear.toml"),
            checkout: dir.to_path_buf(),
        },
    }
}

fn digest(dir: &Path) -> String {
    bundle(&hook(dir)).expect("bundle").digest
}

#[test]
fn the_digest_covers_every_file_beside_the_program() {
    let dir = tempfile::tempdir().expect("temp dir");
    fs::write(dir.path().join("run"), "#!/bin/sh\n").expect("write");
    fs::create_dir(dir.path().join("lib")).expect("mkdir");
    fs::write(dir.path().join("lib/helper"), "one").expect("write");
    let before = bundle(&hook(dir.path())).expect("bundle");
    assert_eq!(
        before.files,
        [Path::new("lib/helper"), Path::new("run")].map(Path::to_path_buf)
    );
    fs::write(dir.path().join("lib/helper"), "two").expect("write");
    assert_ne!(digest(dir.path()), before.digest);
}

#[test]
fn records_are_framed_so_bytes_cannot_move_between_files() {
    let dir = tempfile::tempdir().expect("temp dir");
    fs::write(dir.path().join("run"), "").expect("write");
    let digest_of = |x: &str, y: &str| {
        fs::write(dir.path().join("x"), x).expect("write");
        fs::write(dir.path().join("y"), y).expect("write");
        digest(dir.path())
    };
    assert_ne!(digest_of("ab", "c"), digest_of("a", "bc"));
}

#[cfg(unix)]
#[test]
fn the_exec_bit_is_part_of_the_digest() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("temp dir");
    let helper = dir.path().join("helper");
    fs::write(dir.path().join("run"), "").expect("write");
    fs::write(&helper, "").expect("write");
    let before = digest(dir.path());
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).expect("chmod");
    assert_ne!(digest(dir.path()), before);
}

#[cfg(unix)]
#[test]
fn symlinks_in_the_bundle_are_refused_with_their_name_escaped() {
    let dir = tempfile::tempdir().expect("temp dir");
    fs::write(dir.path().join("run"), "").expect("write");
    std::os::unix::fs::symlink("/etc/hosts", dir.path().join("li\x1bnk")).expect("symlink");
    let error = bundle(&hook(dir.path())).err().expect("refused");
    let error = error.to_string();
    assert!(error.contains("li\\u{1b}nk is a symlink"), "{error}");
    assert!(!error.contains('\x1b'), "{error}");
}

/// A program's directory that is a link to another is refused like a link
/// inside it.
#[cfg(unix)]
#[test]
fn a_symlinked_program_directory_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let real = dir.path().join("real");
    fs::create_dir(&real).expect("mkdir");
    fs::write(real.join("run"), "").expect("write");
    let link = dir.path().join("hooks");
    std::os::unix::fs::symlink(&real, &link).expect("symlink");
    let error = bundle(&hook(&link)).err().expect("refused").to_string();
    assert!(
        error.contains(&format!("{} is a symlink", link.display())),
        "{error}"
    );
}

/// The digest of fixed records, so a change to the framing, the order or
/// the format tag shows up here; it would reset every approval.
#[test]
fn the_digest_format_is_pinned() {
    let files = [
        BundleFile {
            relative: b"lib/helper",
            executable: false,
            content: b"one".to_vec(),
        },
        BundleFile {
            relative: b"run",
            executable: true,
            content: b"#!/bin/sh\n".to_vec(),
        },
    ];
    let definition: [&[u8]; 4] = [
        b"intake",
        b"issue.create, issue.update",
        b"check",
        b"/repo/.linear/hooks/intake/run",
    ];
    assert_eq!(
        super::digest(definition, &files),
        "34a34b9cbec068f1f867c0383f43b2d2ce3f072d5c3fb4d387f6b929285c4e64"
    );
    // The tag leads: the same records without it hash differently.
    let mut untagged = Sha256::new();
    for record in definition {
        frame(&mut untagged, record);
    }
    for file in &files {
        frame(&mut untagged, file.relative);
        frame(&mut untagged, &[u8::from(file.executable)]);
        frame(&mut untagged, &file.content);
    }
    assert_ne!(super::digest(definition, &files), hex(&untagged.finalize()));
}
