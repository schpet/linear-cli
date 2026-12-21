use clap::{Args, Subcommand};

use super::values::NonBlank;

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct Hook {
    #[command(subcommand)]
    pub command: HookCommand,
}

#[derive(Debug, Subcommand)]
pub enum HookCommand {
    /// Review a project hook and approve or decline running it
    ///
    /// Shows where the hook is declared, what it runs on and every file in
    /// its program's directory, then asks. The decision holds until any of
    /// them changes, in every git worktree and jj workspace of the
    /// repository. Global hooks are always trusted. This needs a terminal:
    /// an agent must ask the user to run it.
    Trust(HookTrust),
    /// Print the JSON Schema of the writes a hook reads and a rewrite prints
    ///
    /// It validates the JSON a hook reads on stdin, which a rewrite prints
    /// back with its text changed. It describes this version of linear. Save
    /// it with `linear hook schema > hook.schema.json`. It needs no login or
    /// config.
    Schema,
}

#[derive(Debug, Args)]
pub struct HookTrust {
    /// The hook's ID, as in [hooks.<ID>]
    #[arg(value_parser = NonBlank)]
    pub id: String,
}
