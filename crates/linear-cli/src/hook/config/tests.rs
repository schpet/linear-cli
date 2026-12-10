use std::path::{Path, PathBuf};

use super::{HookConfig, OWN_DIRECTORY_HINT, Op, Scope, load, program_path};
use crate::config::ConfigTier;

#[test]
fn program_paths_resolve_from_the_config_directory_or_home() {
    let dir = Path::new("/repo/.config");
    let home = Some("/home/me");
    for (path, expected) in [
        ("./hooks/run", "/repo/.config/hooks/run"),
        ("../tools/../hooks/run", "/repo/hooks/run"),
        ("/opt/hook", "/opt/hook"),
        ("~/hooks/credit/run", "/home/me/hooks/credit/run"),
    ] {
        assert_eq!(
            program_path(path, dir, home),
            Ok(PathBuf::from(expected)),
            "{path}"
        );
    }
    program_path("~/run", dir, None).expect_err("no HOME");
    program_path("", dir, home).expect_err("empty");
}

fn tier(path: &str, toml: &str) -> ConfigTier {
    ConfigTier {
        path: PathBuf::from(path),
        table: toml.parse().expect("valid TOML"),
    }
}

fn project(toml: &str) -> HookConfig {
    load(
        None,
        Some(&tier("/repo/.linear.toml", toml)),
        Some(Path::new("/repo")),
        Some("/home/me"),
    )
}

fn scopes(config: &HookConfig) -> Vec<(Option<&str>, &Scope)> {
    config
        .problems
        .iter()
        .map(|problem| (problem.id.as_deref(), &problem.scope))
        .collect()
}

#[test]
fn a_problem_stops_the_operations_it_can_be_traced_to() {
    let config = project(
        "[hooks.typo]\non = [\"comment.create\"]\ncheck = \"hooks/typo/run\"\nenabled = true\n\
         [hooks.rewrite]\non = [\"issue.delete\"]\nrewrite = \"hooks/rewrite/run\"\n\
         [hooks.twice]\non = [\"issue.update\", \"issue.update\"]\ncheck = \"hooks/twice/run\"\n\
         [hooks.\"bad id\"]\non = [\"issue.update\"]\ncheck = \"hooks/bad/run\"\n\
         [hooks.no-on]\ncheck = \"hooks/no-on/run\"\n\
         [hooks.empty]\non = []\ncheck = \"hooks/empty/run\"\n\
         [hooks.number]\non = [1]\ncheck = \"hooks/number/run\"\n\
         [hooks.ok]\non = [\"issue.create\"]\ncheck = \"hooks/ok/run\"\n",
    );
    assert_eq!(
        scopes(&config),
        [
            (Some("bad id"), &Scope::Ops(vec![Op::IssueUpdate])),
            (Some("empty"), &Scope::Every),
            (Some("no-on"), &Scope::Every),
            (Some("number"), &Scope::Every),
            (Some("rewrite"), &Scope::Ops(vec![Op::IssueDelete])),
            (Some("twice"), &Scope::Ops(vec![Op::IssueUpdate])),
            (Some("typo"), &Scope::Ops(vec![Op::CommentCreate])),
        ]
    );
    assert!(
        config.problems[6]
            .message
            .contains("unknown field `enabled`")
    );
    let runs = config
        .hooks
        .iter()
        .map(|hook| hook.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(runs, ["ok"]);
    assert!(config.problems[0].affects(Op::IssueUpdate));
    assert!(!config.problems[0].affects(Op::CommentCreate));
    assert!(config.problems[1].affects(Op::CommentCreate));

    let config = project("hooks = 1\n");
    assert_eq!(scopes(&config), [(None, &Scope::Every)]);
}

#[test]
fn an_id_in_both_tiers_stops_the_writes_of_either_and_runs_neither() {
    let config = load(
        Some(&tier(
            "/home/me/.config/linear/linear.toml",
            "[hooks.x]\non = [\"issue.create\"]\ncheck = \"~/x/run\"\n",
        )),
        Some(&tier(
            "/repo/.linear.toml",
            "[hooks.x]\non = [\"comment.create\"]\ncheck = \"hooks/x/run\"\n",
        )),
        Some(Path::new("/repo")),
        Some("/home/me"),
    );
    assert!(config.hooks.is_empty());
    assert_eq!(
        scopes(&config),
        [(
            Some("x"),
            &Scope::Ops(vec![Op::IssueCreate, Op::CommentCreate])
        )]
    );
    assert_eq!(
        config.problems[0].message,
        "hook x is declared in both /home/me/.config/linear/linear.toml and /repo/.linear.toml"
    );
}

#[test]
fn a_program_beside_its_config_file_is_refused() {
    for program in ["run", "./run", "../repo/run", "/repo/./run"] {
        let config = project(&format!(
            "[hooks.x]\non = [\"issue.create\"]\ncheck = \"{program}\"\n"
        ));
        assert!(config.hooks.is_empty(), "{program}");
        let [problem] = config.problems.as_slice() else {
            panic!("{program}: {:?}", config.problems)
        };
        assert_eq!(problem.scope, Scope::Ops(vec![Op::IssueCreate]));
        assert!(
            problem
                .message
                .contains("is in the config file's own directory"),
            "{}",
            problem.message
        );
        assert_eq!(problem.hint, OWN_DIRECTORY_HINT);
    }
    let global = load(
        Some(&tier(
            "/home/me/.config/linear/linear.toml",
            "[hooks.x]\non = [\"issue.create\"]\ncheck = \"~/.config/linear/run\"\n",
        )),
        None,
        None,
        Some("/home/me"),
    );
    assert_eq!(global.problems.len(), 1);
    let nested = project("[hooks.x]\non = [\"issue.create\"]\ncheck = \"hooks/x/run\"\n");
    assert!(nested.problems.is_empty());
}

#[cfg(unix)]
#[test]
fn a_link_to_the_config_directory_is_the_same_directory() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::os::unix::fs::symlink(dir.path(), dir.path().join("alias")).expect("symlink");
    let config_path = dir.path().join(".linear.toml");
    let config = load(
        None,
        Some(&ConfigTier {
            path: config_path,
            table: "[hooks.x]\non = [\"issue.create\"]\ncheck = \"alias/run\"\n"
                .parse()
                .expect("valid TOML"),
        }),
        Some(dir.path()),
        None,
    );
    assert_eq!(config.problems.len(), 1, "{:?}", config.problems);
}

#[test]
fn a_repeated_unknown_operation_is_a_repeat() {
    let config = project(
        "[hooks.x]\non = [\"comment.create\", \"issue.fly\", \"issue.fly\"]\ncheck = \"hooks/x/run\"\n",
    );
    assert!(config.hooks.is_empty());
    assert_eq!(
        scopes(&config),
        [(Some("x"), &Scope::Ops(vec![Op::CommentCreate]))]
    );
    assert!(
        config.problems[0]
            .message
            .ends_with("`on` names an operation twice")
    );
    // The note names it once.
    assert_eq!(config.notes.len(), 1);
    assert_eq!(config.notes[0].matches("issue.fly").count(), 1);
}

#[test]
fn a_rewrite_runs_only_on_writes_that_send_markdown() {
    let config = project(
        "[hooks.comment]\non = [\"comment.create\"]\nrewrite = \"hooks/comment/run\"\n\
         [hooks.create]\non = [\"issue.create\"]\nrewrite = \"hooks/create/run\"\n\
         [hooks.both]\non = [\"issue.create\", \"comment.create\"]\nrewrite = \"hooks/both/run\"\n\
         [hooks.later]\non = [\"issue.create\", \"issue.fly\"]\nrewrite = \"hooks/later/run\"\n\
         [hooks.prose]\non = [\"document.update\", \"issue.update\", \"initiative-update.create\"]\nrewrite = \"hooks/prose/run\"\n\
         [hooks.update]\non = [\"comment.create\", \"project.delete\", \"issue.delete\"]\nrewrite = \"hooks/update/run\"\n",
    );
    let runs = config
        .hooks
        .iter()
        .map(|hook| (hook.id.as_str(), hook.on.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        runs,
        [
            ("both", vec![Op::IssueCreate, Op::CommentCreate]),
            ("comment", vec![Op::CommentCreate]),
            ("create", vec![Op::IssueCreate]),
            ("later", vec![Op::IssueCreate]),
            (
                "prose",
                vec![
                    Op::IssueUpdate,
                    Op::DocumentUpdate,
                    Op::InitiativeUpdateCreate
                ]
            ),
        ]
    );
    // A check-only operation anywhere in `on` stops every operation the
    // hook names.
    assert_eq!(
        scopes(&config),
        [(
            Some("update"),
            &Scope::Ops(vec![Op::IssueDelete, Op::CommentCreate, Op::ProjectDelete])
        )]
    );
    assert_eq!(
        config.problems[0].message,
        "invalid config file /repo/.linear.toml: [hooks.update]: `issue.delete` and `project.delete` can only be checked, not rewritten"
    );
    let hint = &config.problems[0].hint;
    for op in Op::ALL {
        assert_eq!(
            hint.contains(&format!("`{op}`")),
            op.rewritable(),
            "{op}: {hint}"
        );
    }
}

/// The trust digest hashes `ops()`, operations in `Op` order, so a hook
/// approved by an earlier version keeps its approval only while the
/// operations it knew keep their names and their order.
#[test]
fn a_hooks_operations_keep_their_names_and_order() {
    let config = project(
        "[hooks.credit]\non = [\"comment.create\", \"issue.update\", \"issue.create\"]\nrewrite = \"hooks/credit/run\"\n",
    );
    assert_eq!(
        config.hooks[0].ops(),
        "issue.create, issue.update, comment.create"
    );
}
