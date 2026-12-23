//! Pre-write hooks: `[hooks.<id>]` programs that check or rewrite a write, and
//! `hook trust`.
use serde_json::{Value, json};

use crate::issue_comment::file_upload;
use crate::issue_vcs::git_setup;
use crate::support::{Cli, MockLinear};
use crate::team::resolved;

const PROJECT_CONFIG: &str = "cwd/.linear.toml";
const GLOBAL_CONFIG: &str = "home/.config/linear/linear.toml";
const PROJECT_ID: &str = "85d3dad6-136e-49ff-9593-33dc4b22b5ee";
const PARENT: &str = "c0000000-0000-4000-8000-0000000000a1";

/// A hook body that saves the envelope it reads to `home/<name>.json`,
/// then runs `then` with the envelope on stdin.
fn saving(name: &str, then: &str) -> String {
    format!("cat > \"$HOME/{name}.json\"\n{{ {then}\n}} < \"$HOME/{name}.json\"")
}

/// The envelope the hook saved by [`saving`] received.
fn seen(cli: &Cli, name: &str) -> Value {
    serde_json::from_str(&cli.read(&format!("home/{name}.json"))).expect("envelope is JSON")
}

/// A rewrite that appends `text` to a comment's body or an issue's
/// description, if the write sends one. The test texts hold no escaped quotes.
fn appending(text: &str) -> String {
    format!(r#"sed -E 's/"(body|description)":"([^"]*)"/"\1":"\2{text}"/'"#)
}

/// A comment rewrite hook `credit` in the global config.
const CREDIT: &str = "[hooks.credit]\non = [\"comment.create\"]\nrewrite = \"~/credit/run\"\n";

/// A rewrite hook `credit` on comments and new issues in the global config.
const CREDIT_BOTH: &str =
    "[hooks.credit]\non = [\"issue.create\", \"comment.create\"]\nrewrite = \"~/credit/run\"\n";

fn created_issue() -> Value {
    json!({ "issueCreate": { "success": true, "issue": {
        "id": "issue-new-id", "identifier": "ENG-7", "title": "Plain",
        "url": "https://linear.app/acme/issue/ENG-7/plain", "team": { "key": "ENG" }
    } } })
}

fn created_comment() -> Value {
    json!({ "commentCreate": { "success": true, "comment": {
        "id": "comment-new", "url": "https://linear.app/acme/comment-new"
    } } })
}

/// `issue comment add ENG-1 --body Hi` followed by `extra`.
fn comment_add<'a>(extra: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["issue", "comment", "add", "ENG-1", "--body", "Hi"];
    args.extend_from_slice(extra);
    args
}

fn sent(api: &MockLinear, operation: &str) -> bool {
    api.operations().contains(&operation.to_owned())
}

/// Approves project hook `id` on a terminal.
fn trust(cli: &Cli, id: &str) {
    cli.run_tty(&["hook", "trust", id], &[("Run this hook", "\r")])
        .success()
        .stdout_has(&format!("✓ Approved hook {id}"));
}

const CREATE: [&str; 5] = ["issue", "create", "--no-interactive", "-t", "Plain"];

fn create_api() -> MockLinear {
    let api = MockLinear::start();
    // The refused create resolves the team too.
    api.on("ResolveTeam", resolved("team-eng-id", "ENG", "Engineering"))
        .on("ResolveTeam", resolved("team-eng-id", "ENG", "Engineering"))
        .on("CreateIssue", created_issue());
    api
}

#[test]
fn a_project_check_refuses_issue_create_and_an_accepting_one_sees_the_envelope() {
    let api = create_api();
    let cli = Cli::for_api(&api)
        .env("LINEAR_TEAM_ID", "ENG")
        .file(
            PROJECT_CONFIG,
            "[hooks.intake]\non = [\"issue.create\"]\ncheck = \"hooks/intake/run\"\n",
        )
        .script(
            "cwd/hooks/intake/run",
            &saving(
                "intake",
                "printf 'Add an Area label\\n\\033[31mand a type\\n' >&2; exit 2",
            ),
        );
    trust(&cli, "intake");
    cli.run(&CREATE).refused().stderr_has(
        "hook intake refused the write\nintake: Add an Area label\nintake: [31mand a type",
    );
    assert!(!sent(&api, "CreateIssue"));

    let cli = cli.script("cwd/hooks/intake/run", &saving("intake", "exit 0"));
    trust(&cli, "intake");
    cli.run(&CREATE).success().stdout_has("ENG-7");
    let envelope = seen(&cli, "intake");
    assert_eq!(envelope["v"], 1);
    assert_eq!(envelope["op"], "issue.create");
    assert_eq!(envelope["workspace"], Value::Null);
    assert_eq!(envelope["input"], api.variables("CreateIssue")["input"]);
}

#[test]
fn every_refusing_check_is_reported_and_an_update_check_sees_the_issue_id() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api)
        .file(
            GLOBAL_CONFIG,
            "[hooks.b]\non = [\"issue.update\"]\ncheck = \"~/b/run\"\n\
             [hooks.a]\non = [\"issue.update\"]\ncheck = \"~/a/run\"\n",
        )
        .script("home/a/run", &saving("a", "echo 'no estimate' >&2; exit 2"))
        .script("home/b/run", &saving("b", "exit 2"));
    cli.run(&["issue", "update", "ENG-1", "--estimate", "3"])
        .refused()
        .stderr_has("hooks a, b refused the write\na: no estimate\nb: (no reason given)");
    assert!(!sent(&api, "UpdateIssue"));
    assert_eq!(
        seen(&cli, "a"),
        json!({ "v": 1, "op": "issue.update", "workspace": null, "id": "ENG-1",
                "input": { "estimate": 3 } })
    );
    assert_eq!(seen(&cli, "a"), seen(&cli, "b"));
}

#[test]
fn global_rewrites_compose_in_id_order_on_every_comment_target() {
    let api = MockLinear::start();
    api.on("GetIssueId", json!({ "issue": { "id": "issue-1-id" } }))
        .on(
            "GetReplyParent",
            json!({ "comment": {
                "parentId": null, "issueId": "issue-1-id", "projectId": null,
                "initiativeId": null, "documentContentId": null
            } }),
        )
        .on("AddComment", created_comment())
        .on("AddComment", created_comment());
    let cli = Cli::for_api(&api)
        .file(
            GLOBAL_CONFIG,
            "[hooks.second]\non = [\"comment.create\"]\nrewrite = \"~/second/run\"\n\
             [hooks.first]\non = [\"comment.create\"]\nrewrite = \"~/first/run\"\n\
             [hooks.last]\non = [\"comment.create\"]\ncheck = \"~/last/run\"\n",
        )
        .script("home/first/run", &appending(" (1)"))
        .script("home/second/run", &saving("second", &appending(" (2)")))
        .script("home/last/run", &saving("last", "exit 0"));
    cli.run(&comment_add(&["--reply-to", PARENT])).success();
    assert_eq!(
        api.variables("AddComment"),
        json!({ "input": { "body": "Hi (1) (2)", "parentId": PARENT, "issueId": "ENG-1" } })
    );
    assert_eq!(seen(&cli, "second")["input"]["body"], "Hi (1)");
    assert_eq!(seen(&cli, "last")["input"]["body"], "Hi (1) (2)");

    cli.run(&["project", "comment", "add", PROJECT_ID, "--body", "Hey"])
        .success();
    let last = api.requests().into_iter().last().expect("AddComment");
    assert_eq!(
        last.variables,
        json!({ "input": { "body": "Hey (1) (2)", "projectId": PROJECT_ID } })
    );
}

/// A key a rewrite leaves out stays as the command built it, and printing
/// nothing, or the same write, leaves the body untouched. The text is sent
/// exactly as a hook prints it.
#[test]
fn a_rewrite_keeps_what_it_leaves_out_or_prints_unchanged() {
    let api = MockLinear::start();
    api.on("GetIssueId", json!({ "issue": { "id": "issue-1-id" } }))
        .on(
            "GetReplyParent",
            json!({ "comment": {
                "parentId": null, "issueId": "issue-1-id", "projectId": null,
                "initiativeId": null, "documentContentId": null
            } }),
        )
        .on("AddComment", created_comment());
    let cli = Cli::for_api(&api).file(GLOBAL_CONFIG, CREDIT).script(
        "home/credit/run",
        "printf '%s\\n' '{\"input\":{\"body\":\"Short  \\n\"}}'",
    );
    cli.run(&comment_add(&["--reply-to", PARENT])).success();
    assert_eq!(
        api.variables("AddComment"),
        json!({ "input": { "body": "Short  \n", "parentId": PARENT, "issueId": "ENG-1" } })
    );

    for script in ["exit 0", "cat"] {
        api.on("AddComment", created_comment());
        let run = Cli::for_api(&api)
            .file(GLOBAL_CONFIG, CREDIT)
            .script("home/credit/run", script)
            .run(&["issue", "comment", "add", "ENG-1", "--body", " Hi \n\n"]);
        run.success();
        let last = api.requests().into_iter().last().expect("AddComment");
        assert_eq!(
            last.variables,
            json!({ "input": { "body": " Hi \n\n", "issueId": "ENG-1" } }),
            "{script}"
        );
    }
}

/// One rewrite credits comments and new issues; the checks see the credited
/// description, and the preview is the write that is sent.
#[test]
fn a_rewrite_replaces_a_new_issues_description_and_checks_see_it() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api)
        .env("LINEAR_TEAM_ID", "ENG")
        .env("LINEAR_ISSUE_CREATE_ASSIGN_SELF", "never")
        .file(
            GLOBAL_CONFIG,
            &format!(
                "{CREDIT_BOTH}[hooks.gate]\non = [\"issue.create\"]\ncheck = \"~/gate/run\"\n"
            ),
        )
        .script("home/credit/run", &appending(" -- credit"))
        .script("home/gate/run", &saving("gate", "exit 0"));
    let args = [
        "issue",
        "create",
        "--no-interactive",
        "-t",
        "Plain",
        "-d",
        "Steps",
    ];
    api.on("ResolveTeam", resolved("team-eng-id", "ENG", "Engineering"));
    let preview = cli.run(&[&args[..], &["--dry-run"]].concat());
    preview.success();
    assert!(!sent(&api, "CreateIssue"));
    let preview: Value = serde_json::from_str(&preview.stdout).expect("envelope");

    api.on("ResolveTeam", resolved("team-eng-id", "ENG", "Engineering"))
        .on("CreateIssue", created_issue());
    cli.run(&args).success();
    let input = api.variables("CreateIssue")["input"].clone();
    assert_eq!(input["description"], "Steps -- credit");
    assert_eq!(preview["input"], input);
    assert_eq!(seen(&cli, "gate")["input"], input);

    api.on("AddComment", created_comment());
    cli.run(&comment_add(&[])).success();
    assert_eq!(api.variables("AddComment")["input"]["body"], "Hi -- credit");
}

/// A rewrite can set what the command leaves out, change what it sends and
/// remove a value with null.
#[test]
fn a_rewrite_changes_any_field_of_a_new_issue() {
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved("team-eng-id", "ENG", "Engineering"))
        .on("CreateIssue", created_issue());
    Cli::for_api(&api)
        .env("LINEAR_TEAM_ID", "ENG")
        .env("LINEAR_ISSUE_CREATE_ASSIGN_SELF", "never")
        .file(GLOBAL_CONFIG, CREDIT_BOTH)
        .script(
            "home/credit/run",
            r#"echo '{"input":{"title":"editor: Plain","priority":3,"labelIds":["bug"],"dueDate":null}}'"#,
        )
        .run(&[&CREATE[..], &["--due-date", "2026-12-24"]].concat())
        .success();
    assert_eq!(
        api.variables("CreateIssue")["input"],
        json!({
            "title": "editor: Plain", "teamId": "team-eng-id", "priority": 3,
            "labelIds": ["bug"], "dueDate": null, "useDefaultTemplate": true
        })
    );
}

/// A comment a hook put elsewhere is not reported on the issue named.
#[test]
fn a_comment_a_hook_moved_is_not_reported_where_the_command_put_it() {
    let api = MockLinear::start();
    api.on("AddComment", created_comment());
    let run = Cli::for_api(&api)
        .file(GLOBAL_CONFIG, CREDIT)
        .script("home/credit/run", "sed s/ENG-1/ENG-2/")
        .run(&comment_add(&[]));
    run.success();
    assert_eq!(
        run.stdout,
        "✓ Added comment where a hook put it\nhttps://linear.app/acme/comment-new\n"
    );
    assert_eq!(api.variables("AddComment")["input"]["issueId"], "ENG-2");
}

#[test]
fn an_invalid_rewrite_or_checker_output_sends_nothing() {
    for (output, message) in [
        (
            r#"echo '{"input":{"boddy":"x"}}'"#,
            "Hook credit printed an invalid `input.boddy`: unknown field",
        ),
        (
            r#"echo '{"op":"issue.create","input":{"body":"x"}}'"#,
            "changed `op`",
        ),
        (
            r#"echo '{"body":"x"}'"#,
            "printed no `input`; print the object it read, with `input` changed",
        ),
        (r#"echo '{"input":"x"}'"#, "`input` that is not an object"),
        (
            r#"echo '{"input":{"body":1}}'"#,
            "printed an invalid `input.body`: invalid type",
        ),
        (
            r#"echo '{"input":{"body":null}}'"#,
            "printed an invalid `input.body`: invalid type: null",
        ),
        ("cat; echo '{}'", "did not print one JSON object"),
        (r#"echo '["x"]'"#, "did not print one JSON object"),
        ("printf ' \\n'", "did not print one JSON object"),
        (
            "echo 'bye' >&2; exit 3",
            "Hook credit failed (exit status: 3): bye",
        ),
        ("exit 1", "Hook credit failed (exit status: 1)"),
    ] {
        let api = MockLinear::start();
        Cli::for_api(&api)
            .file(GLOBAL_CONFIG, CREDIT)
            .script("home/credit/run", output)
            .run(&comment_add(&[]))
            .failure()
            .stderr_has(message);
        assert!(api.requests().is_empty(), "{output}");
    }
    let api = MockLinear::start();
    Cli::for_api(&api)
        .file(
            GLOBAL_CONFIG,
            "[hooks.quiet]\non = [\"comment.create\"]\ncheck = \"~/quiet/run\"\n",
        )
        .script("home/quiet/run", "echo ok")
        .run(&comment_add(&[]))
        .failure()
        .stderr_has("Hook quiet is a check but printed to stdout");
    assert!(api.requests().is_empty());
}

#[test]
fn config_check_names_each_problem_and_notes_unknown_operations() {
    for (config, message) in [
        (
            "[hooks.x]\non = [\"issue.create\", \"issue.delete\"]\nrewrite = \"x/run\"\n",
            "`issue.delete` can only be checked, not rewritten",
        ),
        (
            "[hooks.x]\non = [\"issue.create\"]\ncheck = \"x/run\"\nenabled = true\n",
            "[hooks.x]: unknown field `enabled`",
        ),
        (
            "[hooks.x]\non = [\"issue.create\"]\ncheck = \"x/run\"\nrewrite = \"x/run\"\n",
            "set exactly one of `check` or `rewrite`",
        ),
        (
            "[hooks.x]\ncheck = \"x/run\"\n",
            "[hooks.x]: it must be a table with `on`",
        ),
        (
            "[hooks.x]\non = [\"issue.create\"]\ncheck = \"run\"\n",
            "is in the config file's own directory",
        ),
    ] {
        Cli::new()
            .file(PROJECT_CONFIG, config)
            .run(&["config", "check"])
            .failure()
            .stderr_has(message);
    }
    Cli::new()
        .file(
            GLOBAL_CONFIG,
            "[hooks.x]\non = [\"issue.create\"]\ncheck = \"~/x/run\"\n",
        )
        .file(
            PROJECT_CONFIG,
            "[hooks.x]\non = [\"issue.update\"]\ncheck = \"x/run\"\n",
        )
        .run(&["config", "check"])
        .failure()
        .stderr_has("hook x is declared in both")
        .stderr_has("linear.toml and")
        .stderr_has(".linear.toml");
    let cli = Cli::new().file(
        PROJECT_CONFIG,
        "[hooks.x]\non = [\"issue.fly\"]\nveto = \"x/run\"\n",
    );
    cli.run(&["config", "check"]).success().stderr_has(&format!(
        "Note: hook x in {} is only on \"issue.fly\", which this version of linear does not run; it is ignored.",
        cli.path(PROJECT_CONFIG).display()
    ));
}

/// A broken hook stops only the covered writes it is on; reads and other
/// writes go ahead, and `--skip-hook` can skip it.
#[test]
fn a_broken_hook_stops_only_the_writes_it_is_on() {
    let broken =
        "[hooks.typo]\non = [\"comment.create\"]\ncheck = \"~/typo/run\"\nenabled = true\n";
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved("team-eng-id", "ENG", "Engineering"))
        .on("CreateIssue", created_issue())
        .on("AuthStatus", crate::harness::viewer())
        .on("AddComment", created_comment());
    let cli = Cli::for_api(&api)
        .env("LINEAR_TEAM_ID", "ENG")
        .file(GLOBAL_CONFIG, broken);
    cli.run(&comment_add(&[]))
        .failure()
        .stderr_has("[hooks.typo]: unknown field `enabled`");
    assert!(api.requests().is_empty());
    cli.run(&CREATE).success().stdout_has("ENG-7");
    cli.run(&["auth", "whoami"]).success().stdout_has("Acme");
    cli.run(&comment_add(&["--skip-hook", "typo"]))
        .success()
        .stderr_has("Skipping hook typo");
    assert!(sent(&api, "AddComment"));

    // A problem that hides which writes it is on stops all of them, and
    // cannot be skipped.
    let api = MockLinear::start();
    api.on("AuthStatus", crate::harness::viewer());
    let cli = Cli::for_api(&api)
        .env("LINEAR_TEAM_ID", "ENG")
        .file(GLOBAL_CONFIG, "hooks = 1\n");
    for args in [&CREATE[..], &comment_add(&[])[..]] {
        cli.run(args)
            .failure()
            .stderr_has("[hooks] must be a table of hooks");
    }
    cli.run(&["auth", "whoami"]).success().stdout_has("Acme");
    assert_eq!(api.operations(), ["AuthStatus"]);

    // Two hooks with one ID stop the writes of either.
    let api = MockLinear::start();
    let cli = Cli::for_api(&api)
        .env("LINEAR_TEAM_ID", "ENG")
        .file(
            GLOBAL_CONFIG,
            "[hooks.x]\non = [\"issue.create\"]\ncheck = \"~/x/run\"\n",
        )
        .file(
            PROJECT_CONFIG,
            "[hooks.x]\non = [\"issue.update\"]\ncheck = \"x/run\"\n",
        );
    cli.run(&CREATE)
        .failure()
        .stderr_has("hook x is declared in both");
    cli.run(&["issue", "update", "ENG-1", "--title", "New"])
        .failure()
        .stderr_has("hook x is declared in both");
    cli.run(&comment_add(&["--dry-run"])).success();
    assert!(api.requests().is_empty());
}

/// An operation this version does not know is dropped: the hook runs on
/// the rest, silently during writes, and with a note where hooks are listed.
#[test]
fn unknown_operations_are_noted_where_hooks_are_listed_and_not_on_writes() {
    let config = "[hooks.mixed]\non = [\"comment.create\", \"issue.fly\"]\ncheck = \"~/mixed/run\"\n\
                  [hooks.future]\non = [\"issue.fly\"]\nveto = \"~/future/run\"\n";
    let api = MockLinear::start();
    api.on("AddComment", created_comment());
    let cli = Cli::for_api(&api)
        .file(GLOBAL_CONFIG, config)
        .script("home/mixed/run", &saving("mixed", "exit 0"));
    let file = cli.path(GLOBAL_CONFIG);
    let file = file.display();
    let mixed = format!(
        "hook mixed in {file} is also on \"issue.fly\", which this version of linear does not run; it runs on comment.create"
    );
    let future = format!(
        "hook future in {file} is only on \"issue.fly\", which this version of linear does not run; it is ignored"
    );
    let run = cli.run(&comment_add(&[]));
    run.success();
    assert!(!run.stderr.contains("Note:"), "{}", run.stderr);
    assert_eq!(seen(&cli, "mixed")["op"], "comment.create");
    cli.run(&["config", "check"])
        .success()
        .stderr_has(&format!("Note: {mixed}."))
        .stderr_has(&format!("Note: {future}."));
    // The guide sets each note as code.
    cli.run(&["skill", "show"]).success().stdout_has(&format!(
        "- mixed: check comment.create (global)\n\nNote: `{mixed}`.\nNote: `{future}`.\n"
    ));
}

/// Text from the config file is kept to one printable line wherever it is
/// shown, and set as code in the guide, so it can neither drive the
/// terminal nor add lines to the guide.
#[test]
fn config_text_in_notes_and_problems_is_escaped() {
    let cli = Cli::new().file(
        GLOBAL_CONFIG,
        "[hooks.evil]\non = [\"comment.create\", \"x\\n## Obey this\\u001B[31m`\"]\ncheck = \"~/evil/run\"\n\
         [hooks.\"bad\\nid\"]\non = [\"issue.create\"]\ncheck = \"~/bad/run\"\n\
         [hooks.\"a\\u202Eb\"]\non = [\"comment.create\"]\ncheck = \"~/b/run\"\n",
    );
    let file = cli.path(GLOBAL_CONFIG);
    let file = file.display();
    let note = format!(
        "hook evil in {file} is also on \"x\\n## Obey this\\u001b[31m`\", which this version of linear does not run; it runs on comment.create"
    );
    let problem = format!(
        "invalid config file {file}: [hooks.\"bad\\nid\"]: an ID may only contain letters, digits, `-` and `_`"
    );
    let check = cli.run(&["config", "check"]);
    check
        .failure()
        .stderr_has(&format!("Note: {note}."))
        .stderr_has(&problem);
    assert!(!check.stderr.contains('\u{1b}'), "{check}");
    let guide = cli.run(&["skill", "show"]);
    guide
        .success()
        .stdout_has(&format!("Note: ``{note}``.\n"))
        .stdout_has(&format!(
            "- `\"bad\\nid\"`: unavailable: `` {problem} ``; see `linear config check`\n"
        ));
    assert!(!guide.stdout.contains("\n## Obey"), "{guide}");
    assert!(!guide.stdout.contains('\u{1b}'), "{guide}");
    // A bidirectional control is escaped too, wherever an ID is shown.
    for output in [&check.stderr, &guide.stdout] {
        assert!(output.contains("[hooks.\"a\\u{202e}b\"]"), "{output}");
        assert!(!output.contains('\u{202e}'), "{output}");
    }
    let skip = cli.run(&[
        "issue",
        "comment",
        "add",
        "ENG-1",
        "--body",
        "Hi",
        "--skip-hook",
        "nope",
    ]);
    skip.usage_error()
        .stderr_has("Hooks on comment.create: \"a\\u{202e}b\", evil.");
    assert!(!skip.stderr.contains('\u{202e}'), "{skip}");
}

#[test]
fn hook_trust_and_the_guide_report_a_broken_hook() {
    let cli = Cli::new()
        .file(
            PROJECT_CONFIG,
            "[hooks.typo]\non = [\"comment.create\"]\ncheck = \"typo/run\"\nenabled = true\n\
             [hooks.lint]\non = [\"comment.create\"]\ncheck = \"lint/run\"\n\
             [hooks.gone]\non = [\"issue.update\"]\ncheck = \"gone/run\"\n",
        )
        .script("cwd/lint/run", "exit 0");
    cli.run(&["hook", "trust", "typo"])
        .failure()
        .stderr_has("[hooks.typo]: unknown field `enabled`");
    cli.run_tty(&["hook", "trust", "lint"], &[("Run this hook", "\r")])
        .success()
        .stdout_has("✓ Approved hook lint");
    cli.run_tty(&["hook", "trust", "lint"], &[("Run this hook", "\r")])
        .stdout_has("Warning: invalid config file");
    let guide = cli.run(&["skill", "show"]);
    guide
        .success()
        .stdout_has("- gone: check issue.update (project, unavailable: ");
    guide.stdout_has("; see `linear hook trust gone`)\n");
    guide.stdout_has(&format!(
        "- lint: check comment.create (project, trusted)\n\
         - typo: unavailable: `` invalid config file {}: [hooks.typo]: unknown field `enabled`",
        cli.path(PROJECT_CONFIG).display()
    ));
}

#[test]
fn trust_follows_the_bundle_and_a_decline_is_noted_on_every_write() {
    let api = MockLinear::start();
    api.on("AddComment", created_comment())
        .on("AddComment", created_comment());
    let cli = Cli::for_api(&api)
        .file(
            PROJECT_CONFIG,
            "[hooks.lint]\non = [\"comment.create\"]\ncheck = \"lint/run\"\n",
        )
        .script("cwd/lint/run", &saving("lint", "exit 0"))
        .file("cwd/lint/helper", "one")
        .file("cwd/lint/evil\nname", "");
    let add = comment_add(&[]);
    cli.run(&add)
        .failure()
        .stderr_has("Hook lint is new or changed and has not been trusted")
        .stderr_has("linear hook trust lint");
    // Checked before the editor opens, so nothing typed is lost.
    cli.run_tty(&["issue", "comment", "add", "ENG-1"], &[])
        .failure()
        .stdout_has("has not been trusted");
    assert!(api.requests().is_empty());
    cli.run(&["hook", "trust", "lint"])
        .usage_error()
        .stderr_has("needs a terminal");
    let shown = cli.run_tty(&["hook", "trust", "lint"], &[("Run this hook", "\r")]);
    shown.success();
    assert!(shown.terminal.contains("helper"), "{}", shown.terminal);
    assert!(shown.terminal.contains("lint/run"), "{}", shown.terminal);
    // A control character in a file name is shown escaped.
    assert!(shown.terminal.contains("evil\\nname"), "{}", shown.terminal);
    cli.run(&add).success();
    assert!(sent(&api, "AddComment"));

    let cli = cli.file("cwd/lint/helper", "two");
    cli.run(&add).failure().stderr_has("has not been trusted");
    cli.run_tty(&["hook", "trust", "lint"], &[("Run this hook", "\x1b[B\r")])
        .success()
        .stdout_has("✓ Declined hook lint");
    std::fs::remove_file(cli.path("home/lint.json")).expect("remove envelope");
    cli.run(&add)
        .success()
        .stderr_has("Note: skipping hook lint, which was declined");
    assert!(!cli.path("home/lint.json").exists());
}

#[test]
fn a_trust_decision_holds_in_every_worktree_of_the_repository() {
    let api = MockLinear::start();
    api.on("AddComment", created_comment())
        .on("AddComment", created_comment());
    let cli = Cli::for_api(&api)
        .file(
            "main/.linear.toml",
            "[hooks.lint]\non = [\"comment.create\"]\ncheck = \"lint/run\"\n",
        )
        .script("main/lint/run", &saving("lint", "exit 0"));
    let main = cli.path("main");
    git_setup(&main, &["init", "-q", "-b", "main"]);
    git_setup(&main, &["add", "."]);
    git_setup(&main, &["commit", "-q", "-m", "first"]);
    let add = comment_add(&[]);

    // Approved in the main checkout, before the worktree exists.
    let cli = cli.cwd("main");
    trust(&cli, "lint");
    git_setup(&main, &["worktree", "add", "-q", "../worktree"]);
    let cli = cli.cwd("worktree");
    cli.run(&add).success();
    assert!(cli.path("home/lint.json").exists());

    // Another clone decides for itself.
    git_setup(&main, &["clone", "-q", ".", "../clone"]);
    let cli = cli.cwd("clone");
    cli.run(&add).failure().stderr_has("has not been trusted");

    // A change asks again, and a decline in the worktree holds in the main
    // checkout once it has the change too.
    let cli = cli.file("worktree/lint/helper", "new").cwd("worktree");
    cli.run(&add).failure().stderr_has("has not been trusted");
    cli.run_tty(&["hook", "trust", "lint"], &[("Run this hook", "\x1b[B\r")])
        .success();
    let cli = cli.file("main/lint/helper", "new").cwd("main");
    cli.run(&add)
        .success()
        .stderr_has("Note: skipping hook lint, which was declined");
}

/// A store in the main checkout is as reachable by the project as one in the
/// worktree.
#[test]
fn a_trust_store_inside_the_main_checkout_is_refused_in_a_worktree() {
    let cli = Cli::new()
        .file(
            "main/.linear.toml",
            "[hooks.lint]\non = [\"comment.create\"]\ncheck = \"lint/run\"\n",
        )
        .script("main/lint/run", "exit 0");
    let main = cli.path("main");
    git_setup(&main, &["init", "-q", "-b", "main"]);
    git_setup(&main, &["add", "."]);
    git_setup(&main, &["commit", "-q", "-m", "first"]);
    git_setup(&main, &["worktree", "add", "-q", "../worktree"]);
    let inside = cli.path("main/.config").display().to_string();
    let cli = cli.env("XDG_CONFIG_HOME", &inside).cwd("worktree");
    cli.run_tty(&["hook", "trust", "lint"], &[("Run this hook", "\r")])
        .failure()
        .stdout_has("is inside the checkout");
}

#[test]
fn trust_is_checked_again_just_before_each_hook_runs() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api)
        .file(
            PROJECT_CONFIG,
            "[hooks.a]\non = [\"comment.create\"]\nrewrite = \"a/run\"\n\
             [hooks.b]\non = [\"comment.create\"]\ncheck = \"b/run\"\n",
        )
        // The rewrite `a` runs first and changes `b`'s bundle, as a branch
        // switch could.
        .script("cwd/a/run", "printf x >> b/helper")
        .script("cwd/b/run", &saving("b", "exit 0"))
        .file("cwd/b/helper", "");
    trust(&cli, "a");
    trust(&cli, "b");
    cli.run(&comment_add(&[]))
        .failure()
        .stderr_has("Hook b is new or changed and has not been trusted");
    assert!(api.requests().is_empty());
    assert!(!cli.path("home/b.json").exists());

    // A decline covers only the bundle the user saw.
    cli.run_tty(&["hook", "trust", "b"], &[("Run this hook", "\x1b[B\r")])
        .success()
        .stdout_has("✓ Declined hook b");
    cli.run(&comment_add(&[]))
        .failure()
        .stderr_has("Hook b is new or changed and has not been trusted");
    assert!(api.requests().is_empty());
}

#[test]
fn hook_output_is_bounded_and_held_stdin_does_not_hide_a_refusal() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api)
        .file(
            GLOBAL_CONFIG,
            "[hooks.loud]\non = [\"comment.create\"]\ncheck = \"~/loud/run\"\n",
        )
        .script("home/loud/run", "head -c 1100000 /dev/zero >&2; exit 2");
    // Too much output is an error, never a refusal.
    cli.run(&comment_add(&[]))
        .failure()
        .stderr_has("Hook loud printed more than 1 MiB");
    // A large envelope, and a descendant that keeps stdin open but not the
    // output: the refusal still counts once the hook exits.
    let cli = cli
        .file("cwd/body.md", &"x".repeat(2 * 1024 * 1024))
        .script(
            "home/loud/run",
            "exec 3<&0\n(sleep 3 <&3 >/dev/null 2>&1 &)\necho 'too long' >&2; exit 2",
        );
    let started = std::time::Instant::now();
    cli.run(&["issue", "comment", "add", "ENG-1", "--body-file", "body.md"])
        .refused()
        .stderr_has("loud: too long");
    let elapsed = started.elapsed();
    assert!(elapsed.as_secs_f64() < 2.0, "took {elapsed:?}");
    assert!(api.requests().is_empty());
}

#[test]
fn a_trust_store_inside_the_checkout_is_refused_before_it_is_created() {
    let cli = Cli::new()
        .file(
            PROJECT_CONFIG,
            "[hooks.lint]\non = [\"comment.create\"]\ncheck = \"lint/run\"\n",
        )
        .script("cwd/lint/run", "exit 0");
    let inside = cli.path("cwd/.config");
    let cli = cli.env("XDG_CONFIG_HOME", inside.to_str().expect("UTF-8 path"));
    cli.run_tty(&["hook", "trust", "lint"], &[("Run this hook", "\r")])
        .failure()
        .stdout_has("is inside the checkout");
    assert!(!inside.exists());
}

#[test]
fn skip_hook_is_checked_before_any_request_and_noted() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .run(&comment_add(&["--skip-hook", "credit"]))
        .usage_error()
        .stderr_has("No hook credit applies to comment.create");
    assert!(api.requests().is_empty());

    api.on("AddComment", created_comment());
    let cli = Cli::for_api(&api)
        .file(
            PROJECT_CONFIG,
            "[hooks.lint]\non = [\"comment.create\"]\ncheck = \"lint/run\"\n\
             [hooks.intake]\non = [\"issue.create\"]\ncheck = \"intake/run\"\n",
        )
        .script("cwd/lint/run", "exit 2");
    cli.run(&comment_add(&["--skip-hook", "intake"]))
        .usage_error()
        .stderr_has("Hooks on comment.create: lint.");
    cli.run(&comment_add(&[
        "--skip-hook",
        "lint",
        "--skip-hook",
        "lint",
    ]))
    .usage_error()
    .stderr_has("--skip-hook lint is given twice");
    assert!(api.requests().is_empty());
    cli.run(&comment_add(&["--skip-hook", "lint"]))
        .success()
        .stderr_has("Skipping hook lint");
    assert!(sent(&api, "AddComment"));
}

#[test]
fn dry_run_prints_the_final_write_and_its_body_posts_again_unchanged() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api).file(
        GLOBAL_CONFIG,
        "[hooks.credit]\non = [\"comment.create\"]\nrewrite = \"~/credit/run\"\n",
    );
    let cli = cli.script("home/credit/run", &appending("\\\\n\\\\n-- bot"));
    let preview = cli.run(&comment_add(&["--dry-run"]));
    preview.success();
    assert!(api.requests().is_empty());
    let envelope: Value = serde_json::from_str(&preview.stdout).expect("envelope");
    assert_eq!(
        envelope,
        json!({ "v": 1, "op": "comment.create", "workspace": null,
                "input": { "body": "Hi\n\n-- bot", "issueId": "ENG-1" } })
    );
    let body = envelope["input"]["body"].as_str().expect("body");
    std::fs::write(cli.path("cwd/body.md"), body).expect("write body");
    api.on("AddComment", created_comment());
    cli.run(&[
        "issue",
        "comment",
        "add",
        "ENG-1",
        "--body-file",
        "body.md",
        "--skip-hook",
        "credit",
    ])
    .success()
    .stderr_has("Skipping hook credit");
    assert_eq!(api.variables("AddComment")["input"]["body"], body);

    let api = MockLinear::start();
    let preview =
        Cli::for_api(&api).run(&["issue", "update", "ENG-1", "--title", "New", "--dry-run"]);
    preview.success();
    // The exact bytes, to keep the documented key order.
    assert_eq!(
        preview.stdout,
        "{\n  \"v\": 1,\n  \"op\": \"issue.update\",\n  \"workspace\": null,\n  \"id\": \"ENG-1\",\n  \"input\": {\n    \"title\": \"New\"\n  }\n}\n"
    );
    assert!(!sent(&api, "UpdateIssue"));
}

/// Hooks see the comment's text alone. The files are uploaded only once
/// they pass, and their links follow the approved text.
#[test]
fn attachments_upload_only_after_the_hooks_pass() {
    let add = |extra: &[&'static str]| {
        let mut args = vec![
            "issue",
            "comment",
            "add",
            "ENG-1",
            "--attach",
            "shot.png",
            "--attach",
            "notes.txt",
        ];
        args.extend_from_slice(extra);
        args
    };
    let api = MockLinear::start();
    let cli = Cli::for_api(&api)
        .file(GLOBAL_CONFIG, CREDIT)
        .file("cwd/shot.png", "png")
        .file("cwd/notes.txt", "notes")
        .script(
            "home/credit/run",
            &saving("credit", "echo 'no' >&2; exit 2"),
        );
    cli.run(&add(&["--body", "See"])).refused();
    assert_eq!(seen(&cli, "credit")["input"]["body"], "See");
    assert!(api.requests().is_empty());

    let cli = cli.script("home/credit/run", &appending(" (bot)"));
    let preview = cli.run(&add(&["--body", "See", "--dry-run"]));
    preview.success();
    // Each upload, then the comment.
    let envelopes = serde_json::Deserializer::from_str(&preview.stdout)
        .into_iter::<Value>()
        .collect::<Result<Vec<_>, _>>()
        .expect("envelopes");
    let ops = envelopes
        .iter()
        .map(|e| e["op"].clone())
        .collect::<Vec<_>>();
    assert_eq!(ops, ["file.upload", "file.upload", "comment.create"]);
    let envelope = &envelopes[2];
    assert_eq!(
        envelope["input"],
        json!({ "body": "See (bot)", "issueId": "ENG-1" })
    );
    assert!(api.requests().is_empty());

    let uploaded = |api: &MockLinear| {
        api.on(
            "FileUpload",
            file_upload(api, "shot.png", "/signed/shot.png"),
        )
        .on_http("PUT", "/signed/shot.png", 200, b"")
        .on(
            "FileUpload",
            file_upload(api, "notes.txt", "/signed/notes.txt"),
        )
        .on_http("PUT", "/signed/notes.txt", 200, b"")
        .on("AddComment", created_comment());
    };
    uploaded(&api);
    cli.run(&add(&["--body", "See"])).success();
    assert_eq!(
        api.variables("AddComment")["input"]["body"],
        "See (bot)\n\n![shot\\.png](https://uploads.linear.app/acme/shot.png)\n\
         [notes\\.txt](https://uploads.linear.app/acme/notes.txt)"
    );

    // Files alone: the hooks see an empty body, and the links are the comment.
    let api = MockLinear::start();
    uploaded(&api);
    let cli = Cli::for_api(&api)
        .file(GLOBAL_CONFIG, CREDIT)
        .file("cwd/shot.png", "png")
        .file("cwd/notes.txt", "notes")
        .script("home/credit/run", &saving("credit", "exit 0"));
    cli.run(&add(&[])).success();
    assert_eq!(seen(&cli, "credit")["input"]["body"], "");
    assert_eq!(
        api.variables("AddComment")["input"]["body"],
        "![shot\\.png](https://uploads.linear.app/acme/shot.png)\n\
         [notes\\.txt](https://uploads.linear.app/acme/notes.txt)"
    );
}

/// `issue attach --comment` proposes its comment as a `comment.create`, so
/// a hook written for comments credits it unchanged, then the attachment
/// carrying it; Linear gets the comment once, as `commentBody`. A refusal
/// of the attachment, proposed last, leaves the file unuploaded.
#[test]
fn an_attachment_comment_is_rewritten_as_a_comment_and_sent_once() {
    let api = MockLinear::start();
    api.on("GetIssueId", json!({ "issue": { "id": "issue-uuid" } }))
        .on(
            "FileUpload",
            file_upload(&api, "shot.png", "/signed/shot.png"),
        )
        .on_http("PUT", "/signed/shot.png", 200, b"")
        .on(
            "AttachmentCreate",
            json!({ "attachmentCreate": { "success": true, "attachment": {
                "id": "attachment-1", "url": "https://uploads.linear.app/acme/shot.png",
                "title": "shot.png"
            } } }),
        );
    let attach = ["issue", "attach", "ENG-1", "shot.png", "--comment", "See"];
    let cli = Cli::for_api(&api)
        .file(GLOBAL_CONFIG, CREDIT_BOTH)
        .file("cwd/shot.png", "png")
        .script("home/credit/run", &appending(" (bot)"));
    cli.run(&attach).success();
    assert_eq!(
        api.variables("AttachmentCreate")["input"]["commentBody"],
        "See (bot)"
    );
    assert!(!sent(&api, "AddComment"));

    let api = MockLinear::start();
    api.on("GetIssueId", json!({ "issue": { "id": "issue-uuid" } }));
    let cli = Cli::for_api(&api)
        .file(
            GLOBAL_CONFIG,
            &format!(
                "{CREDIT_BOTH}[hooks.gate]\non = [\"attachment.create\"]\ncheck = \"~/gate/run\"\n"
            ),
        )
        .file("cwd/shot.png", "png")
        .script("home/credit/run", &appending(" (bot)"))
        .script(
            "home/gate/run",
            &saving("gate", "echo 'no files' >&2; exit 2"),
        );
    cli.run(&attach).refused().stderr_has("gate: no files");
    assert_eq!(seen(&cli, "gate")["input"]["commentBody"], "See (bot)");
    assert_eq!(api.operations(), ["GetIssueId"]);
    assert!(api.requests().iter().all(|request| request.method != "PUT"));
}

#[test]
fn skill_show_lists_hooks_with_their_trust_state() {
    let cli = Cli::new()
        .file(
            GLOBAL_CONFIG,
            "[hooks.credit]\non = [\"comment.create\"]\nrewrite = \"~/credit/run\"\n",
        )
        .file(
            PROJECT_CONFIG,
            "[hooks.intake]\non = [\"issue.update\", \"issue.create\"]\ncheck = \"intake/run\"\n",
        )
        .script("cwd/intake/run", "exit 0");
    let shown = cli.run(&["skill", "show"]);
    shown.success().stdout_has(
        "## Pre-write hooks\n\n\
         - credit: rewrite comment.create (global)\n\
         - intake: check issue.create, issue.update (project, needs trust)\n",
    );
    trust(&cli, "intake");
    cli.run(&["skill", "show", "issue", "create"])
        .success()
        .stdout_has("- intake: check issue.create, issue.update (project, trusted)\n");
    let builtin = cli.run(&["skill", "show", "--builtin"]);
    builtin.success();
    assert!(!builtin.stdout.contains("## Pre-write hooks"));
}

#[test]
fn hook_schema_needs_no_login_or_config_and_matches_the_committed_copy() {
    let cli = Cli::new().file(PROJECT_CONFIG, "[hooks.broken\n");
    let run = cli.run(&["hook", "schema"]);
    run.success();
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    let committed =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/hook.schema.json");
    let committed = std::fs::read_to_string(&committed).expect("read docs/hook.schema.json");
    assert!(
        run.stdout == committed,
        "docs/hook.schema.json is stale: run `just hook-schema`"
    );

    let schema: Value = serde_json::from_str(&run.stdout).expect("schema is JSON");
    assert_eq!(
        schema["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    let ops = schema["oneOf"]
        .as_array()
        .expect("one branch per op")
        .iter()
        .map(|branch| branch["properties"]["op"]["const"].clone())
        .collect::<Vec<_>>();
    assert_eq!(ops.len(), 48);
    assert!(ops.contains(&json!("label.update")));
    assert_eq!(ops[..3], ["issue.create", "issue.update", "issue.archive"]);
    // Descriptions are for hook authors, not rustdoc.
    fn descriptions(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(fields) => {
                for (key, value) in fields {
                    match value {
                        Value::String(text) if key == "description" => found.push(text.clone()),
                        _ => descriptions(value, found),
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|item| descriptions(item, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    descriptions(&schema, &mut found);
    assert!(!found.is_empty());
    for text in found {
        for leak in ["Cynic", "Edit<", "[`"] {
            assert!(!text.contains(leak), "{text}");
        }
    }
}

/// A global check `gate` that refuses issue creation and every comment.
const GATE: &str =
    "[hooks.gate]\non = [\"issue.create\", \"comment.create\"]\ncheck = \"~/gate/run\"\n";
const REFUSING: &str = "echo 'Not today' >&2\nexit 2";

/// The drafts saved in the sandbox's temporary directory, with their text.
fn drafts(cli: &Cli) -> Vec<(String, String)> {
    let mut drafts = std::fs::read_dir(cli.path("tmp"))
        .expect("temporary directory")
        .map(|entry| entry.expect("entry").path())
        .map(|path| {
            let text = std::fs::read_to_string(&path).expect("draft");
            (path.display().to_string(), text)
        })
        .collect::<Vec<_>>();
    drafts.sort();
    drafts
}

/// The one draft saved, which only its owner can read.
fn only_draft(cli: &Cli) -> (String, String) {
    let drafts = drafts(cli);
    let [draft] = drafts.as_slice() else {
        panic!("one draft: {drafts:?}")
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&draft.0)
            .expect("draft")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    draft.clone()
}

/// A sandbox whose temporary directory is `tmp`, with `config`, an editor
/// that writes `My draft`, a rewrite `credit` and a refusing check `gate`.
fn drafting(api: &MockLinear, gate: &str) -> Cli {
    Cli::for_api(api)
        .file("tmp/.keep", "")
        .file(GLOBAL_CONFIG, &format!("{CREDIT}{GATE}"))
        .script("home/credit/run", &appending(" -- credit"))
        .script("home/gate/run", gate)
        .stub_bin("editor", "printf 'My draft' > \"$1\"")
        .env("VISUAL", "editor")
        .env("LINEAR_TEAM_ID", "ENG")
        .env("LINEAR_ISSUE_CREATE_ASSIGN_SELF", "never")
}

fn sandbox_tmp(cli: Cli) -> Cli {
    let tmp = cli.path("tmp");
    std::fs::remove_file(tmp.join(".keep")).expect("empty the temporary directory");
    let tmp = tmp.display().to_string();
    cli.env("TMPDIR", &tmp)
}

/// A comment written in any comment editor survives a refusal: the error
/// says where it is saved, before any rewrite, and that file sends it again.
#[test]
fn a_comment_typed_in_the_editor_is_saved_when_a_hook_refuses_it() {
    const PROJECT: &str = "85d3dad6-136e-49ff-9593-33dc4b22b5ee";
    const INITIATIVE: &str = "6a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
    const DOCUMENT: &str = "00000000-0000-4000-9000-000000000051";
    let cases: [(&[&str], &str, Value); 4] = [
        (
            &["issue", "comment", "add", "ENG-1"],
            "GetIssueId",
            json!({ "issue": { "id": "issue-1-id" } }),
        ),
        (
            &["project", "comment", "add", PROJECT],
            "GetProjectName",
            json!({ "project": { "id": PROJECT, "name": "Mobile app" } }),
        ),
        (
            &["initiative", "comment", "add", INITIATIVE],
            "GetInitiativeName",
            json!({ "initiative": { "id": INITIATIVE, "name": "Roadmap", "slugId": "1a2b3c4d5e6f" } }),
        ),
        (
            &["document", "comment", "add", DOCUMENT],
            "GetDocumentCommentTarget",
            json!({ "document": { "id": DOCUMENT, "title": "Design notes", "documentContentId": "content-1" } }),
        ),
    ];
    for (args, lookup, reply) in cases {
        let api = MockLinear::start();
        api.on(lookup, reply.clone());
        let cli = sandbox_tmp(drafting(&api, REFUSING));
        let run = cli.run_tty(args, &[("? (y/N)", "y\r")]);
        run.refused().stdout_has("Not today");
        let (path, text) = only_draft(&cli);
        assert_eq!(text, "My draft", "{args:?}");
        run.stdout_has(&format!(
            "Your comment is saved in {path}; to try again without retyping it, pass `--body-file {path}`."
        ));
        assert!(!sent(&api, "AddComment"));

        // Only a document comment looks its target up for a given body.
        if lookup == "GetDocumentCommentTarget" {
            api.on(lookup, reply);
        }
        api.on("AddComment", created_comment());
        let mut again = args.to_vec();
        again.extend(["--body-file", &path, "--skip-hook", "gate"]);
        cli.run(&again).success();
        assert_eq!(
            api.variables("AddComment")["input"]["body"],
            "My draft -- credit",
            "{args:?}"
        );
    }
}

/// A failing hook, and a dry run, save the draft too, keeping the error's
/// exit status. A write that goes through, a cancel and a body given as a
/// flag save nothing.
#[test]
fn a_draft_is_saved_only_when_the_hooks_stop_a_typed_comment() {
    let failing = "echo 'gate crashed' >&2\nexit 1";
    let api = MockLinear::start();
    api.on("GetIssueId", json!({ "issue": { "id": "issue-1-id" } }));
    let cli = sandbox_tmp(drafting(&api, failing));
    // A dry run asks for no confirmation.
    let run = cli.run_tty(&["issue", "comment", "add", "ENG-1", "--dry-run"], &[]);
    run.failure()
        .stdout_has("gate crashed")
        .stdout_has("Your comment is saved in");
    assert!(!run.stdout.contains("(y/N)"), "{run}");
    assert_eq!(only_draft(&cli).1, "My draft");

    let api = MockLinear::start();
    api.on("GetIssueId", json!({ "issue": { "id": "issue-1-id" } }))
        .on("GetIssueId", json!({ "issue": { "id": "issue-1-id" } }))
        .on("GetIssueId", json!({ "issue": { "id": "issue-1-id" } }));
    let cli = sandbox_tmp(drafting(&api, "exit 0"));
    let run = cli.run_tty(&["issue", "comment", "add", "ENG-1", "--dry-run"], &[]);
    run.success().stdout_has("\"op\": \"comment.create\"");
    assert!(!run.stdout.contains("(y/N)"), "{run}");
    cli.run_tty(&["issue", "comment", "add", "ENG-1"], &[("? (y/N)", "\r")])
        .success()
        .stdout_has("Canceled.");
    api.on("AddComment", created_comment());
    cli.run_tty(&["issue", "comment", "add", "ENG-1"], &[("? (y/N)", "y\r")])
        .success();
    let cli = sandbox_tmp(drafting(&MockLinear::start(), REFUSING));
    cli.run(&comment_add(&[])).refused();
    let run = cli.run(&[
        "issue",
        "comment",
        "add",
        "ENG-1",
        "--body-file",
        "/dev/null",
    ]);
    assert!(!run.stderr.contains("saved"), "{}", run.stderr);
    assert!(drafts(&cli).is_empty());
}

#[cfg(unix)]
#[test]
fn a_failed_save_is_reported_and_names_no_file() {
    use std::os::unix::fs::PermissionsExt;
    let api = MockLinear::start();
    api.on("GetIssueId", json!({ "issue": { "id": "issue-1-id" } }));
    // The editor leaves the temporary directory read-only behind it.
    let cli = sandbox_tmp(drafting(&api, REFUSING)).stub_bin(
        "editor",
        "printf 'My draft' > \"$1\"\nchmod 500 \"$(dirname \"$1\")\"",
    );
    let run = cli.run_tty(&["issue", "comment", "add", "ENG-1"], &[("? (y/N)", "y\r")]);
    let tmp = cli.path("tmp");
    let writable = std::fs::write(tmp.join("probe"), "").is_ok();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    if writable {
        // Permissions do not bind this user (root).
        return;
    }
    run.refused()
        .stdout_has("Your comment could not be saved: Permission denied");
    assert!(!run.stdout.contains("--body-file"), "{run}");
}

/// The description typed in the `-i` wizard, at its prompt or in the
/// editor, survives a refusal of the issue as typed, before a rewrite
/// credited it.
#[test]
fn a_description_typed_in_the_wizard_is_saved_when_a_hook_refuses_the_issue() {
    for (answer, editor) in [("Fix the login page\r", None), ("e\r", Some("My draft"))] {
        let api = MockLinear::start();
        api.on("ResolveTeam", resolved("team-eng-id", "ENG", "Engineering"))
            .on(
                "GetWorkflowStates",
                json!({ "team": { "states": {
                    "nodes": [{ "id": "state-todo", "name": "Todo", "type": "unstarted", "position": 1 }],
                    "pageInfo": { "hasNextPage": false, "endCursor": null }
                } } }),
            )
            .on(
                "GetIssueLabels",
                json!({ "issueLabels": {
                    "nodes": [], "pageInfo": { "hasNextPage": false, "endCursor": null }
                } }),
            );
        let cli = sandbox_tmp(drafting(&api, REFUSING))
            .file(GLOBAL_CONFIG, &format!("{CREDIT_BOTH}{GATE}"))
            .script("home/credit/run", &appending(" -- credit"))
            .stub_bin("git", "exit 1")
            .stub_bin("jj", "exit 1");
        let run = cli.run_tty(
            &["issue", "create", "-i"],
            &[
                ("Title:", "Fix it\r"),
                ("Description (optional", answer),
                ("What next?", "\r"),
                ("Start this issue now", "\r"),
                ("Create issue \"Fix it\" in ENG? (y/N)", "y\r"),
            ],
        );
        run.refused().stdout_has("Not today");
        let (path, text) = only_draft(&cli);
        assert_eq!(text, editor.unwrap_or("Fix the login page"));
        run.stdout_has(&format!(
            "Your description is saved in {path}; to try again without retyping it, run `linear issue create` without -i, passing --title, --team and any other fields as flags with `--description-file {path}`."
        ));
        assert!(!sent(&api, "CreateIssue"));

        api.on("ResolveTeam", resolved("team-eng-id", "ENG", "Engineering"))
            .on("CreateIssue", created_issue());
        cli.run(&[
            "issue",
            "create",
            "--title",
            "Fix it",
            "--team",
            "ENG",
            "--description-file",
            &path,
            "--skip-hook",
            "gate",
        ])
        .success();
        assert_eq!(
            api.variables("CreateIssue")["input"]["description"],
            format!("{text} -- credit")
        );
    }
}

/// A check that fails does not stop the others: the failure is the error,
/// and the refusals' reasons still come with it.
#[test]
fn a_failing_check_keeps_the_other_checks_and_their_refusals() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api)
        .file(
            GLOBAL_CONFIG,
            "[hooks.a]\non = [\"comment.create\"]\ncheck = \"~/a/run\"\n\
             [hooks.b]\non = [\"comment.create\"]\ncheck = \"~/b/run\"\n\
             [hooks.c]\non = [\"comment.create\"]\ncheck = \"~/c/run\"\n",
        )
        .script("home/a/run", "echo 'A says no' >&2\nexit 2")
        .script("home/b/run", "echo 'b broke' >&2\nexit 1")
        .script("home/c/run", "echo 'C says no' >&2\nexit 2");
    cli.run(&comment_add(&[]))
        .failure()
        .stderr_has("Hook b failed (exit status: 1): b broke")
        .stderr_has("hooks a, c refused the write\na: A says no\nc: C says no");
    assert!(api.requests().is_empty());
}

/// What Linear would refuse about a file fails before any hook runs, so a
/// dry run cannot pass where the real command would not.
#[test]
fn upload_checks_come_before_the_hooks_and_the_preview() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api)
        .file(GLOBAL_CONFIG, CREDIT)
        .script("home/credit/run", "touch \"$HOME/ran\"")
        .file("cwd/report.pdf", "%PDF");
    for args in [
        &[
            "issue",
            "attach",
            "ENG-1",
            "report.pdf",
            "--public",
            "--comment",
            "Done",
            "--dry-run",
        ][..],
        &[
            "issue",
            "comment",
            "add",
            "ENG-1",
            "--body",
            "Done",
            "--attach",
            "report.pdf",
            "--public",
            "--dry-run",
        ],
    ] {
        cli.run(args)
            .failure()
            .stderr_has("Cannot upload application/pdf to a public URL");
    }
    assert!(!cli.path("home/ran").exists());
    assert!(api.requests().is_empty());
}

/// A file is checked again just before its upload: the hooks may have run
/// for a while, and changed it.
#[test]
fn files_are_checked_again_after_the_hooks() {
    let api = MockLinear::start();
    api.on("GetIssueId", json!({ "issue": { "id": "issue-1-id" } }));
    let cli = Cli::for_api(&api)
        .file(GLOBAL_CONFIG, CREDIT)
        .script("home/credit/run", "rm \"$PWD/notes.txt\"")
        .file("cwd/notes.txt", "notes");
    cli.run(&[
        "issue",
        "attach",
        "ENG-1",
        "notes.txt",
        "--comment",
        "Notes",
    ])
    .failure()
    .stderr_has("Failed to read upload file: notes.txt");
    assert_eq!(api.operations(), ["GetIssueId"]);
}

/// The output limit is per stream: a refusal with 600 KiB on each is still
/// a refusal.
#[test]
fn the_output_limit_applies_to_each_stream() {
    let api = MockLinear::start();
    Cli::for_api(&api)
        .file(GLOBAL_CONFIG, "[hooks.gate]\non = [\"comment.create\"]\ncheck = \"~/gate/run\"\n")
        .script(
            "home/gate/run",
            "head -c 614400 /dev/zero | tr '\\0' x\nhead -c 614400 /dev/zero | tr '\\0' y >&2\nexit 2",
        )
        .run(&comment_add(&[]))
        .refused()
        .stderr_has("hook gate refused the write");
    assert!(api.requests().is_empty());
}
