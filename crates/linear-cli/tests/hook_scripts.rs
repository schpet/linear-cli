//! Hook scripts that name their interpreter on a `#!` line, run by the built
//! `linear` on every OS: Windows does not read `#!` lines, so `linear` does.
//!
//! `tests/cli` covers hooks in depth but only runs on Unix. These tests use a
//! sandbox of their own that works on Windows too, and `issue update --dry-run`,
//! which reaches the hooks without any request to the API. Those that run
//! Node.js are ignored by default; CI runs them with `-- --ignored`.
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

/// Where the global config's hooks live, relative to the config: a name with
/// a space and an `&` in it, which must reach the interpreter as one argument.
const HOOK_DIR: &str = "hooks/gate & co";

const UPDATE: [&str; 6] = ["issue", "update", "ENG-1", "--title", "New", "--dry-run"];

struct Sandbox {
    root: tempfile::TempDir,
    path: OsString,
}

impl Sandbox {
    /// A sandbox whose `PATH` holds only `path`.
    fn new(path: &[PathBuf]) -> Self {
        let root = tempfile::tempdir().expect("temp dir");
        for dir in ["home", "config/linear", "cwd", "empty"] {
            std::fs::create_dir_all(root.path().join(dir)).expect("create sandbox dir");
        }
        // The Node hooks check that they run in the caller's directory.
        std::fs::write(root.path().join("cwd/marker"), "").expect("write marker");
        let path = if path.is_empty() {
            root.path().join("empty").into_os_string()
        } else {
            std::env::join_paths(path).expect("join PATH")
        };
        Self { root, path }
    }

    fn with_node() -> Self {
        Self::new(&[node_dir()])
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.path().join(rel)
    }

    /// Declares the global check `gate` on `issue.update`, running `program`.
    fn gate(&self, program: &str) -> &Self {
        self.global(&format!(
            "[hooks.gate]\non = [\"issue.update\"]\ncheck = \"{HOOK_DIR}/{program}\"\n"
        ))
    }

    fn global(&self, toml: &str) -> &Self {
        std::fs::write(self.path("config/linear/linear.toml"), toml).expect("write config");
        self
    }

    /// Writes `contents` to `name` in the hook directory, executable on Unix.
    fn hook(&self, name: &str, contents: &str) -> &Self {
        let dir = self.path("config/linear").join(HOOK_DIR);
        std::fs::create_dir_all(&dir).expect("create hook dir");
        let file = dir.join(name);
        std::fs::write(&file, contents).expect("write hook");
        executable(&file);
        self
    }

    fn run(&self, args: &[&str]) -> Run {
        let mut command = Command::new(env!("CARGO_BIN_EXE_linear"));
        command
            .args(args)
            .current_dir(self.path("cwd"))
            .env_clear()
            .env("PATH", &self.path)
            .env("NO_COLOR", "1")
            .env("LINEAR_IGNORE_ENV_FILE", "1")
            .env("LINEAR_API_KEY", "lin_api_test_key")
            // Nothing listens there: a request would fail the test.
            .env("LINEAR_GRAPHQL_ENDPOINT", "http://127.0.0.1:9/graphql");
        if cfg!(windows) {
            command
                .env("APPDATA", self.path("config"))
                .env("LOCALAPPDATA", self.path("home"))
                .env("USERPROFILE", self.path("home"));
            // Windows needs these to start programs and open sockets.
            for name in ["SystemRoot", "SystemDrive", "TEMP", "TMP"] {
                if let Some(value) = std::env::var_os(name) {
                    command.env(name, value);
                }
            }
        } else {
            command
                .env("HOME", self.path("home"))
                .env("XDG_CONFIG_HOME", self.path("config"));
        }
        let output = command.output().expect("run linear");
        Run::from(output)
    }
}

#[cfg(unix)]
fn executable(file: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))
        .expect("make hook executable");
}

#[cfg(not(unix))]
fn executable(_file: &Path) {}

/// The directory of the Node.js that `node` on this test's `PATH` runs,
/// asked of Node itself so that version manager shims resolve.
fn node_dir() -> PathBuf {
    let output = Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .expect("these tests run Node.js: install it and put `node` on PATH");
    assert!(output.status.success(), "node failed: {output:?}");
    let exe = PathBuf::from(String::from_utf8(output.stdout).expect("UTF-8 path").trim());
    exe.parent().expect("node is in a directory").to_path_buf()
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl From<Output> for Run {
    fn from(output: Output) -> Self {
        Self {
            code: output.status.code(),
            stdout: String::from_utf8(output.stdout).expect("UTF-8 stdout"),
            stderr: String::from_utf8(output.stderr).expect("UTF-8 stderr"),
        }
    }
}

impl Run {
    #[track_caller]
    fn exits(&self, code: i32) -> &Self {
        assert_eq!(self.code, Some(code), "{self}");
        self
    }

    #[track_caller]
    fn stderr_has(&self, text: &str) -> &Self {
        assert!(self.stderr.contains(text), "stderr lacks {text:?}\n{self}");
        self
    }
}

impl std::fmt::Display for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "exit: {:?}\n--- stdout\n{}\n--- stderr\n{}",
            self.code, self.stdout, self.stderr
        )
    }
}

/// A Node check that verifies what it reads and where it runs, then refuses.
const NODE_CHECK: &str = r#"#!/usr/bin/env node
const fs = require("fs");
const envelope = JSON.parse(fs.readFileSync(0, "utf8"));
if (envelope.op !== "issue.update" || envelope.input.title !== "New") {
  console.error("unexpected write: " + JSON.stringify(envelope));
  process.exit(1);
}
if (!fs.existsSync("marker")) {
  console.error("not run in the caller's directory: " + process.cwd());
  process.exit(1);
}
console.error("set an estimate with --estimate <points>");
process.exitCode = 2;
"#;

/// The script from #342: an extensionless file whose `#!` line names Node.
#[test]
#[ignore = "requires Node.js"]
fn a_node_check_runs_on_every_os() {
    let sandbox = Sandbox::with_node();
    sandbox.gate("run").hook("run", NODE_CHECK);
    // Windows prefers `run.exe` to an extensionless `run` it is asked to start.
    sandbox.hook("run.exe", "not a program");
    sandbox
        .run(&UPDATE)
        .exits(6)
        .stderr_has("gate: set an estimate with --estimate <points>");
}

/// `env -S` passes the line's arguments to Node; Windows editors may save
/// the script with CRLF line endings, which Unix cannot run.
#[test]
#[ignore = "requires Node.js"]
fn a_node_rewrite_gets_the_arguments_of_its_shebang() {
    let script = [
        "#!/usr/bin/env -S node --no-warnings",
        "import { readFileSync } from \"node:fs\";",
        "if (!process.execArgv.includes(\"--no-warnings\")) {",
        "  console.error(\"started without --no-warnings: \" + process.execArgv.join(\" \"));",
        "  process.exit(1);",
        "}",
        "const envelope = JSON.parse(readFileSync(0, \"utf8\"));",
        "envelope.input.title = \"Rewritten\";",
        "process.stdout.write(JSON.stringify(envelope));",
        "",
    ]
    .join(if cfg!(windows) { "\r\n" } else { "\n" });
    let sandbox = Sandbox::with_node();
    sandbox
        .global(&format!(
            "[hooks.title]\non = [\"issue.update\"]\nrewrite = \"{HOOK_DIR}/rewrite.mjs\"\n"
        ))
        .hook("rewrite.mjs", &script);
    let run = sandbox.run(&UPDATE);
    run.exits(0);
    let preview: Value = serde_json::from_str(&run.stdout).expect("the preview is JSON");
    assert_eq!(preview["input"]["title"], "Rewritten", "{run}");
}

/// A project hook is approved before anything about its program is
/// looked up, so a missing interpreter cannot hide that it is untrusted.
#[test]
fn an_untrusted_project_hook_is_not_started() {
    let sandbox = Sandbox::new(&[]);
    std::fs::write(
        sandbox.path("cwd/.linear.toml"),
        "[hooks.gate]\non = [\"issue.update\"]\ncheck = \"hooks/gate/run\"\n",
    )
    .expect("write project config");
    std::fs::create_dir_all(sandbox.path("cwd/hooks/gate")).expect("create hook dir");
    std::fs::write(
        sandbox.path("cwd/hooks/gate/run"),
        "#!/usr/bin/env nosuchtool\n",
    )
    .expect("write hook");
    executable(&sandbox.path("cwd/hooks/gate/run"));
    sandbox
        .run(&UPDATE)
        .exits(1)
        .stderr_has("Hook gate is new or changed and has not been trusted");
}

#[cfg(windows)]
mod windows {
    use super::*;

    #[test]
    fn a_batch_file_runs_directly() {
        let sandbox = Sandbox::new(&[]);
        sandbox.gate("RUN.CMD").hook(
            "RUN.CMD",
            "@echo off\r\nmore >nul\r\necho Not today 1>&2\r\nexit /b 2\r\n",
        );
        sandbox.run(&UPDATE).exits(6).stderr_has("gate: Not today");
    }

    #[test]
    fn a_missing_interpreter_is_named() {
        let sandbox = Sandbox::new(&[]);
        sandbox
            .gate("run")
            .hook("run", "#!/usr/bin/env nosuchtool\nexit 2\n");
        sandbox.run(&["config", "check"]).exits(0);
        sandbox
            .run(&UPDATE)
            .exits(1)
            .stderr_has("its `#!` line runs `nosuchtool`, and nosuchtool.exe is not on PATH")
            .stderr_has("Install nosuchtool");
        let mut skipped = UPDATE.to_vec();
        skipped.extend(["--skip-hook", "gate"]);
        sandbox.run(&skipped).exits(0);
    }

    #[test]
    fn a_script_without_a_shebang_says_how_to_run_it() {
        let sandbox = Sandbox::new(&[]);
        sandbox.gate("run").hook("run", "console.log(1)\n");
        sandbox
            .run(&UPDATE)
            .exits(1)
            .stderr_has("Could not run hook gate")
            .stderr_has("such as `#!/usr/bin/env node`");
    }

    #[test]
    fn a_shebang_that_differs_on_unix_is_refused() {
        let sandbox = Sandbox::new(&[]);
        sandbox
            .gate("run")
            .hook("run", "#!/usr/bin/env node --no-warnings\n");
        sandbox
            .run(&UPDATE)
            .exits(1)
            .stderr_has("is not a `#!` line linear can run on Windows")
            .stderr_has("`#!/usr/bin/env -S deno run` to pass arguments");
    }
}
