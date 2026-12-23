//! The command-line grammar. Each command owns its typed arguments; values are
//! parsed here, at the boundary, so commands receive checked types.
use std::path::PathBuf;

use clap::{Args, Command, CommandFactory, Parser, Subcommand, ValueEnum, ValueHint};

use values::NonBlank;

pub(crate) use limit::Limit;
pub(crate) mod api;
pub(crate) mod attachment;
pub(crate) mod auth;
pub(crate) mod completions;
pub(crate) mod config;
pub(crate) mod cycle;
pub(crate) mod document;
pub(crate) mod hook;
pub(crate) mod initiative;
pub(crate) mod initiative_update;
pub(crate) mod issue;
pub(crate) mod label;
mod limit;
pub(crate) mod markdown;
pub(crate) mod milestone;
pub(crate) mod notification;
pub(crate) mod project;
pub(crate) mod project_update;
pub(crate) mod release_note;
pub(crate) mod schema;
pub(crate) mod skill;
pub(crate) mod team;
pub(crate) mod template;
pub(crate) mod user;
pub(crate) mod values;

#[cfg(test)]
mod tests;

/// Shown under `--help` for commands that take Markdown text.
const LINEAR_MARKDOWN: &str = "\
Linear Markdown is not GitHub Markdown, and mistakes in it give no error:
- Mention a person with their bare profile URL. `@name`, `@[Name](id)` and
  `[Name](url)` stay plain text and notify nobody. Get the URL from the `url`
  field of `linear team members <TEAM> --json`.
- Refer to an issue by its bare URL, from `linear issue url <ID>`, not its ID.
- Collapse a section with `+++ [title]` and a closing `+++`, not `<details>`.
- Pass text of more than one line in a file: a quoted `\\n` is not a line break.
Run `linear markdown` for examples and the full rules.";

/// What each exit status means. `linear --help` and the agent guide both print
/// it, so it is written once.
macro_rules! exit_status {
    () => {
        "\
Exit status:
  0    Success
  1    Any other failure, including GraphQL errors such as an invalid query
  2    Usage error: bad flags or values, rejected before anything is sent
  3    Not found: an issue, team, or other entity the command looked up
  4    Authentication: no usable login, or Linear rejected it or its renewal
  5    Unavailable: Linear could not be reached (also to renew an OAuth
       login), timed out, rate limited the request, or failed with a
       server error. A create or update may still have taken effect
  6    A pre-write hook refused the write
  130  Cancelled at a prompt or in the editor

A bulk command that fails for several reasons exits with the first of 4, 5,
1, 3 among them."
    };
}

pub(crate) const EXIT_STATUS: &str = exit_status!();

const ENVIRONMENT: &str = concat!(
    "\
Environment:
  LINEAR_API_KEY            API key to use instead of a stored credential
  LINEAR_TEAM_ID            Default team key
  LINEAR_DEBUG=1            Show the details and causes of errors
  LINEAR_IGNORE_ENV_FILE=1  Do not load .env files
  LINEAR_OAUTH_CLIENT_ID    Client id of your own OAuth app for new OAuth logins
                            (process environment only, not .env)

Scalar .linear.toml settings can also be set with LINEAR_* variables; run
`linear config` to write one for the current repository. Template preferences
use [templates] / [template-aliases], --config-file and --config.

",
    exit_status!()
);

/// Work with Linear from the command line
#[derive(Debug, Parser)]
#[command(
    name = "linear",
    version,
    arg_required_else_help = true,
    max_term_width = 100,
    after_long_help = ENVIRONMENT,
)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,
    #[command(subcommand)]
    pub command: RootCommand,
}

/// Options every command accepts.
#[derive(Debug, Args)]
#[command(next_help_heading = "Global options")]
pub struct GlobalArgs {
    /// Workspace to use, by the name its credential is stored under
    #[arg(
        long,
        global = true,
        value_name = "SLUG",
        value_parser = NonBlank,
        display_order = 1000
    )]
    pub workspace: Option<String>,
    /// Never prompt; fail instead when a required value is missing
    #[arg(long, global = true, alias = "no-interactive", display_order = 1001)]
    pub no_input: bool,
    /// Template-only TOML overlay (repeatable; files apply in order before all --config values)
    #[arg(long, global = true, value_name = "FILE", display_order = 1002)]
    pub config_file: Vec<PathBuf>,
    /// Template preference KEY=TOML-VALUE (repeatable; values apply in order after all files)
    ///
    /// Example: --config 'templates.skill_issue_comment="Ask before posting."'
    #[arg(
        long,
        global = true,
        value_name = "KEY=TOML-VALUE",
        display_order = 1003
    )]
    pub config: Vec<String>,
    /// Enable experimental template features for this invocation
    ///
    /// Set `templates = true` under [experimental] in your Linear config to
    /// enable them persistently.
    #[arg(long, global = true, display_order = 1004)]
    pub experimental_templates: bool,
}

#[derive(Debug, Subcommand)]
pub enum RootCommand {
    /// Manage issues
    #[command(alias = "i")]
    Issue(issue::Issue),
    /// List, update and delete issue attachments
    ///
    /// Add one with `linear issue attach` or `linear issue link`.
    Attachment(attachment::Attachment),
    /// Manage projects
    #[command(alias = "p")]
    Project(project::Project),
    /// Post, edit and list project status updates
    #[command(alias = "pu")]
    ProjectUpdate(project_update::ProjectUpdate),
    /// Manage project milestones
    #[command(alias = "m")]
    Milestone(milestone::Milestone),
    /// View team cycles
    #[command(alias = "cy")]
    Cycle(cycle::Cycle),
    /// Manage initiatives
    #[command(alias = "init")]
    Initiative(initiative::Initiative),
    /// Post, edit and list initiative status updates
    #[command(alias = "iu")]
    InitiativeUpdate(initiative_update::InitiativeUpdate),
    /// Manage documents
    #[command(aliases = ["docs", "doc"])]
    Document(document::Document),
    /// Manage release notes
    ReleaseNote(release_note::ReleaseNote),
    /// Manage issue labels and groups
    #[command(alias = "l")]
    Label(label::Label),
    /// Browse issue, project and document templates
    ///
    /// Apply one with `linear issue create --template` or
    /// `linear project create --template`.
    Template(template::Template),
    /// Manage teams
    #[command(alias = "t")]
    Team(team::Team),
    /// List workspace members
    #[command(alias = "u")]
    User(user::User),
    /// Read, snooze and archive the notifications in your inbox
    Notification(notification::Notification),
    /// Log in to workspaces and manage their credentials
    Auth(auth::Auth),
    /// Trust project pre-write hooks, programs that check or rewrite writes before they are sent
    ///
    /// Pre-write hooks are declared under [hooks.<ID>] in the global or project
    /// config. A project hook runs only after the user approves it with
    /// `linear hook trust <ID>`. `linear hook schema` prints the JSON
    /// Schema of what a hook reads.
    Hook(hook::Hook),
    /// Generate project config, check it or inspect template preferences
    ///
    /// Without a subcommand, writes .linear.toml for the current repository,
    /// asking for settings the flags leave out. `config list` and `config get`
    /// inspect templates only. `config check` validates loaded settings and
    /// reports ignored options. All three subcommands work without login or
    /// network access.
    #[command(alias = "configure")]
    Config(config::Config),
    /// Send a raw GraphQL request to the Linear API
    ///
    /// Pass the GraphQL document as one quoted argument or on stdin. A leading
    /// `query` or `mutation` keyword belongs inside that document.
    Api(api::Api),
    /// Print the Linear GraphQL schema
    Schema(schema::Schema),
    /// Print shell completions
    ///
    /// Load them from your shell's startup file:
    ///
    ///   bash (~/.bashrc):                   source <(linear completions bash)
    ///   zsh (~/.zshrc):                     source <(linear completions zsh)
    ///   fish (~/.config/fish/config.fish):  linear completions fish | source
    ///   elvish (rc.elv):                    eval (linear completions elvish | slurp)
    ///   powershell ($PROFILE):              linear completions powershell | Out-String | Invoke-Expression
    ///
    /// The script asks linear for candidates as you type, so load it at shell
    /// startup rather than saving it to a file.
    #[command(verbatim_doc_comment)]
    Completions(completions::Completions),
    /// Explain Linear-flavored Markdown: mentions, issue references and collapsible sections
    #[command(long_about = include_str!("markdown.txt").trim_end())]
    Markdown(markdown::Markdown),
    /// Teach coding agents to use linear
    ///
    /// `linear skill show` prints a guide to this CLI written for coding
    /// agents, and `linear skill setup` installs a small skill that tells an
    /// agent to read it. The guide ships in this binary, so upgrading linear
    /// also updates what agents read.
    ///
    /// Run `linear skill setup` once per account, and `linear skill status`
    /// to see what is installed.
    Skill(skill::Skill),
}

/// The `--dry-run` long help of a comment command that takes --attach: the
/// [`HookArgs`] text, and what happens to the files.
pub(crate) const DRY_RUN_WITH_ATTACH: &str = "Run the pre-write hooks and print the writes as JSON instead of sending them\n\n\
Nothing is uploaded or changed, and nothing asks for confirmation. The output is one JSON \
envelope per write, in the order the writes would be sent, after any rewrites, which is what the \
checks saw: {\"v\":1,\"op\":…,\"workspace\":…,\"input\":{…}}. With --attach, a file.upload \
envelope for each file comes first, then the comment.create. The links of the files are added only \
when the comment is sent, so they are not in it.";

/// The flags of a command whose writes pre-write hooks check.
#[derive(Debug, Args)]
pub struct HookArgs {
    /// Run the pre-write hooks and print the writes as JSON instead of sending them
    ///
    /// Nothing is uploaded or changed, and nothing asks for confirmation.
    /// The output is one JSON envelope per write, in the order the writes
    /// would be sent, after any rewrites, which is what the checks saw:
    /// {"v":1,"op":…,"workspace":…,"input":{…}}, with "id" before "input"
    /// for an update. A command with nothing to change prints none and says
    /// so on stderr.
    #[arg(long)]
    pub dry_run: bool,
    /// Do not run this pre-write hook for this write; repeatable
    ///
    /// Only skip a hook when the user asks for it. A hook whose definition
    /// is invalid can be skipped too, while it is fixed.
    #[arg(long, value_name = "ID", value_parser = NonBlank)]
    pub skip_hook: Vec<String>,
}

/// Skips the confirmation prompt of a destructive command.
#[derive(Debug, Args)]
pub struct ConfirmArgs {
    /// Do not ask for confirmation
    #[arg(long, short = 'y', aliases = ["force", "confirm"], short_alias = 'f')]
    pub yes: bool,
}

/// [`ConfirmArgs`] without the `-f`/`--force` spellings, for commands where
/// those mean something else.
#[derive(Debug, Args)]
pub struct YesArgs {
    /// Do not ask for confirmation
    #[arg(long, short = 'y', alias = "confirm")]
    pub yes: bool,
}

/// Several targets at once instead of the positional argument.
#[derive(Debug, Args)]
pub struct BulkArgs {
    /// Act on several at once instead of one
    #[arg(long, value_name = "IDS", num_args = 0.., value_parser = NonBlank)]
    pub bulk: Option<Vec<String>>,
    /// Read the IDs from a file, one per line
    #[arg(long, value_name = "FILE", value_hint = ValueHint::FilePath)]
    pub bulk_file: Option<PathBuf>,
    /// Read the IDs from stdin, one per line
    #[arg(long)]
    pub bulk_stdin: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum AgentSessionStatus {
    Pending,
    Active,
    Complete,
    #[value(alias = "awaitingInput")]
    AwaitingInput,
    Error,
    Stale,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum TemplateType {
    Issue,
    Project,
    Document,
}

pub fn command() -> Command {
    Cli::command()
}

/// Parses the process arguments, exiting with a usage error (or help) when
/// they do not parse.
pub fn parse() -> Cli {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    Cli::try_parse_from(&args).unwrap_or_else(|error| {
        let command = command();
        let error = suggest_names(error, &command, &args);
        suggest_flag_names(error, &command, &args).exit()
    })
}

/// The commands `args` names, from the root down to the deepest one found.
fn command_path<'a>(root: &'a Command, args: &[std::ffi::OsString]) -> Vec<&'a Command> {
    let mut path = vec![root];
    for arg in args.iter().skip(1).filter_map(|arg| arg.to_str()) {
        let current = *path.last().expect("the path starts at the root");
        if let Some(subcommand) = current.find_subcommand(arg) {
            path.push(subcommand);
        }
    }
    path
}

/// An unknown flag's "similar argument" tip names the flag itself, not a
/// hidden alias of it (`--confirm` is kept for old scripts; `--yes` is the
/// flag the usage line and help show).
fn suggest_flag_names(
    mut error: clap::Error,
    root: &Command,
    args: &[std::ffi::OsString],
) -> clap::Error {
    use clap::error::{ContextKind, ContextValue};

    let Some(ContextValue::String(suggested)) = error.get(ContextKind::SuggestedArg) else {
        return error;
    };
    let Some(alias) = suggested.strip_prefix("--") else {
        return error;
    };
    let canonical = command_path(root, args)
        .into_iter()
        .flat_map(Command::get_arguments)
        .find(|arg| {
            arg.get_all_aliases()
                .is_some_and(|aliases| aliases.contains(&alias))
        })
        .and_then(clap::Arg::get_long);
    if let Some(long) = canonical {
        error.insert(
            ContextKind::SuggestedArg,
            ContextValue::String(format!("--{long}")),
        );
    }
    error
}

/// An unknown subcommand's "similar subcommand" tip names only real
/// subcommands: clap also matches short aliases and hidden commands kept
/// only to report their removal, which make poor suggestions.
fn suggest_names(
    mut error: clap::Error,
    root: &Command,
    args: &[std::ffi::OsString],
) -> clap::Error {
    use clap::error::{ContextKind, ContextValue};

    let Some(ContextValue::Strings(suggested)) = error.get(ContextKind::SuggestedSubcommand) else {
        return error;
    };
    let parent = *command_path(root, args)
        .last()
        .expect("the path starts at the root");
    let names: Vec<String> = suggested
        .iter()
        .filter(|name| {
            parent.get_subcommands().any(|subcommand| {
                !subcommand.is_hide_set() && subcommand.get_name() == name.as_str()
            })
        })
        .cloned()
        .collect();
    if names.is_empty() {
        error.remove(ContextKind::SuggestedSubcommand);
    } else {
        error.insert(
            ContextKind::SuggestedSubcommand,
            ContextValue::Strings(names),
        );
    }
    error
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VariableAssignment {
    pub key: String,
    pub value: String,
}

pub(crate) fn variable_assignment(value: &str) -> Result<VariableAssignment, String> {
    let (key, value) = value
        .split_once('=')
        .ok_or_else(|| format!("expected key=value, got {value:?}"))?;
    Ok(VariableAssignment {
        key: key.to_owned(),
        value: value.to_owned(),
    })
}
