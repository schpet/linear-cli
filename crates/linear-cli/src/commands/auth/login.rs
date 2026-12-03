//! `auth login`: check an API key or an OAuth login with Linear, then store
//! it.
mod oauth;

use std::io::Read;

use crate::auth::keyring::Keyring;
use crate::auth::mutation::{self, Added, Credentials, Storage};
use crate::auth::{ApiKeyInput, CredentialKind, StoredCredential};
use crate::cli::auth::AuthLogin;
use crate::client::{AuthHeader, LinearClient, RequestError};
use crate::config::{ConfigSecret, OptionSource};
use crate::ctx::Ctx;
use crate::error::{Error, Failure, Result, ResultExt};
use crate::graphql::operations::user::{GetViewerAccount, ViewerAccount};
use crate::platform::prompt::Choice;
use crate::platform::style;

const KEY_HINT: &str = "Create one at https://linear.app/settings/account/security";

pub fn run(ctx: &Ctx, args: &AuthLogin) -> Result<()> {
    login(ctx, args).context("Failed to login")
}

/// How a login proves who the user is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Method {
    ApiKey,
    OAuth,
}

fn login(ctx: &Ctx, args: &AuthLogin) -> Result<()> {
    match method(ctx, args)? {
        Method::ApiKey => api_key_login(ctx, args),
        Method::OAuth => oauth::login(ctx, args),
    }
}

/// `--oauth`, or an API key from `--key` or piped stdin; otherwise, on a
/// terminal, the user picks (API key first, as the default). Without a
/// terminal it stays an API key login, which then says how to give one.
fn method(ctx: &Ctx, args: &AuthLogin) -> Result<Method> {
    if args.oauth {
        return Ok(Method::OAuth);
    }
    if args.key.is_some() || !ctx.stdin_tty() || !ctx.interactive() {
        return Ok(Method::ApiKey);
    }
    ctx.prompter()?.select(
        "How do you want to log in?",
        vec![
            Choice::new("API key", Method::ApiKey),
            Choice::new("OAuth (log in with your browser)", Method::OAuth),
        ],
    )
}

fn api_key_login(ctx: &Ctx, args: &AuthLogin) -> Result<()> {
    let credentials = super::credentials(ctx)?;
    let store = ctx.credentials()?;
    let keyring = store.keyring();
    // With --workspace the target is known before the key is read, so a
    // plaintext login that would copy another workspace's OAuth login out
    // of the keyring is refused before anything is asked or sent. Without
    // it, `Locked::add` checks under the lock once the key names it.
    let storage = mutation::storage(
        &store.file_parts(),
        ctx.workspace(),
        CredentialKind::ApiKey,
        args.plaintext,
    )?;
    if storage == Storage::Keyring && !keyring.available() {
        return Err(no_keyring(ctx, keyring));
    }
    let key = clean_key(match &args.key {
        Some(key) => ConfigSecret::new(key.clone()),
        None => read_key(ctx)?,
    })?;
    let client = LinearClient::new(
        ctx.options().endpoint().value().clone(),
        AuthHeader::api_key(key.expose()).map_err(|error| {
            Error::auth("API key cannot be used as an HTTP header").with_source(error)
        })?,
        ctx.config().network_env.client_config(),
    )?;
    let viewer = ctx
        .spin(true, client.query::<GetViewerAccount, _>(()))
        .map_err(rejected_key)?
        .viewer;
    // Only the flag: a workspace from `.linear.toml` or LINEAR_WORKSPACE
    // says which login other commands use, not which one this stores.
    if let Some(wanted) = ctx.workspace()
        && wanted != viewer.organization.url_key
    {
        let got = &viewer.organization.url_key;
        return Err(Error::failed(
            Failure::Auth,
            format!("This API key belongs to {got}, not {wanted}"),
        )
        .with_hint(format!(
            "Create a key in {wanted}, or drop --workspace to store this one for {got}."
        )));
    }
    let added = {
        let _spinner = ctx.spinner(true, "");
        credentials.add(
            &viewer.organization.url_key,
            StoredCredential::ApiKey(key),
            args.plaintext,
            storage,
        )?
    };
    report(ctx, &credentials, keyring, &viewer, &added, Method::ApiKey)
}

/// Revokes the OAuth login the new one replaced, first, then prints what
/// the login stored and its warnings: problems the change survived, the
/// revocation's, the offer to move plaintext logins to the keyring, and an
/// overriding `LINEAR_API_KEY`.
fn report(
    ctx: &Ctx,
    credentials: &Credentials,
    keyring: &dyn Keyring,
    viewer: &ViewerAccount,
    added: &Added,
    method: Method,
) -> Result<()> {
    let organization = &viewer.organization;
    let color = ctx.color();
    let mut output = if added.existed {
        format!(
            "Updated credentials for workspace: {} ({})\n",
            organization.name, organization.url_key
        )
    } else {
        format!(
            "Logged in to workspace: {} ({})\n",
            organization.name, organization.url_key
        )
    };
    output.push_str(&format!("  User: {} <{}>\n", viewer.name, viewer.email));
    match method {
        Method::ApiKey => {}
        Method::OAuth => output.push_str("  Authorized with OAuth\n"),
    }
    if added.workspaces.len() == 1 {
        output.push_str("  Set as default workspace\n");
    }
    // The new credential is installed and nothing references the one it
    // replaced: revoke that before any output, which can fail.
    let revoke_warning = added.superseded.as_ref().and_then(|superseded| {
        super::revoke::discard_quietly(
            ctx,
            superseded,
            &format!(
                "the previous OAuth login for workspace \"{}\"",
                organization.url_key
            ),
        )
    });
    if added.storage == Storage::MatchingPlaintext {
        output.push_str(&style::yellow(
            "Note: Credential stored as plaintext to match existing format.",
            color,
        ));
        output.push('\n');
    }
    ctx.print(output)?;

    let stderr_color = ctx.terminal().stderr_color();
    for warning in &added.warnings {
        ctx.eprint(format!(
            "{}\n",
            style::warning(&format!("Warning: {warning}"), stderr_color)
        ))?;
    }
    if let Some(warning) = revoke_warning {
        ctx.eprint(format!("{}\n", style::warning(&warning, stderr_color)))?;
    }
    // Where secrets now live is a warning, not part of the result.
    if added.converted && added.workspaces.len() > 1 {
        ctx.eprint(format!(
            "{}\n",
            style::yellow(
                "Note: Every workspace's key is now stored as plaintext in the credentials file.",
                stderr_color,
            )
        ))?;
    }
    if added.storage == Storage::MatchingPlaintext {
        offer_migration(ctx, credentials, keyring)?;
    }
    if matches!(ApiKeyInput::from_options(ctx.options()), ApiKeyInput::Raw { value, .. } if !value.expose().is_empty())
    {
        let warning = "Warning: LINEAR_API_KEY is set and takes precedence over stored credentials.\nRemove it from your shell config to use multi-workspace auth.";
        ctx.eprint(format!("{}\n", style::warning(warning, stderr_color)))?;
    }
    Ok(())
}

/// There is nowhere to store a key, so the login fails however the key was
/// given. A key that is already configured needs no login, so the hint says
/// that instead of suggesting to set one.
fn no_keyring(ctx: &Ctx, keyring: &dyn Keyring) -> Error {
    let configured = configured_key(ctx);
    Error::new("No system keyring found")
        .with_hint(no_keyring_hint(keyring.install_hint(), configured.as_ref()))
}

/// `install` is the keyring's [`Keyring::install_hint`]; `configured` is
/// where the API key other commands use is set, when one is.
fn no_keyring_hint(install: Option<&str>, configured: Option<&OptionSource>) -> String {
    const OTHERWISE: &str = " --plaintext to store the key in the credentials file, \
         or set LINEAR_API_KEY instead of logging in.";
    match (configured, install) {
        (None, Some(install)) => format!("{install}\n  Or pass{OTHERWISE}"),
        (None, None) => format!("Pass{OTHERWISE}"),
        (Some(source), install) => {
            let origin = origin(source);
            let install = install.map(|install| format!(" {install}"));
            format!(
                "{origin}, so other commands already use it and there is no need to log in.\n  \
                 To store a key anyway, pass --plaintext.{}",
                install.unwrap_or_default()
            )
        }
    }
}

/// Where the API key other commands use is set. `None` when no key is set or
/// it is empty: `auth::resolve` treats an empty `LINEAR_API_KEY` as absent.
fn configured_key(ctx: &Ctx) -> Option<OptionSource> {
    let key = ctx.options().api_key()?;
    if key.value().expose().is_empty() {
        return None;
    }
    Some(key.source().clone())
}

/// Names the setting that holds the configured API key, and its file.
fn origin(source: &OptionSource) -> String {
    match source {
        OptionSource::Env => "LINEAR_API_KEY is set".to_owned(),
        OptionSource::ProjectEnv { path } => {
            format!("LINEAR_API_KEY is set in {}", path.display())
        }
        OptionSource::ProjectConfig { path } | OptionSource::GlobalConfig { path } => {
            format!("An API key is set in {}", path.display())
        }
        OptionSource::Cli => "An API key is set on the command line".to_owned(),
    }
}

/// The key from a prompt on a terminal, or from stdin when it is piped.
fn read_key(ctx: &Ctx) -> Result<ConfigSecret> {
    if !ctx.stdin_tty() {
        let mut key = String::new();
        std::io::stdin().read_to_string(&mut key).map_err(|error| {
            Error::new("Could not read the API key from stdin").with_source(error)
        })?;
        return Ok(ConfigSecret::new(key));
    }
    let key = ctx.prompter()?.secret("API key:", KEY_HINT)?;
    Ok(ConfigSecret::new(key))
}

/// Trims whitespace and pasted punctuation (quotes, brackets) around the key.
fn clean_key(key: ConfigSecret) -> Result<ConfigSecret> {
    let trimmed = key
        .expose()
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    if trimmed.is_empty() {
        return Err(Error::new("No API key provided").with_hint(KEY_HINT));
    }
    Ok(ConfigSecret::new(trimmed.to_owned()))
}

/// Linear refused the key: HTTP 401/403 or an authentication error.
fn rejected_key(failure: RequestError) -> Error {
    match failure.failure() {
        Failure::Auth => Error::auth("Invalid API key")
            .with_hint("Check that your API key is correct and not expired.")
            .with_source(failure),
        Failure::General | Failure::NotFound | Failure::Unavailable => Error::from(failure),
    }
}

/// Offers to move plaintext keys to the keyring. Only asked on a terminal;
/// otherwise the command is suggested.
fn offer_migration(ctx: &Ctx, credentials: &Credentials, keyring: &dyn Keyring) -> Result<()> {
    if !keyring.available() {
        return Ok(());
    }
    let color = ctx.terminal().stderr_color();
    let notice = style::yellow(
        "Your credentials are stored as plaintext in the credentials file.",
        color,
    );
    if !ctx.interactive() {
        return ctx.eprint(format!(
            "\n{notice}\nRun `linear auth migrate` to move them to the system keyring.\n"
        ));
    }
    ctx.eprint(format!("\n{notice}\n"))?;
    let migrate = ctx.prompter()?.confirm(
        "Migrate all credentials to the system keyring for better security?",
        true,
    )?;
    if !migrate {
        return Ok(());
    }
    let migrated = {
        let _spinner = ctx.spinner(true, "");
        credentials.migrate()?
    };
    ctx.print(format!(
        "Migrated {} workspace(s) to system keyring.\n",
        migrated.len()
    ))
}

#[cfg(test)]
mod tests;
