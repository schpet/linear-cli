//! Pre-write hooks in a command group's tests: the envelopes `--dry-run`
//! prints, and global checks that refuse writes.
use serde_json::Value;

use super::{Cli, MockLinear};

const GLOBAL_CONFIG: &str = "home/.config/linear/linear.toml";

/// Every envelope `args` prints with `--dry-run`, in order, checking that
/// it succeeded and sent no mutation or upload.
#[track_caller]
pub fn dry_run(api: &MockLinear, cli: &Cli, args: &[&str]) -> Vec<Value> {
    let mut args = args.to_vec();
    args.push("--dry-run");
    let run = cli.run(&args);
    run.success();
    assert_no_writes(api);
    serde_json::Deserializer::from_str(&run.stdout)
        .into_iter::<Value>()
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_else(|error| panic!("{error}\n{run}"))
}

/// `cli` with a global check `gate` on each of `ops` that refuses every
/// write.
pub fn refusing(cli: Cli, ops: &[&str]) -> Cli {
    gate(cli, ops, "echo 'Not today' >&2\nexit 2")
}

/// `cli` with a global check `gate` on each of `ops` that refuses only a
/// write whose envelope contains `needle`.
pub fn refusing_when(cli: Cli, ops: &[&str], needle: &str) -> Cli {
    gate(
        cli,
        ops,
        &format!("case \"$(cat)\" in *'{needle}'*) echo 'Not this one' >&2; exit 2 ;; esac"),
    )
}

fn gate(cli: Cli, ops: &[&str], script: &str) -> Cli {
    let on = ops
        .iter()
        .map(|op| format!("\"{op}\""))
        .collect::<Vec<_>>()
        .join(", ");
    cli.file(
        GLOBAL_CONFIG,
        &format!("[hooks.gate]\non = [{on}]\ncheck = \"~/gate/run\"\n"),
    )
    .script("home/gate/run", script)
}

/// Checks that no mutation or upload reached the API.
#[track_caller]
pub fn assert_no_writes(api: &MockLinear) {
    for request in api.requests() {
        assert_ne!(request.method, "PUT", "{:?}", api.operations());
        assert!(
            !request.query.trim_start().starts_with("mutation"),
            "{:?} sent a mutation: {:?}",
            request.operation,
            api.operations()
        );
    }
}
