//! `markdown`, `completions` and `config` (configuration generation).
use crate::support::{Cli, MockLinear};

#[test]
fn markdown_prints_the_reference_offline() {
    // Offline commands never build a network client.
    let run = Cli::new()
        .env("HTTPS_PROXY", "http://proxy.example.invalid:3128")
        .env("SSL_CERT_FILE", "/missing/ca.pem")
        .run(&["markdown"]);
    run.success()
        .stdout_has("+++ [")
        .stdout_has("linear team members");
}

#[test]
fn completions_print_a_registration_script_for_every_shell() {
    let cli = Cli::new();
    for shell in ["bash", "zsh", "fish", "elvish", "powershell"] {
        let run = cli.run(&["completions", shell]);
        run.success()
            .stdout_has("COMPLETE")
            .stdout_has(shell)
            .stdout_has(env!("CARGO_BIN_EXE_linear"));
    }
}

#[test]
fn completions_register_under_a_custom_name() {
    let run = Cli::new().run(&["completions", "fish", "--name", "lin"]);
    run.success().stdout_has("--command lin ");
}

#[test]
fn completions_reject_unknown_shells_and_unsafe_names() {
    Cli::new().run(&["completions", "tcsh"]).usage_error();
    Cli::new()
        .run(&["completions", "bash", "--name", "x;rm"])
        .usage_error();
    Cli::new().run(&["completions"]).usage_error();
}

/// Candidates fish would get for the command line `words`, the last being
/// the word under the cursor.
fn fish_candidates(cli: &Cli, words: &[&str]) -> Vec<String> {
    let mut args = vec!["--", "linear"];
    args.extend(words);
    let run = cli.run(&args);
    run.success();
    run.stdout
        .lines()
        .map(|line| line.split('\t').next().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn completion_requests_reach_every_command_depth() {
    let cli = Cli::new().env("COMPLETE", "fish");
    let flags = fish_candidates(&cli, &["issue", "comment", "add", "--b"]);
    assert_eq!(flags, ["--body", "--body-file"]);
    let statuses = fish_candidates(&cli, &["issue", "agent-session", "list", "--status", ""]);
    assert!(
        statuses.contains(&"awaiting-input".to_owned()),
        "{statuses:?}"
    );
    let commands = fish_candidates(&cli, &["iss"]);
    assert_eq!(commands, ["issue"]);
}

#[test]
fn completions_offer_subcommand_names_not_their_short_aliases() {
    let cli = Cli::new().env("COMPLETE", "fish");
    let commands = fish_candidates(&cli, &[""]);
    for name in ["issue", "project", "document", "team", "user"] {
        assert!(commands.contains(&name.to_owned()), "{commands:?}");
    }
    for alias in ["i", "p", "doc", "docs", "t", "u", "init", "configure"] {
        assert!(!commands.contains(&alias.to_owned()), "{commands:?}");
    }
    let issue = fish_candidates(&cli, &["issue", ""]);
    assert!(issue.contains(&"mine".to_owned()), "{issue:?}");
    for alias in ["l", "q", "v", "d", "list"] {
        assert!(!issue.contains(&alias.to_owned()), "{issue:?}");
    }
    // The aliases still work.
    assert_eq!(fish_candidates(&cli, &["i", "vie"]), ["view"]);
}

#[test]
fn unknown_subcommands_suggest_real_names_only() {
    let run = Cli::new().run(&["isue"]);
    run.usage_error().stderr_has("'issue'");
    let run = Cli::new().run(&["--no-input", "issue", "mne"]);
    run.usage_error().stderr_has("'mine'");
    let run = Cli::new().run(&["issue", "lst"]);
    run.usage_error();
    for removed in ["'list'", "'l'"] {
        assert!(!run.stderr.contains(removed), "{run}");
    }
}

#[test]
fn unknown_flags_suggest_the_flag_rather_than_a_hidden_alias() {
    for typo in ["--confrm", "--forc"] {
        let run = Cli::new().run(&["issue", "delete", typo, "ENG-1"]);
        run.usage_error()
            .stderr_has("a similar argument exists: '--yes'");
        assert!(!run.stderr.contains("'--confirm'"), "{}", run.stderr);
        assert!(!run.stderr.contains("'--force'"), "{}", run.stderr);
    }
}

#[test]
fn completion_requests_skip_hidden_flags_and_configuration() {
    let cli = Cli::new()
        .env("COMPLETE", "fish")
        .file("cwd/.linear.toml", "issue_sort = \"sideways\"\n");
    let flags = fish_candidates(&cli, &["issue", "query", "--al"]);
    assert_eq!(flags, ["--all-teams"]);
}

#[test]
fn config_without_credentials_fails_before_any_request() {
    let api = MockLinear::start();
    Cli::new()
        .endpoint(&api)
        .run(&["config"])
        .auth_failure()
        .stderr_has("linear auth login");
    assert!(api.requests().is_empty());
}

#[test]
fn long_views_and_comment_lists_take_no_pager() {
    let cli = Cli::new();
    for command in [
        &["issue", "view"][..],
        &["issue", "mine"],
        &["issue", "comment", "list"],
        &["issue", "agent-session", "view"],
        &["project", "view"],
        &["project", "comment", "list"],
        &["document", "view"],
        &["document", "comment", "list"],
        &["initiative", "view"],
        &["initiative", "comment", "list"],
        &["cycle", "view"],
        &["milestone", "view"],
        &["release-note", "view"],
        &["template", "view"],
    ] {
        let mut args = command.to_vec();
        args.push("--help");
        cli.run(&args).success().stdout_has("--no-pager");
    }
}
