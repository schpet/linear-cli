use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use super::*;

fn credentials(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("linear").join("credentials.toml")
}

#[test]
fn the_lock_sits_beside_the_credentials_file_owner_only() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = credentials(&dir);
    let lock = StoreLock::acquire(&path, Duration::ZERO).expect("lock");
    let lock_file = lock_path(&path).expect("lock path");
    assert_eq!(lock_file, dir.path().join("linear/credentials.toml.lock"));
    assert!(lock_file.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode =
            |path: &Path| std::fs::metadata(path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode(&lock_file), 0o600);
        assert_eq!(mode(&dir.path().join("linear")), 0o700);
    }
    drop(lock);
    // Released on drop, and the file stays.
    let again = StoreLock::acquire(&path, Duration::ZERO).expect("lock again");
    drop(again);
    assert!(lock_file.is_file());
}

#[test]
fn two_holders_take_turns() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = credentials(&dir);
    let events = Arc::new(Mutex::new(Vec::new()));
    let (locked, wait) = mpsc::channel();
    let holder = {
        let path = path.clone();
        let events = Arc::clone(&events);
        std::thread::spawn(move || {
            let lock = StoreLock::acquire(&path, Duration::ZERO).expect("first lock");
            locked.send(()).expect("signal");
            std::thread::sleep(Duration::from_millis(300));
            events.lock().expect("events").push("first released");
            drop(lock);
        })
    };
    wait.recv().expect("first holder locked");
    let started = Instant::now();
    let second = StoreLock::acquire(&path, Duration::from_secs(30)).expect("second lock");
    events.lock().expect("events").push("second acquired");
    assert!(started.elapsed() >= Duration::from_millis(200));
    drop(second);
    holder.join().expect("holder thread");
    assert_eq!(
        *events.lock().expect("events"),
        ["first released", "second acquired"]
    );
}

#[test]
fn waiting_past_the_timeout_is_unavailable_and_names_the_lock() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = credentials(&dir);
    let _held = StoreLock::acquire(&path, Duration::ZERO).expect("lock");
    let started = Instant::now();
    let error = StoreLock::acquire(&path, Duration::from_millis(250)).expect_err("held");
    assert!(started.elapsed() >= Duration::from_millis(250));
    assert_eq!(error.exit_code(), 5);
    assert_eq!(error.failure(), Some(Failure::Unavailable));
    assert!(
        error
            .to_string()
            .contains(&lock_path(&path).expect("lock path").display().to_string()),
        "{error}"
    );
    assert!(
        error.to_string().contains("holding the credentials lock"),
        "{error}"
    );
}

#[test]
fn the_async_variant_waits_on_the_runtime_timer() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = credentials(&dir);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let held = StoreLock::acquire(&path, Duration::ZERO).expect("lock");
    let error = runtime
        .block_on(StoreLock::acquire_async(&path, Duration::from_millis(250)))
        .expect_err("held");
    assert_eq!(error.exit_code(), 5);
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(held);
    });
    runtime
        .block_on(StoreLock::acquire_async(&path, Duration::from_secs(30)))
        .expect("acquired once released");
    release.join().expect("release thread");
}

#[cfg(unix)]
#[test]
fn a_symlinked_credentials_file_locks_beside_its_target() {
    let dir = tempfile::tempdir().expect("temp dir");
    let real = dir.path().join("dotfiles");
    std::fs::create_dir(&real).expect("create dir");
    std::fs::write(real.join("credentials.toml"), "").expect("write");
    let link_dir = dir.path().join("config");
    std::fs::create_dir(&link_dir).expect("create dir");
    let link = link_dir.join("credentials.toml");
    std::os::unix::fs::symlink(real.join("credentials.toml"), &link).expect("symlink");
    let _lock = StoreLock::acquire(&link, Duration::ZERO).expect("lock");
    let expected = std::fs::canonicalize(&real)
        .expect("canonical")
        .join("credentials.toml.lock");
    assert_eq!(lock_path(&link).expect("lock path"), expected);
    assert!(expected.is_file());
    assert!(!link_dir.join("credentials.toml.lock").exists());
    // The target's own path takes the same lock.
    let error =
        StoreLock::acquire(&real.join("credentials.toml"), Duration::ZERO).expect_err("same lock");
    assert_eq!(error.exit_code(), 5);
}

#[cfg(unix)]
#[test]
fn a_symlink_in_place_of_the_lock_file_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = credentials(&dir);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("create dir");
    let elsewhere = dir.path().join("elsewhere");
    std::fs::write(&elsewhere, "").expect("write");
    std::os::unix::fs::symlink(&elsewhere, dir.path().join("linear/credentials.toml.lock"))
        .expect("symlink");
    let error = StoreLock::acquire(&path, Duration::ZERO).expect_err("symlink");
    assert!(error.to_string().contains("is a symlink"), "{error}");
}
