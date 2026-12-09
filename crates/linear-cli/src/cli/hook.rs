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
    /// them changes. Global hooks are always trusted. This needs a
    /// terminal: an agent must ask the user to run it.
    Trust(HookTrust),
    /// Print the JSON Schema of what a hook reads and a rewrite prints
    ///
    /// The schema's root validates the JSON a hook reads on stdin,
    /// `#/$defs/CommentRewrite` the `{"body": …}` a comment rewrite prints,
    /// and `#/$defs/IssueCreateRewrite` the `{"description": …}` a rewrite
    /// of a new issue prints. It describes this version of linear. Save it with
    /// `linear hook schema > hook.schema.json`. It needs no login or
    /// config.
    Schema,
}

#[derive(Debug, Args)]
pub struct HookTrust {
    /// The hook's ID, as in [hooks.<ID>]
    #[arg(value_parser = NonBlank)]
    pub id: String,
}
