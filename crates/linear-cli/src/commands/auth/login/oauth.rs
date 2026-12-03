//! `auth login --oauth`: the user approves the CLI on Linear's consent page;
//! the authorization code comes back on the loopback listener or as the
//! address the browser landed on, pasted at a prompt. The code is exchanged
//! for a grant, which is checked with Linear and stored.
//!
//! Every check that can fail without the user's help runs before the link
//! is shown. Nothing secret is printed: not the code, the verifier, a token
//! or anything Linear's token endpoint answers.
use std::cell::RefCell;
use std::io::{self, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::thread;
use std::time::Duration;

use chrono::Utc;
use tokio::task::JoinHandle;

use super::{Method, report};
use crate::auth::credential::{ClientId, LoginId, OAuthGrant};
use crate::auth::keyring::Keyring;
use crate::auth::mutation::{self, AddError, Installed, Storage};
use crate::auth::oauth::callback::{
    self, AuthCode, CallbackListener, Outcome, PasteRejection, Warning,
};
use crate::auth::oauth::pkce::{State, Verifier};
use crate::auth::oauth::token::{OAuthFailure, TokenClient};
use crate::auth::oauth::{
    self, CALLBACK_ADDR, CALLBACK_PORT, OAuthEndpoints, REDIRECT_URI, SECURITY_SETTINGS,
};
use crate::auth::{CredentialKind, FileParts, StoredCredential};
use crate::cli::auth::AuthLogin;
use crate::client::{AuthHeader, LinearClient};
use crate::commands::auth::revoke;
use crate::ctx::Ctx;
use crate::error::{Error, Failure, Result};
use crate::graphql::operations::user::{GetViewerAccount, ViewerAccount};
use crate::platform::line_input::{self, Answer, LinePrompt};
use crate::platform::{opener, output, style};

/// How long the login waits for the browser, from showing the link.
const DEADLINE: Duration = Duration::from_secs(10 * 60);
/// Unusable pasted addresses before the login gives up.
const MAX_PASTES: usize = 3;
/// The longest paste accepted, in bytes.
const MAX_PASTE_LEN: usize = 4096;
/// How long the login waits for the browser opener before going on; an
/// opener that runs the browser in the foreground never returns.
const OPENER_WAIT: Duration = Duration::from_secs(3);
/// How long piped stdin gets to show whether it carries a key before the
/// link is shown; after that it is checked every [`STDIN_POLL`].
const STDIN_WAIT: Duration = Duration::from_millis(250);
/// How often piped stdin is checked for a key while the login waits.
const STDIN_POLL: Duration = Duration::from_millis(100);
/// How often listener warnings held back are printed while no prompt is open.
const WARNING_POLL: Duration = Duration::from_millis(100);
/// A fresh grant, as warnings name it.
const NEW_LOGIN: &str = "the new OAuth login";

pub(super) fn login(ctx: &Ctx, args: &AuthLogin) -> Result<()> {
    warn_about_dotenv_client_id(ctx)?;
    let credentials = super::super::credentials(ctx)?;
    let store = ctx.credentials()?;
    let keyring = store.keyring();
    let storage = storage(&store.file_parts(), ctx.workspace(), args.plaintext)?;
    if storage == Storage::Keyring && !keyring.available() {
        return Err(no_keyring(keyring));
    }
    let client_id =
        oauth::client_id(ctx.config().oauth_client_id.as_ref()).ok_or_else(no_client_id)?;
    let endpoints = oauth::endpoints(ctx.options().endpoint())?;
    let tokens =
        TokenClient::new(&endpoints.client_config(ctx.config().network_env.client_config()))?;
    let piped = if ctx.stdin_tty() {
        None
    } else {
        let piped = PipedStdin::watch();
        match piped.answer.recv_timeout(STDIN_WAIT) {
            Ok(true) => return Err(piped_key()),
            Ok(false) | Err(RecvTimeoutError::Disconnected) => None,
            // Still open and empty, as under `ssh host linear …`: watched
            // while the login waits, so a key that comes late still stops it.
            Err(RecvTimeoutError::Timeout) => Some(piped),
        }
    };
    let (listener, unbound) = match ctx.block_on(CallbackListener::bind()) {
        Ok(listener) => (Some(listener), None),
        Err(error) => (None, Some(error)),
    };
    let paste = ctx.interactive();
    if let Some(error) = &unbound
        && !paste
    {
        return Err(Error::new(format!(
            "{} and there is no terminal to paste into",
            unbound_reason(error)
        ))
        .with_hint(
            "Free the port (another `linear auth login` may be waiting on it), or run the login \
             in a terminal, without --no-input, to paste the URL instead.",
        ));
    }

    let verifier = Verifier::generate()?;
    let login_id = LoginId::generate().map_err(|error| {
        Error::new(
            "Could not start the OAuth login: the operating system could not supply random bytes",
        )
        .with_source(error)
    })?;
    let state = Arc::new(State::generate()?);
    let url = oauth::authorize_url(&client_id, &state, &verifier.challenge());
    show_link(
        ctx,
        url.as_str(),
        listener.is_some(),
        paste,
        unbound.as_ref(),
    )?;
    if !args.no_browser && !ctx.config().headless {
        open_browser(ctx, url.as_str())?;
    }
    let outcome = ctx.block_on(receive(ctx, listener.as_ref(), paste, &state, piped))?;
    drop(listener);
    let code = match outcome {
        Outcome::Code(code) => code,
        Outcome::Denied { error } => return Err(denied(&error)),
    };

    let grant = exchange(
        ctx, &tokens, &endpoints, client_id, login_id, &code, &verifier,
    )?;
    let viewer = match check(ctx, &endpoints, &grant) {
        Ok(viewer) => viewer,
        Err(error) => {
            revoke::discard(ctx, &grant, NEW_LOGIN)?;
            return Err(error);
        }
    };
    let added = {
        let _spinner = ctx.spinner(true, "");
        credentials.add(
            &viewer.organization.url_key,
            StoredCredential::OAuth(grant.clone()),
            args.plaintext,
            storage,
        )
    };
    let added = match added {
        Ok(added) => added,
        Err(AddError { error, installed }) => {
            return Err(match installed {
                Installed::No => {
                    revoke::discard(ctx, &grant, NEW_LOGIN)?;
                    error
                }
                // It may be stored and in use: revoking it could break it.
                // Either way Linear holds it, so say where it can be ended.
                Installed::Unknown => {
                    let note = format!(
                        "Linear has authorized the new login, which may or may not be stored: \
                         run `linear auth list` to check, and if it is not there, revoke it at \
                         {SECURITY_SETTINGS}."
                    );
                    let hint = match error.hint() {
                        Some(hint) => format!("{hint}\n{note}"),
                        None => note,
                    };
                    error.with_hint(hint)
                }
            });
        }
    };
    report(ctx, &credentials, keyring, &viewer, &added, Method::OAuth)?;
    if !grants(&grant, "write") {
        let warning = "Warning: Linear granted this login read-only access, so commands that \
                       change anything will fail.";
        ctx.eprint(format!(
            "{}\n",
            style::warning(warning, ctx.terminal().stderr_color())
        ))?;
    }
    Ok(())
}

/// `LINEAR_OAUTH_CLIENT_ID` is only read from the process environment, so
/// one in a `.env` file has no effect; say so rather than ignore it quietly.
fn warn_about_dotenv_client_id(ctx: &Ctx) -> Result<()> {
    let Some(path) = &ctx.config().dotenv_oauth_client_id else {
        return Ok(());
    };
    let warning = format!(
        "Warning: LINEAR_OAUTH_CLIENT_ID in {} is ignored. Set it in your environment instead; \
         a repository cannot choose the OAuth app.",
        path.display()
    );
    ctx.eprint(format!(
        "{}\n",
        style::warning(&warning, ctx.terminal().stderr_color())
    ))
}

/// Where the login can be stored, checked before asking Linear for it (see
/// [`mutation::storage`]). Without `--workspace` the workspace is not known
/// until the user picks one on Linear's consent page, so with
/// `--plaintext` every OAuth login in the keyring counts as another
/// workspace's.
fn storage(parts: &FileParts, workspace: Option<&str>, plaintext: bool) -> Result<Storage> {
    // No workspace is named "", so every stored one differs from it.
    const ANY: &str = "";
    mutation::storage(
        parts,
        Some(workspace.unwrap_or(ANY)),
        CredentialKind::OAuth,
        plaintext,
    )
}

fn no_keyring(keyring: &dyn Keyring) -> Error {
    const PLAINTEXT: &str = " --plaintext to store the login in the credentials file.";
    let hint = match keyring.install_hint() {
        Some(install) => format!("{install}\n  Or pass{PLAINTEXT}"),
        None => format!("Pass{PLAINTEXT}"),
    };
    Error::new("No system keyring found").with_hint(hint)
}

/// A build without a client id, and none set in the environment.
fn no_client_id() -> Error {
    Error::invalid("No OAuth client id is configured").with_hint(format!(
        "Set LINEAR_OAUTH_CLIENT_ID to the client id of an OAuth app registered with the \
         redirect URI {REDIRECT_URI}, or log in with an API key."
    ))
}

/// A key on stdin contradicts `--oauth`.
fn piped_key() -> Error {
    Error::invalid("--oauth cannot be used with a key on stdin")
        .with_hint("Drop --oauth to log in with the piped key, or run --oauth without piping one.")
}

/// A reader of stdin, which is not a terminal, on its own thread. It
/// answers once: whether stdin holds something other than whitespace (a
/// piped key), or `false` at the end of input. A pipe that stays open with
/// nothing in it leaves the reader blocked, and the login goes on; nothing
/// else reads stdin without a terminal.
struct PipedStdin {
    answer: mpsc::Receiver<bool>,
}

impl PipedStdin {
    fn watch() -> Self {
        let (sender, answer) = mpsc::channel();
        thread::spawn(move || {
            // Once the login is over nobody listens; the answer no longer
            // matters.
            let _ignored = sender.send(stdin_carries_a_key());
        });
        Self { answer }
    }
}

/// Reads stdin until it shows a non-whitespace byte (`true`) or ends.
fn stdin_carries_a_key() -> bool {
    let mut stdin = io::stdin();
    let mut buffer = [0; 256];
    loop {
        match stdin.read(&mut buffer) {
            Ok(0) => return false,
            Ok(read) => {
                let text = buffer.get(..read).unwrap_or_default();
                if !text.iter().all(u8::is_ascii_whitespace) {
                    return true;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            // Unreadable stdin carries no key this login could use.
            Err(_) => return false,
        }
    }
}

/// Why the callback listener could not start.
fn unbound_reason(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::AddrInUse => format!("Port {CALLBACK_PORT} is in use"),
        _ => format!("Could not listen on {CALLBACK_ADDR} ({error})"),
    }
}

/// Prints the link and how the login finishes, on stderr.
fn show_link(
    ctx: &Ctx,
    url: &str,
    listening: bool,
    paste: bool,
    unbound: Option<&io::Error>,
) -> Result<()> {
    let color = ctx.terminal().stderr_color();
    let mut text = format!("Open this link to log in:\n{url}\n\n");
    match (listening, paste) {
        (true, true) => text.push_str(
            "If your browser doesn't come back here on its own, paste the URL it lands on.\n",
        ),
        (false, true) => text.push_str("After approving, paste the URL your browser lands on.\n"),
        (true, false) => text.push_str("Waiting for your browser to come back here…\n"),
        (false, false) => {}
    }
    if let Some(error) = unbound {
        let warning = format!(
            "Warning: {}, so your browser cannot return to this machine; paste the URL \
             instead.",
            unbound_reason(error)
        );
        text.push_str(&style::warning(&warning, color));
        text.push('\n');
    }
    ctx.eprint(text)
}

/// Opens `url` in the user's browser. The link is already printed, so a
/// failure is a warning, and an opener still running after [`OPENER_WAIT`]
/// is left to finish on its own.
fn open_browser(ctx: &Ctx, url: &str) -> Result<()> {
    let (sender, receiver) = mpsc::channel();
    let target = url.to_owned();
    thread::spawn(move || {
        let opened = opener::open(&target, false).is_ok();
        // After OPENER_WAIT nobody listens; the login went on without it.
        let _ignored = sender.send(opened);
    });
    match receiver.recv_timeout(OPENER_WAIT) {
        Ok(true) | Err(RecvTimeoutError::Timeout) => Ok(()),
        Ok(false) | Err(RecvTimeoutError::Disconnected) => {
            let warning = "Warning: Could not open a browser; open the link above yourself.";
            ctx.eprint(format!(
                "{}\n",
                style::warning(warning, ctx.terminal().stderr_color())
            ))
        }
    }
}

/// How the paste route ended.
#[derive(Debug)]
enum PasteEnd {
    Received(Outcome),
    /// Esc, or Ctrl-D on an empty line: the user stopped pasting.
    Dismissed,
    /// Ctrl-C.
    Interrupted,
    /// The listener won or the deadline passed, and the prompt was closed.
    Cancelled,
    /// [`MAX_PASTES`] addresses could not be used; why the last one not.
    GaveUp(PasteRejection),
    Failed(Error),
}

/// Waits for the callback on whichever routes exist: the listener, and a
/// masked prompt for the pasted address on a blocking thread. The first
/// usable answer wins. The prompt is closed (restoring the terminal) before
/// anything else is printed, and listener warnings are held while it is
/// open.
async fn receive(
    ctx: &Ctx,
    listener: Option<&CallbackListener>,
    paste: bool,
    state: &Arc<State>,
    mut piped: Option<PipedStdin>,
) -> Result<Outcome> {
    let color = ctx.terminal().stderr_color();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut prompt = paste.then(|| {
        let state = Arc::clone(state);
        let cancel = Arc::clone(&cancel);
        tokio::task::spawn_blocking(move || paste_route(&state, &cancel, color))
    });
    let held = RefCell::new(Vec::new());
    let mut hold = |warning: Warning| held.borrow_mut().push(format!("Warning: {warning}"));
    let listen = async {
        match listener {
            Some(listener) => listener.next(state, &mut hold).await,
            None => std::future::pending().await,
        }
    };
    tokio::pin!(listen);
    let mut listening = listener.is_some();
    let deadline = tokio::time::sleep(DEADLINE);
    tokio::pin!(deadline);
    let mut poll = tokio::time::interval(WARNING_POLL);
    let mut stdin_poll = tokio::time::interval(STDIN_POLL);
    let result = loop {
        tokio::select! {
            received = &mut listen, if listening => match received {
                Ok(outcome) => break Ok(outcome),
                Err(error) => {
                    listening = false;
                    if prompt.is_none() {
                        break Err(Error::new(format!(
                            "Stopped listening for the browser: {error}"
                        ))
                        .with_hint("Run the login again.")
                        .with_source(error));
                    }
                    held.borrow_mut().push(format!(
                        "Warning: Stopped listening for the browser ({error}); paste the \
                         address instead."
                    ));
                }
            },
            ended = finish(&mut prompt), if prompt.is_some() => {
                prompt = None;
                match ended {
                    PasteEnd::Received(outcome) => break Ok(outcome),
                    PasteEnd::Dismissed if listening => {
                        flush(ctx, &held)?;
                        ctx.eprint("Waiting for your browser to return to this machine…\n")?;
                    }
                    PasteEnd::Dismissed | PasteEnd::Interrupted => break Err(Error::cancelled()),
                    PasteEnd::Cancelled => {
                        break Err(Error::new("The URL prompt closed without being asked to"));
                    }
                    PasteEnd::GaveUp(rejection) => {
                        break Err(Error::new("None of the pasted URLs could be used")
                            .with_hint(format!("{rejection}. Run the login again to start over.")));
                    }
                    // The prompt could not start or broke (a console
                    // without bracketed paste, say): the browser can still
                    // return.
                    PasteEnd::Failed(error) if listening => {
                        flush(ctx, &held)?;
                        let warning = format!(
                            "Warning: Could not ask for the URL ({}); waiting for your browser \
                             to return to this machine instead.",
                            error.message()
                        );
                        ctx.eprint(format!("{}\n", style::warning(&warning, color)))?;
                    }
                    PasteEnd::Failed(error) => break Err(error),
                }
            },
            () = &mut deadline => {
                break Err(Error::new("Timed out waiting for the login")
                    .with_hint("Run the login again, and approve it within 10 minutes."));
            },
            _ = poll.tick(), if prompt.is_none() => flush(ctx, &held)?,
            _ = stdin_poll.tick(), if piped.is_some() => {
                match piped.as_ref().map(|piped| piped.answer.try_recv()) {
                    Some(Ok(true)) => break Err(piped_key()),
                    Some(Ok(false) | Err(TryRecvError::Disconnected)) => piped = None,
                    Some(Err(TryRecvError::Empty)) | None => {}
                }
            },
        }
    };
    if let Some(mut task) = prompt.take() {
        cancel.store(true, Ordering::Release);
        match finish_task(&mut task).await {
            PasteEnd::Failed(error) => return Err(error),
            PasteEnd::Received(_)
            | PasteEnd::Dismissed
            | PasteEnd::Interrupted
            | PasteEnd::Cancelled
            | PasteEnd::GaveUp(_) => {}
        }
    }
    flush(ctx, &held)?;
    result
}

/// The paste route's end, once it has one.
async fn finish(prompt: &mut Option<JoinHandle<PasteEnd>>) -> PasteEnd {
    match prompt {
        Some(task) => finish_task(task).await,
        None => std::future::pending().await,
    }
}

async fn finish_task(task: &mut JoinHandle<PasteEnd>) -> PasteEnd {
    match task.await {
        Ok(end) => end,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(error) => {
            PasteEnd::Failed(Error::new("The URL prompt stopped unexpectedly").with_source(error))
        }
    }
}

/// Prints the listener warnings held back so far.
fn flush(ctx: &Ctx, held: &RefCell<Vec<String>>) -> Result<()> {
    let color = ctx.terminal().stderr_color();
    for warning in held.borrow_mut().drain(..) {
        ctx.eprint(format!("{}\n", style::warning(&warning, color)))?;
    }
    Ok(())
}

/// Asks for the address the browser landed on, masked, until one is
/// usable, the user leaves, [`MAX_PASTES`] were not usable, or `cancel` is
/// set. Runs on a blocking thread.
fn paste_route(state: &State, cancel: &AtomicBool, color: bool) -> PasteEnd {
    let check = |raw: &str| {
        if raw.len() > MAX_PASTE_LEN {
            Err(format!(
                "That is longer than {MAX_PASTE_LEN} characters; paste only the URL"
            ))
        } else {
            Ok(())
        }
    };
    let prompt = LinePrompt {
        message: "URL:",
        hint: None,
        placeholder: None,
        help: Some("hidden as you type; Esc stops asking"),
        masked: true,
        color,
        check: &check,
        format: &str::to_owned,
        retry: None,
    };
    let mut refused = 0;
    loop {
        let input = match line_input::ask_cancellable(&prompt, cancel) {
            Ok(Answer::Submitted(input)) => input,
            Ok(Answer::Dismissed) => return PasteEnd::Dismissed,
            Ok(Answer::Interrupted) => return PasteEnd::Interrupted,
            Ok(Answer::Cancelled) => return PasteEnd::Cancelled,
            Err(error) => return PasteEnd::Failed(error),
        };
        match callback::parse_paste(&input, state) {
            Ok(outcome) => return PasteEnd::Received(outcome),
            Err(rejection) => {
                refused += 1;
                if refused == MAX_PASTES {
                    return PasteEnd::GaveUp(rejection);
                }
                let line = format!("{}\n", style::warning(&format!("{rejection}."), color));
                if let Err(error) = output::eprint(line.as_bytes()) {
                    return PasteEnd::Failed(error);
                }
            }
        }
    }
}

/// Linear sent the browser back with an error instead of a code; usually
/// the user chose not to approve.
fn denied(error: &str) -> Error {
    let message = match error {
        "access_denied" => "Authorization was denied in the browser".to_owned(),
        other => format!("Authorization was denied in the browser ({other})"),
    };
    Error::failed(Failure::Auth, message).with_hint(
        "Run the login again and approve the CLI. If your workspace requires admin approval for \
         third-party apps, ask an admin to approve it, or set LINEAR_OAUTH_CLIENT_ID to your own \
         OAuth app's client id.",
    )
}

/// Trades the authorization code for the grant of the new login
/// `login_id`, timed from just before the request.
fn exchange(
    ctx: &Ctx,
    tokens: &TokenClient,
    endpoints: &oauth::OAuthEndpoints,
    client_id: ClientId,
    login_id: LoginId,
    code: &AuthCode,
    verifier: &Verifier,
) -> Result<OAuthGrant> {
    let requested_at = Utc::now();
    let exchanged = ctx.spin(true, tokens.exchange(endpoints, &client_id, code, verifier));
    match exchanged.and_then(|set| set.into_grant(client_id, login_id, requested_at)) {
        Ok(grant) => Ok(grant),
        Err(OAuthFailure::InvalidGrant) => Err(Error::failed(
            Failure::Auth,
            "Linear refused the authorization code",
        )
        .with_hint(
            "Run the login again: a code works once, expires within minutes, and only for the \
             login that asked for it.",
        )),
        Err(failure) => Err(Error::from(failure)),
    }
}

/// Whether `grant` includes `scope`. A response that named no scopes
/// granted the ones asked for.
fn grants(grant: &OAuthGrant, scope: &str) -> bool {
    grant.scope().is_empty() || grant.scope().iter().any(|granted| granted == scope)
}

/// Asks Linear who the new grant belongs to, and refuses it when it cannot
/// read or belongs to a workspace other than `--workspace`. `endpoints`
/// decide how the GraphQL endpoint of the same origin is reached.
fn check(ctx: &Ctx, endpoints: &OAuthEndpoints, grant: &OAuthGrant) -> Result<ViewerAccount> {
    if !grants(grant, "read") {
        return Err(
            Error::failed(Failure::Auth, "Linear granted this login no read access")
                .with_hint("Run the login again and approve the access it asks for."),
        );
    }
    let client = LinearClient::new(
        ctx.options().endpoint().value().clone(),
        AuthHeader::bearer(grant),
        endpoints.client_config(ctx.config().network_env.client_config()),
    )?;
    let viewer = ctx
        .spin(true, client.query::<GetViewerAccount, _>(()))?
        .viewer;
    if let Some(wanted) = ctx.workspace()
        && wanted != viewer.organization.url_key
    {
        let got = &viewer.organization.url_key;
        return Err(
            Error::failed(Failure::Auth, format!("You authorized {got}, not {wanted}")).with_hint(
                format!("Run the login again and pick {wanted} on Linear's consent screen."),
            ),
        );
    }
    Ok(viewer)
}
