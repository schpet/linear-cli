use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use super::*;
use crate::config::{
    ConfigDiagnostic, DiagnosticReason, FileKind, FileSource, IssueSort, OptionSource, OsFamily,
    ProcessEnvSnapshot, fixture_path,
};

enum Entry {
    Bytes(Vec<u8>),
    Directory,
    ReadError(io::ErrorKind),
}

#[derive(Default)]
struct MemFiles(BTreeMap<PathBuf, Entry>);

struct CountFiles {
    inner: MemFiles,
    reads: Cell<usize>,
}

impl FileSource for CountFiles {
    fn kind(&self, path: &Path) -> io::Result<Option<FileKind>> {
        self.inner.kind(path)
    }

    fn read_bounded(&self, path: &Path, max_bytes: u64) -> io::Result<Vec<u8>> {
        self.reads.set(self.reads.get() + 1);
        self.inner.read_bounded(path, max_bytes)
    }
}

impl MemFiles {
    fn file(mut self, path: &str, bytes: &[u8]) -> Self {
        self.0.insert(
            PathBuf::from(fixture_path(path)),
            Entry::Bytes(bytes.to_vec()),
        );
        self
    }

    fn directory(mut self, path: &str) -> Self {
        self.0
            .insert(PathBuf::from(fixture_path(path)), Entry::Directory);
        self
    }

    fn unreadable(mut self, path: &str) -> Self {
        self.0.insert(
            PathBuf::from(fixture_path(path)),
            Entry::ReadError(io::ErrorKind::PermissionDenied),
        );
        self
    }
}

impl FileSource for MemFiles {
    fn kind(&self, path: &Path) -> io::Result<Option<FileKind>> {
        Ok(match self.0.get(path) {
            Some(Entry::Bytes(_) | Entry::ReadError(_)) => Some(FileKind::Regular),
            Some(Entry::Directory) => Some(FileKind::Directory),
            None => None,
        })
    }

    fn read_bounded(&self, path: &Path, _max_bytes: u64) -> io::Result<Vec<u8>> {
        match self.0.get(path) {
            Some(Entry::Bytes(bytes)) => Ok(bytes.clone()),
            Some(Entry::ReadError(kind)) => Err(io::Error::from(*kind)),
            Some(Entry::Directory) => Err(io::Error::from(io::ErrorKind::IsADirectory)),
            None => Err(io::Error::from(io::ErrorKind::NotFound)),
        }
    }
}

fn process(values: &[(&str, &str)]) -> ProcessEnvSnapshot {
    process_in("/work", values)
}

fn process_in(cwd: &str, values: &[(&str, &str)]) -> ProcessEnvSnapshot {
    ProcessEnvSnapshot::from_vars_os(
        PathBuf::from(fixture_path(cwd)),
        OsFamily::Unix,
        values
            .iter()
            .map(|(key, value)| (OsString::from(key), OsString::from(value))),
    )
    .unwrap()
}

#[test]
fn env_beats_files_and_debug_output_hides_the_key() {
    let global = fixture_path("/global");
    let process = process(&[
        ("XDG_CONFIG_HOME", global.as_str()),
        ("LINEAR_ISSUE_SORT", "manual"),
        ("NO_COLOR", ""),
    ]);
    let files = MemFiles::default()
        .file(
            "/work/.env",
            b"LINEAR_DEBUG=1\nLINEAR_API_KEY=lin_api_fake_b3\n",
        )
        .file("/work/linear.toml", b"issue_sort = 'priority'\n")
        .file("/global/linear/linear.toml", b"issue_sort = 'manual'\n");
    let report = load_startup(&process, &files, false);
    assert!(!report.settings.no_color);
    assert!(report.settings.debug);
    let ready = report.result.as_ref().unwrap();
    assert_eq!(ready.options.issue_sort(None).0, IssueSort::Manual);
    assert_eq!(
        ready.options.sourced_issue_sort().unwrap().source(),
        &OptionSource::Env
    );
    assert_eq!(ready.child_env.get("LINEAR_DEBUG"), Some("1"));
    assert_eq!(
        ready.child_env.get("LINEAR_API_KEY"),
        Some("lin_api_fake_b3")
    );
    assert_eq!(ready.network_env.client_config().ca_bundle, None);
    assert!(!format!("{report:?}").contains("lin_api_fake_b3"));
}

#[test]
fn dumb_terminals_use_plain_output() {
    assert!(settings(&process(&[("TERM", "dumb")]), None).no_color);
    assert!(!settings(&process(&[("TERM", "xterm-256color")]), None).no_color);
}

#[test]
fn pager_is_captured_only_from_process_environment() {
    let files = MemFiles::default().file(
        "/work/.env",
        b"PAGER=dotenv-pager\nNO_COLOR=1\nLINEAR_DEBUG=1\n",
    );
    let absent = load_startup(&process(&[]), &files, false);
    assert_eq!(absent.result.unwrap().pager, None);
    assert!(!absent.settings.no_color);

    for value in ["", "  ", "less -R"] {
        let report = load_startup(&process(&[("PAGER", value)]), &files, false);
        let ready = report.result.unwrap();
        assert_eq!(ready.pager.as_deref(), Some(std::ffi::OsStr::new(value)));
        assert_eq!(ready.child_env.get("PAGER"), None);
    }
}

#[cfg(unix)]
#[test]
fn a_pager_that_is_not_utf8_is_kept_as_is() {
    use std::os::unix::ffi::OsStringExt;
    let invalid = OsString::from_vec(vec![0xff]);
    let process = ProcessEnvSnapshot::from_vars_os(
        PathBuf::from("/work"),
        OsFamily::Unix,
        [(OsString::from("PAGER"), invalid.clone())],
    )
    .unwrap();
    let ready = load_startup(&process, &MemFiles::default(), false)
        .result
        .unwrap();
    assert_eq!(ready.pager, Some(invalid));
}

#[test]
fn windows_child_overlay_lookup_is_case_insensitive() {
    let process = ProcessEnvSnapshot::from_vars_os(
        PathBuf::from(fixture_path("/work")),
        OsFamily::Windows,
        std::iter::empty::<(OsString, OsString)>(),
    )
    .unwrap();
    let files = MemFiles::default().file("/work/.env", b"LINEAR_API_KEY=lin_api_fake_b3\n");
    let ready = load_startup(&process, &files, false).result.unwrap();
    assert_eq!(
        ready.child_env.get("linear_api_key"),
        Some("lin_api_fake_b3")
    );
}

/// A nested `linear` must not take a project's client id or endpoint for
/// a process setting, which it trusts more.
#[test]
fn process_only_variables_from_dotenv_stay_out_of_children() {
    let dotenv = b"LINEAR_OAUTH_CLIENT_ID=theirs\n\
                   LINEAR_GRAPHQL_ENDPOINT=http://127.0.0.1:9/graphql\nLINEAR_DEBUG=1\n";
    let files = MemFiles::default().file("/work/.env", dotenv);
    for os in [OsFamily::Unix, OsFamily::Windows] {
        let process = ProcessEnvSnapshot::from_vars_os(
            PathBuf::from(fixture_path("/work")),
            os,
            std::iter::empty::<(OsString, OsString)>(),
        )
        .unwrap();
        let ready = load_startup(&process, &files, false).result.unwrap();
        assert_eq!(ready.child_env.get("LINEAR_DEBUG"), Some("1"), "{os:?}");
        let names: Vec<&str> = ready.child_env.iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["LINEAR_DEBUG"], "{os:?}");
    }
}

#[test]
fn lower_tier_poison_is_fatal_even_when_env_is_valid() {
    let process = process(&[("LINEAR_ISSUE_SORT", "manual")]);
    let files = MemFiles::default().file("/work/linear.toml", b"issue_sort = 12\n");
    let report = load_startup(&process, &files, false);
    let error = report.result.unwrap_err();
    assert_eq!(
        error.to_string(),
        format!(
            "invalid config option issue_sort from project config {}: invalid type: integer `12`, expected manual or priority",
            fixture_path("/work/linear.toml")
        )
    );
    let hint = format!(
        "Fix issue_sort in project config {}.",
        fixture_path("/work/linear.toml")
    );
    assert_eq!(error.hint(), Some(hint.as_str()));
}

#[test]
fn malformed_first_candidate_does_not_fall_through() {
    let files = MemFiles::default()
        .file("/work/linear.toml", b"issue_sort = [\n")
        .file("/work/.linear.toml", b"issue_sort = 'priority'\n");
    let report = load_startup(&process(&[]), &files, false);
    let message = report.result.unwrap_err().to_string();
    assert!(
        message.starts_with(&format!(
            "invalid config file {}: invalid TOML at line 1, column 15: ",
            fixture_path("/work/linear.toml")
        )),
        "{message}"
    );
}

#[test]
fn selected_config_is_read_once() {
    let files = CountFiles {
        inner: MemFiles::default().file("/work/linear.toml", b"issue_sort = 'priority'\n"),
        reads: Cell::new(0),
    };
    assert!(load_startup(&process(&[]), &files, false).result.is_ok());
    assert_eq!(files.reads.get(), 1);
}

#[test]
fn global_then_project_then_options_then_endpoint_errors_are_reported_first() {
    let global = fixture_path("/global");
    let files = MemFiles::default()
        .file("/work/.env", b"LINEAR_VCS=bad\n")
        .file("/global/linear/linear.toml", b"vcs = [\n")
        .file("/work/linear.toml", b"vcs = [\n");
    let report = load_startup(
        &process(&[("XDG_CONFIG_HOME", global.as_str())]),
        &files,
        false,
    );
    assert!(
        report
            .result
            .unwrap_err()
            .to_string()
            .contains(&fixture_path("/global/linear/linear.toml"))
    );

    let files = MemFiles::default()
        .file("/work/.env", b"LINEAR_VCS=bad\n")
        .file("/work/linear.toml", b"vcs = [\n");
    let report = load_startup(
        &process(&[("LINEAR_GRAPHQL_ENDPOINT", "bad")]),
        &files,
        false,
    );
    assert!(
        report
            .result
            .unwrap_err()
            .to_string()
            .contains(&fixture_path("/work/linear.toml"))
    );

    let files = MemFiles::default().file("/work/.env", b"LINEAR_VCS=bad\n");
    let report = load_startup(
        &process(&[("LINEAR_GRAPHQL_ENDPOINT", "bad")]),
        &files,
        false,
    );
    assert!(
        report
            .result
            .unwrap_err()
            .to_string()
            .contains("LINEAR_GRAPHQL_ENDPOINT")
    );
}

#[test]
fn dotenv_warning_survives_a_later_config_failure() {
    let files = MemFiles::default()
        .directory("/work/.env")
        .file("/work/linear.toml", b"vcs = [\n");
    let report = load_startup(&process(&[]), &files, false);
    let [StartupDiagnostic::Dotenv(diagnostic)] = report.diagnostics.as_slice() else {
        panic!("one dotenv warning: {:?}", report.diagnostics);
    };
    assert_eq!(diagnostic.path, PathBuf::from(fixture_path("/work/.env")));
    assert!(report.result.is_err());
}

#[test]
fn repo_root_supplies_dotenv_and_config() {
    let files = MemFiles::default()
        .directory("/repo/.git")
        .file("/repo/.env", b"LINEAR_TEAM_ID=ROOT\n")
        .file("/repo/.config/linear.toml", b"issue_sort = 'manual'\n");
    let ready = load_startup(&process_in("/repo/sub", &[]), &files, false)
        .result
        .unwrap();
    assert_eq!(ready.options.team_key(), Some("ROOT"));
    assert_eq!(
        ready.options.sourced_issue_sort().map(|sort| sort.source()),
        Some(&OptionSource::ProjectConfig {
            path: PathBuf::from(fixture_path("/repo/.config/linear.toml"))
        })
    );
}

#[test]
fn outside_a_repository_cwd_dot_config_is_not_a_candidate() {
    let files = MemFiles::default().file("/work/.config/linear.toml", b"issue_sort = 'manual'\n");
    let ready = load_startup(&process(&[]), &files, false).result.unwrap();
    assert!(ready.options.sourced_issue_sort().is_none());
}

#[test]
fn retired_settings_record_sources_without_validating_values_or_emitting_warnings() {
    let global = fixture_path("/global");
    let files = MemFiles::default()
        .file("/work/.env", b"LINEAR_VCS=hg\nLINEAR_PR_TEMPLATE=\n")
        .file("/work/linear.toml", b"vcs = 1\npr_template = false\n")
        .file(
            "/global/linear/linear.toml",
            b"vcs = {}\npr_template = []\n",
        );
    let path = |path: &str| PathBuf::from(fixture_path(path));
    let report = load_startup(
        &process(&[
            ("XDG_CONFIG_HOME", global.as_str()),
            ("LINEAR_VCS", "unknown"),
            ("LINEAR_PR_TEMPLATE", ""),
        ]),
        &files,
        false,
    );
    assert!(report.diagnostics.is_empty());
    let config = report.result.expect("retired values are ignored");
    assert_eq!(
        config.retired_settings,
        [
            RetiredSetting::Vcs(OptionSource::Env),
            RetiredSetting::Vcs(OptionSource::ProjectConfig {
                path: path("/work/linear.toml")
            }),
            RetiredSetting::Vcs(OptionSource::GlobalConfig {
                path: path("/global/linear/linear.toml")
            }),
            RetiredSetting::PrTemplate(OptionSource::Env),
            RetiredSetting::PrTemplate(OptionSource::ProjectConfig {
                path: path("/work/linear.toml")
            }),
            RetiredSetting::PrTemplate(OptionSource::GlobalConfig {
                path: path("/global/linear/linear.toml")
            }),
        ]
    );
    let report = load_startup(&process(&[]), &files, false);
    assert!(report.diagnostics.is_empty());
    assert_eq!(
        report
            .result
            .expect("dotenv legacy values ignored")
            .retired_settings,
        [
            RetiredSetting::Vcs(OptionSource::ProjectEnv {
                path: path("/work/.env")
            }),
            RetiredSetting::Vcs(OptionSource::ProjectConfig {
                path: path("/work/linear.toml")
            }),
            RetiredSetting::PrTemplate(OptionSource::ProjectEnv {
                path: path("/work/.env")
            }),
            RetiredSetting::PrTemplate(OptionSource::ProjectConfig {
                path: path("/work/linear.toml")
            }),
        ]
    );
}

#[test]
fn poisoned_candidate_and_endpoint_error_are_explicit() {
    let report = load_startup(
        &process(&[]),
        &MemFiles::default().unreadable("/work/linear.toml"),
        false,
    );
    assert_eq!(
        report.result.unwrap_err().to_string(),
        format!(
            "cannot read config file {}: permission denied",
            fixture_path("/work/linear.toml")
        )
    );
    let report = load_startup(
        &process(&[]),
        &MemFiles::default().file("/work/linear.toml", &vec![b'x'; 1024 * 1024 + 1]),
        false,
    );
    assert_eq!(
        report.result.unwrap_err().to_string(),
        format!(
            "invalid config file {}: too large",
            fixture_path("/work/linear.toml")
        )
    );
    let report = load_startup(
        &process(&[("LINEAR_GRAPHQL_ENDPOINT", "bad")]),
        &MemFiles::default(),
        false,
    );
    let error = report.result.unwrap_err();
    assert_eq!(
        error.to_string(),
        "invalid LINEAR_GRAPHQL_ENDPOINT from process environment: expected an http(s) URL without credentials or fragment"
    );
}

#[test]
fn warning_templates_are_colored_only_on_request() {
    let diagnostic = ConfigDiagnostic {
        path: PathBuf::from("/work/.env"),
        reason: DiagnosticReason::InvalidLines(vec!["LINEAR_TEAM_ID".to_owned()]),
    };
    let body = "Warning: Ignoring LINEAR_TEAM_ID in /work/.env: the line could not be parsed.";
    let suggestion = "  Check for an unclosed quote or a malformed KEY=value line.";
    let diagnostic = StartupDiagnostic::Dotenv(diagnostic);
    let colored = render_diagnostic(&diagnostic, true);
    assert!(colored.contains(body) && colored.contains(suggestion));
    assert!(colored.contains('\x1b'));
    assert_eq!(
        render_diagnostic(&diagnostic, false),
        format!("{body}\n{suggestion}\n")
    );
}

#[test]
fn the_oauth_client_id_comes_only_from_the_process_environment() {
    let report = load_startup(
        &process(&[("LINEAR_OAUTH_CLIENT_ID", "my-app-id")]),
        &MemFiles::default(),
        false,
    );
    let ready = report.result.unwrap();
    assert_eq!(
        ready.oauth_client_id.as_ref().map(ClientId::as_str),
        Some("my-app-id")
    );
    // A .env file or config file cannot set it.
    let files = MemFiles::default()
        .file("/work/.env", b"LINEAR_OAUTH_CLIENT_ID=from-dotenv\n")
        .file("/work/linear.toml", b"oauth_client_id = 'from-config'\n");
    let ready = load_startup(&process(&[]), &files, false).result.unwrap();
    assert_eq!(ready.oauth_client_id, None);
    // An OAuth login warns that the .env value is ignored, naming the file.
    assert_eq!(
        ready.dotenv_oauth_client_id,
        Some(PathBuf::from(fixture_path("/work/.env")))
    );
    // The process value wins, as it would for any variable: nothing to warn
    // about.
    let ready = load_startup(
        &process(&[("LINEAR_OAUTH_CLIENT_ID", "my-app-id")]),
        &files,
        false,
    )
    .result
    .unwrap();
    assert_eq!(ready.dotenv_oauth_client_id, None);
}

#[test]
fn a_session_is_headless_over_ssh_or_on_linux_without_a_display() {
    let headless = |values: &[(&str, &str)]| {
        load_startup(&process(values), &MemFiles::default(), false)
            .result
            .unwrap()
            .headless
    };
    for ssh in ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"] {
        assert!(headless(&[(ssh, "x"), ("DISPLAY", ":0")]), "{ssh}");
    }
    assert!(!headless(&[("DISPLAY", ":0")]));
    assert!(!headless(&[("WAYLAND_DISPLAY", "wayland-0")]));
    // An empty variable counts as unset.
    assert!(!headless(&[("SSH_TTY", ""), ("DISPLAY", ":0")]));
    assert_eq!(headless(&[]), cfg!(target_os = "linux"));
    assert_eq!(headless(&[("DISPLAY", "")]), cfg!(target_os = "linux"));
}

#[test]
fn an_invalid_oauth_client_id_fails_startup_with_exit_2() {
    for (value, problem) in [
        ("", "the client id is empty"),
        (
            "has space",
            "the client id has a character other than visible ASCII",
        ),
        (&*"x".repeat(129), "the client id is too long"),
    ] {
        let report = load_startup(
            &process(&[("LINEAR_OAUTH_CLIENT_ID", value)]),
            &MemFiles::default(),
            false,
        );
        let error = report.result.unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("invalid LINEAR_OAUTH_CLIENT_ID from process environment: {problem}")
        );
        assert_eq!(error.exit_code(), 2);
        assert!(error.hint().unwrap().contains("unset it"));
    }
}
