use clap::{Args, Subcommand};

use super::values::NonBlank;

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct Auth {
    #[command(subcommand)]
    pub command: AuthCommand,
}

#[derive(Debug, Subcommand)]
pub enum AuthCommand {
    /// Log in to a workspace with an API key or with OAuth in your browser
    ///
    /// On a terminal, with no --key, no piped key and no --oauth, it asks
    /// which: "API key" (the default) or "OAuth (log in with your browser)".
    /// Otherwise it logs in with the API key from --key or stdin.
    ///
    /// The OAuth login prints a link to Linear's consent page on stderr and
    /// opens it in a browser, unless --no-browser is given or the session
    /// looks remote (SSH_CONNECTION, SSH_CLIENT or SSH_TTY set; on Linux,
    /// neither DISPLAY nor WAYLAND_DISPLAY set). Approve there, and the
    /// browser returns to this machine on http://127.0.0.1:47653. If that
    /// browser runs on another machine, either forward the port first
    /// (ssh -o ExitOnForwardFailure=yes -L 127.0.0.1:47653:127.0.0.1:47653
    /// <host>) or, on a terminal, paste the URL the browser lands on when
    /// the CLI asks for it. The login gives up after 10 minutes.
    ///
    /// The login is stored for the workspace you approved, replacing any login
    /// stored for it. With --workspace, approving a different workspace is
    /// refused. Logins go in the system keyring unless --plaintext is given,
    /// with one exception: when the credentials file already stores logins
    /// as plaintext, an API key login is added to it as plaintext too (run
    /// `linear auth migrate` first to move them all to the keyring). An
    /// OAuth login is refused there without --plaintext.
    #[command(verbatim_doc_comment)]
    Login(AuthLogin),
    /// Remove a workspace's credential, revoking an OAuth login at Linear
    ///
    /// An OAuth login is revoked at Linear first, and kept if Linear cannot
    /// be reached to revoke it; --local-only forgets it without revoking. An
    /// API key is only forgotten: revoke it at
    /// https://linear.app/settings/account/security.
    #[command(verbatim_doc_comment)]
    Logout(AuthLogout),
    /// List the workspaces you are logged in to, with how each is authenticated
    List(AuthList),
    /// Set the workspace used when none is named
    Default(AuthDefault),
    /// Print the API key or OAuth access token in use
    ///
    /// With an API key, this prints the key, which Linear takes as the whole
    /// Authorization header value. With an OAuth login, it prints the access
    /// token, renewed first if it expires within 5 minutes; Linear documents
    /// it as `Authorization: Bearer <token>`.
    ///
    /// --header prints the complete header line for either kind, ready for
    /// curl:
    ///
    ///   linear auth token --header | curl -s -H @- -H "Content-Type: application/json" \
    ///     -d '{"query": "{ viewer { id } }"}' https://api.linear.app/graphql
    #[command(verbatim_doc_comment)]
    Token(AuthToken),
    /// Show who you are logged in as
    Whoami(AuthWhoami),
    /// Move API keys and OAuth logins from the credentials file to the system keyring
    Migrate(AuthMigrate),
}

#[derive(Debug, Args)]
pub struct AuthLogin {
    /// API key; asked for, or read from stdin when it is piped
    #[arg(long, short, value_parser = NonBlank, conflicts_with = "oauth")]
    pub key: Option<String>,
    /// Log in with OAuth in your browser, without asking; stdin must not carry a key
    #[arg(long)]
    pub oauth: bool,
    /// Print the OAuth link without opening a browser. Requires --oauth
    #[arg(long, requires = "oauth", conflicts_with = "key")]
    pub no_browser: bool,
    /// Store the login (API key or OAuth) in the credentials file instead of the system keyring
    ///
    /// When your logins are in the keyring, this moves the whole credentials file to plaintext:
    /// the other workspaces' API keys are copied out of the keyring into the file. It is refused
    /// while another workspace's OAuth login is in the keyring, or while a workspace is named
    /// `default` or `workspaces`. Without it, an API key still goes in the credentials file when
    /// that file already holds plaintext logins; `linear auth migrate` moves them to the keyring
    #[arg(long)]
    pub plaintext: bool,
}

#[derive(Debug, Args)]
pub struct AuthLogout {
    /// Workspace to log out of [default: --workspace, or asked for when several are stored]
    #[arg(value_name = "WORKSPACE")]
    pub workspace_name: Option<String>,
    /// Forget an OAuth login without revoking it at Linear; it stays authorized there until
    /// revoked at https://linear.app/settings/account/security. No effect on an API key
    #[arg(long)]
    pub local_only: bool,
    #[command(flatten)]
    pub confirm: super::ConfirmArgs,
}

#[derive(Debug, Args)]
pub struct AuthList {}

#[derive(Debug, Args)]
pub struct AuthDefault {
    /// Workspace to make the default [default: --workspace, or asked for]
    #[arg(value_name = "WORKSPACE")]
    pub workspace_name: Option<String>,
}

#[derive(Debug, Args)]
pub struct AuthToken {
    /// Print the whole header line, `Authorization: <key>` or `Authorization: Bearer <token>`
    #[arg(long)]
    pub header: bool,
}

#[derive(Debug, Args)]
pub struct AuthWhoami {}

#[derive(Debug, Args)]
pub struct AuthMigrate {}
