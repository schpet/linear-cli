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

/// A canonical temporary directory holding `files`, whose parents are made.
fn tree(files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = fs::canonicalize(dir.path()).expect("canonical");
    for (path, content) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        fs::write(path, content).expect("write");
    }
    (dir, root)
}

#[test]
fn a_worktree_of_a_bare_repository_shares_its_decisions() {
    let (_dir, root) = tree(&[
        ("wt/.git", "gitdir: ../repo.git/worktrees/wt\n"),
        ("repo.git/HEAD", ""),
        ("repo.git/worktrees/wt/commondir", "../..\n"),
        ("repo.git/worktrees/wt/gitdir", "../../../wt/.git\n"),
    ]);
    assert_eq!(main_checkout(&root.join("wt")), root.join("repo.git"));
}

/// Only the repository can say which directories are its worktrees.
#[test]
fn a_git_pointer_the_repository_does_not_return_is_ignored() {
    let (_dir, root) = tree(&[
        ("wt/.git", "gitdir: ../main/.git/worktrees/wt\n"),
        ("main/.git/worktrees/wt/commondir", "../..\n"),
        ("main/.git/worktrees/wt/gitdir", "../../../../wt/.git\n"),
        // Names a real worktree's directory, which names `wt`.
        ("copy/.git", "gitdir: ../main/.git/worktrees/wt\n"),
        // Brings its own directory, which names the repository.
        ("own/.git", "gitdir: worktrees/own\n"),
        ("own/worktrees/own/commondir", "../../../main/.git\n"),
        ("own/worktrees/own/gitdir", "../../.git\n"),
        // Is registered only by files tracked in the main checkout.
        ("tracked/.git", "gitdir: ../main/worktrees/tracked\n"),
        ("main/HEAD", ""),
        ("main/worktrees/tracked/commondir", "../..\n"),
        ("main/worktrees/tracked/gitdir", "../../../tracked/.git\n"),
        // A submodule's directory has neither pointer.
        ("main/sub/.git", "gitdir: ../.git/modules/sub\n"),
        ("main/.git/modules/sub/HEAD", ""),
    ]);
    assert_eq!(main_checkout(&root.join("wt")), root.join("main"));
    for own in ["main", "copy", "own", "tracked", "main/sub"] {
        assert_eq!(main_checkout(&root.join(own)), root.join(own), "{own}");
    }
}

#[test]
fn a_jj_workspace_shares_the_decisions_of_its_original() {
    let (_dir, root) = tree(&[
        ("main/.jj/repo/store/type", "git"),
        // Newer versions of jj write a relative path.
        ("relative/.jj/repo", "../../main/.jj/repo"),
        // The original is colocated with a git worktree.
        ("wt/.jj/repo/store/type", "git"),
        ("wt/.git", "gitdir: ../git/.git/worktrees/wt\n"),
        ("git/.git/worktrees/wt/commondir", "../..\n"),
        ("git/.git/worktrees/wt/gitdir", "../../../../wt/.git\n"),
        ("chained/.jj/repo", "../../wt/.jj/repo"),
        // A git clone of a repository with a committed `.jj`.
        ("clone/.git/HEAD", ""),
        ("clone/.jj/repo", "../../main/.jj/repo"),
        ("gone/.jj/repo", "../../removed/.jj/repo"),
        // Names an added workspace rather than an original.
        ("indirect/.jj/repo", "../../relative/.jj/repo"),
    ]);
    let absolute = root.join("absolute/.jj");
    fs::create_dir_all(&absolute).expect("mkdir");
    let repo = root.join("main/.jj/repo");
    fs::write(absolute.join("repo"), repo.to_str().expect("UTF-8")).expect("write");
    for (checkout, main) in [
        ("main", "main"),
        ("relative", "main"),
        ("absolute", "main"),
        ("chained", "git"),
        ("clone", "clone"),
        ("gone", "gone"),
        ("indirect", "indirect"),
    ] {
        assert_eq!(
            main_checkout(&root.join(checkout)),
            root.join(main),
            "{checkout}"
        );
    }
}
