//! `linear hook`: trust in project hooks, and the hook input schema.
mod trust;

use crate::cli::hook::HookCommand;
use crate::ctx::Ctx;
use crate::error::Result;
use crate::platform::output::Stdout;

pub fn run(ctx: &Ctx, command: &HookCommand) -> Result<()> {
    match command {
        HookCommand::Trust(args) => trust::run(ctx, args),
        HookCommand::Schema => unreachable!("handled before configuration loads"),
    }
}

/// Prints the hook input schema. It needs no config, login or network.
pub fn schema() -> Result<()> {
    let schema = serde_json::to_string_pretty(&crate::hook::schema()).expect("a schema encodes");
    let stdout = Stdout::new();
    stdout.write(format!("{schema}\n").as_bytes())?;
    stdout.flush()
}
