//! Loads `.env` and config files into one startup result.
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;

use crate::auth::credential::ClientId;
use crate::error::Error;
use crate::platform::style;

use super::discover::{ConfigCandidate, discover_config_paths};
use super::dotenv::{ConfigDiagnostic, ConfigFailure, DiagnosticReason, SelectedEnv, load_env};
use super::network::NetworkEnv;
use super::options::{
    ConfigOptionError, ConfigOptions, OptionInputs, OptionKey, OptionSource, retired_pr_template,
    retired_vcs,
};
use super::parse::{ConfigParseError, ConfigTier, parse_config_tier};
use super::runtime::ProcessEnvSnapshot;
use super::source::{FileSource, OsFamily, ReadCandidate, read_config_candidate, repo_root};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DisplaySettings {
    pub debug: bool,
    /// Terminal styling is disabled by `NO_COLOR` or `TERM=dumb`.
    pub no_color: bool,
}

/// Applied dotenv values for later child processes. These can contain secrets.
#[derive(Clone, Eq, PartialEq)]
pub struct ChildEnvOverlay {
    os: OsFamily,
    values: BTreeMap<String, String>,
}

impl ChildEnvOverlay {
    pub fn get(&self, name: &str) -> Option<&str> {
        if self.os == OsFamily::Windows {
            self.values
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        } else {
            self.values.get(name).map(String::as_str)
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.values
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    /// These values with `name` set to `value`, replacing any value it has.
    pub fn with(&self, name: &str, value: String) -> Self {
        let mut values = self.values.clone();
        if self.os == OsFamily::Windows {
            values.retain(|key, _| !key.eq_ignore_ascii_case(name));
        }
        values.insert(name.to_owned(), value);
        Self {
            os: self.os,
            values,
        }
    }

    /// No `.env` values.
    #[cfg(test)]
    pub(crate) fn empty() -> Self {
        Self {
            os: if cfg!(windows) {
                OsFamily::Windows
            } else {
                OsFamily::Unix
            },
            values: BTreeMap::new(),
        }
    }
}

impl fmt::Debug for ChildEnvOverlay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ChildEnvOverlay(<redacted>)")
    }
}

pub struct StartupConfig {
    pub options: ConfigOptions,
    /// Ignored settings and their sources, never their values.
    pub retired_settings: Vec<RetiredSetting>,
    pub templates: crate::templates::TemplateConfig,
    /// The global and project hooks, and what is wrong with any of them.
    pub hooks: crate::hook::config::HookConfig,
    pub child_env: ChildEnvOverlay,
    pub network_env: NetworkEnv,
    /// Process PAGER value; dotenv files cannot set it either.
    pub pager: Option<OsString>,
    /// The per-user cache directory for downloads, when one can be found.
    pub cache_dir: Option<std::path::PathBuf>,
    /// The process environment names a terminal with kitty graphics.
    pub kitty_graphics: bool,
    /// Process `LESSUTFCHARDEF`, extended for the pager when it shows images.
    pub less_utf_chardef: Option<String>,
    /// `LINEAR_OAUTH_CLIENT_ID`, the OAuth app new logins use instead of the
    /// built-in one. Read only from the process environment, never from a
    /// `.env` or config file, so a repository cannot swap in its own app.
    pub oauth_client_id: Option<ClientId>,
    /// The `.env` file that sets `LINEAR_OAUTH_CLIENT_ID` while the process
    /// environment does not. The value is ignored; an OAuth login says so.
    pub dotenv_oauth_client_id: Option<std::path::PathBuf>,
    /// The process looks like it runs where no browser can open: an SSH
    /// session (`SSH_CONNECTION`, `SSH_CLIENT` or `SSH_TTY` set) or, on
    /// Linux, no display (neither `DISPLAY` nor `WAYLAND_DISPLAY` set).
    pub headless: bool,
}

impl fmt::Debug for StartupConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StartupConfig(<redacted>)")
    }
}

/// A warning about the configuration, printed on stderr before the command
/// runs (or fails).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StartupDiagnostic {
    /// A `.env` file, or lines of it, that were not loaded.
    Dotenv(ConfigDiagnostic),
}

/// Optional migration information, separate from startup warnings.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RetiredSetting {
    Vcs(OptionSource),
    PrTemplate(OptionSource),
}

pub struct StartupReport {
    pub settings: DisplaySettings,
    pub diagnostics: Vec<StartupDiagnostic>,
    pub result: Result<StartupConfig, Error>,
}

impl fmt::Debug for StartupReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StartupReport")
            .field("settings", &self.settings)
            .field("diagnostics", &self.diagnostics)
            .field("result", &self.result.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

fn effective<'a>(
    process: &'a ProcessEnvSnapshot,
    dotenv: &'a SelectedEnv,
    name: &str,
) -> Option<&'a str> {
    if let Some(value) = process.inputs.env(name) {
        return Some(value);
    }
    let value = if process.inputs.os == OsFamily::Windows {
        dotenv
            .applied
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    } else {
        dotenv.applied.get(name)
    };
    value.map(String::as_str)
}

fn settings(process: &ProcessEnvSnapshot, dotenv: Option<&SelectedEnv>) -> DisplaySettings {
    let no_color = process
        .inputs
        .env("NO_COLOR")
        .is_some_and(|value| !value.is_empty())
        || process.inputs.env("TERM") == Some("dumb");
    let debug = match dotenv {
        Some(dotenv) => matches!(
            effective(process, dotenv, "LINEAR_DEBUG"),
            Some("1" | "true")
        ),
        None => matches!(process.inputs.env("LINEAR_DEBUG"), Some("1" | "true")),
    };
    DisplaySettings { debug, no_color }
}

/// The name of the variable that overrides the built-in OAuth client id.
const OAUTH_CLIENT_ID_VAR: &str = "LINEAR_OAUTH_CLIENT_ID";

/// Variables whose source matters: the OAuth client id is honored only
/// from the process environment, and a GraphQL endpoint from a `.env` file
/// may not receive OAuth tokens where a process one may. A `.env` value is
/// kept out of child processes, so a `linear` they start does not take it
/// for a process setting; one started in the same directory reads the
/// `.env` file itself and sees it for what it is.
const PROCESS_ONLY_VARS: [&str; 2] = [OAUTH_CLIENT_ID_VAR, "LINEAR_GRAPHQL_ENDPOINT"];

/// `LINEAR_OAUTH_CLIENT_ID` from the process environment only. A value that
/// is set must be a valid client id; an empty one is refused too.
fn oauth_client_id(process: &ProcessEnvSnapshot) -> Result<Option<ClientId>, Error> {
    let Some(value) = process.inputs.env(OAUTH_CLIENT_ID_VAR) else {
        return Ok(None);
    };
    ClientId::new(value).map(Some).map_err(|problem| {
        Error::invalid(format!(
            "invalid {OAUTH_CLIENT_ID_VAR} from process environment: {problem}"
        ))
        .with_hint(format!(
            "Set {OAUTH_CLIENT_ID_VAR} to your OAuth app's client id, or unset it to use the \
             CLI's own app."
        ))
    })
}

/// Whether no browser can be opened for the user: see
/// [`StartupConfig::headless`]. Empty variables count as unset.
fn headless(process: &ProcessEnvSnapshot) -> bool {
    let set = |name: &str| {
        process
            .inputs
            .env(name)
            .is_some_and(|value| !value.is_empty())
    };
    let ssh = ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"]
        .into_iter()
        .any(set);
    let no_display = cfg!(target_os = "linux") && !set("DISPLAY") && !set("WAYLAND_DISPLAY");
    ssh || no_display
}

fn option_error(error: ConfigOptionError) -> Error {
    Error::from(error)
}

fn parse_error(error: ConfigParseError) -> Error {
    Error::new(format!("invalid config file {error}")).with_hint("Fix or remove the config file.")
}

fn config_failure(error: ConfigFailure) -> Error {
    match error {
        ConfigFailure::Oversize { path } => Error::new(format!(
            "invalid environment file {}: too large",
            path.display()
        ))
        .with_hint("Fix the .env file or set LINEAR_IGNORE_ENV_FILE=1."),
        ConfigFailure::InvalidUtf8 { path } => Error::new(format!(
            "invalid environment file {}: invalid UTF-8",
            path.display()
        ))
        .with_hint("Fix the .env file or set LINEAR_IGNORE_ENV_FILE=1."),
        ConfigFailure::InvalidInput(_) => Error::new("config working directory must be absolute"),
    }
}

pub(super) fn read_tier(
    candidates: &[ConfigCandidate],
    files: &impl FileSource,
) -> Result<Option<ConfigTier>, Error> {
    for candidate in candidates {
        match read_config_candidate(files, &candidate.path) {
            ReadCandidate::Absent => {}
            ReadCandidate::Contents(raw) => {
                return parse_config_tier(raw).map(Some).map_err(parse_error);
            }
            ReadCandidate::TooLarge { path } => {
                return Err(Error::new(format!(
                    "invalid config file {}: too large",
                    path.display()
                ))
                .with_hint("Fix or remove the config file."));
            }
            ReadCandidate::Poisoned { path, reason } => {
                return Err(Error::new(format!(
                    "cannot read config file {}: {reason}",
                    path.display()
                ))
                .with_hint("Fix or remove the config file."));
            }
        }
    }
    Ok(None)
}

fn fail(
    settings: DisplaySettings,
    diagnostics: Vec<StartupDiagnostic>,
    error: Error,
) -> StartupReport {
    StartupReport {
        settings,
        diagnostics,
        result: Err(error),
    }
}

/// Reads and validates `.env` and all config tiers once, keeping warnings
/// even on failure.
pub fn load_startup(
    process: &ProcessEnvSnapshot,
    files: &impl FileSource,
    experimental_templates: bool,
) -> StartupReport {
    let initial_settings = settings(process, None);
    let root = repo_root(&process.inputs.cwd, files);
    let dotenv = match load_env(&process.inputs, files, root.as_deref()) {
        Ok(dotenv) => dotenv,
        Err(error) => {
            return fail(
                initial_settings,
                error
                    .diagnostics
                    .into_iter()
                    .map(StartupDiagnostic::Dotenv)
                    .collect(),
                config_failure(error.failure),
            );
        }
    };
    let display = settings(process, Some(&dotenv));
    let diagnostics: Vec<StartupDiagnostic> = dotenv
        .diagnostics
        .iter()
        .cloned()
        .map(StartupDiagnostic::Dotenv)
        .collect();
    let paths = discover_config_paths(&process.inputs, root.as_deref());
    let global = match read_tier(&paths.global, files) {
        Ok(global) => global,
        Err(error) => return fail(display, diagnostics, error),
    };
    let project = match read_tier(&paths.project, files) {
        Ok(project) => project,
        Err(error) => return fail(display, diagnostics, error),
    };
    let templates = match super::templates::compile_templates(
        global.as_ref(),
        project.as_ref(),
        experimental_templates,
    ) {
        Ok(templates) => templates,
        Err(error) => return fail(display, diagnostics, error),
    };
    // A hook's problems stop only the writes it is on, not startup.
    let hooks = crate::hook::config::load(
        global.as_ref(),
        project.as_ref(),
        root.as_deref(),
        process.inputs.env("HOME"),
    );
    let inputs = OptionInputs {
        env: &process.inputs,
        dotenv: &dotenv,
        project: project.as_ref(),
        global: global.as_ref(),
    };
    let retired_vcs = match retired_vcs(&inputs) {
        Ok(sources) => sources,
        Err(error) => return fail(display, diagnostics, option_error(error)),
    };
    let retired_pr_template = match retired_pr_template(&inputs) {
        Ok(sources) => sources,
        Err(error) => return fail(display, diagnostics, option_error(error)),
    };
    let retired_settings = retired_vcs
        .into_iter()
        .map(RetiredSetting::Vcs)
        .chain(
            retired_pr_template
                .into_iter()
                .map(RetiredSetting::PrTemplate),
        )
        .collect();
    let options = match ConfigOptions::from_inputs(inputs) {
        Ok(options) => options,
        Err(error) => return fail(display, diagnostics, option_error(error)),
    };
    let oauth_client_id = match oauth_client_id(process) {
        Ok(client_id) => client_id,
        Err(error) => return fail(display, diagnostics, error),
    };
    let dotenv_oauth_client_id = dotenv
        .applied
        .keys()
        .any(|name| {
            if process.inputs.os == OsFamily::Windows {
                name.eq_ignore_ascii_case(OAUTH_CLIENT_ID_VAR)
            } else {
                name == OAUTH_CLIENT_ID_VAR
            }
        })
        .then(|| dotenv.source_path.clone())
        .flatten();
    let overlay = dotenv
        .applied
        .into_iter()
        .filter(|(name, _)| {
            let normalized = if process.inputs.os == OsFamily::Windows {
                name.to_ascii_uppercase()
            } else {
                name.clone()
            };
            !process.inputs.process_env.contains_key(&normalized)
                && !PROCESS_ONLY_VARS.contains(&normalized.as_str())
        })
        .collect();
    let child_env = ChildEnvOverlay {
        os: process.inputs.os,
        values: overlay,
    };
    let pager = process.pager.clone();
    StartupReport {
        settings: display,
        diagnostics,
        result: Ok(StartupConfig {
            options,
            retired_settings,
            templates,
            hooks,
            child_env,
            pager,
            cache_dir: crate::platform::markdown_assets::cache_root(
                process.inputs.os,
                process.inputs.env("XDG_CACHE_HOME"),
                process.inputs.env("HOME"),
                process.inputs.env("LOCALAPPDATA"),
            ),
            network_env: NetworkEnv::from_process(process),
            kitty_graphics: crate::platform::kitty::supported(|name| process.inputs.env(name)),
            less_utf_chardef: process.inputs.env("LESSUTFCHARDEF").map(str::to_owned),
            oauth_client_id,
            dotenv_oauth_client_id,
            headless: headless(process),
        }),
    }
}

pub fn render_diagnostic(diagnostic: &StartupDiagnostic, color: bool) -> String {
    let (message, suggestion) = match diagnostic {
        StartupDiagnostic::Dotenv(diagnostic) => render_dotenv(diagnostic),
    };
    format!(
        "{}\n{}\n",
        style::warning(&message, color),
        style::gray(&suggestion, color)
    )
}

/// Informational: ignored settings are safe to keep and never need cleanup.
pub fn render_retired_setting(setting: &RetiredSetting, color: bool) -> String {
    let (key, source, guidance) = match setting {
        RetiredSetting::Vcs(source) => (
            OptionKey::RetiredVcs,
            source,
            "Commands name their tool instead: `linear issue jj start` for jj, `linear issue git start` for git, and `linear issue gh pr` for pull requests.",
        ),
        RetiredSetting::PrTemplate(source) => (
            OptionKey::RetiredPrTemplate,
            source,
            "To start the body from a file, pass it to `linear issue gh pr <ISSUE> --body-file <FILE>`; the issue links follow it.",
        ),
    };
    let message = format!(
        "Note: {} from {} is ignored; it has no effect in 4.0. It is safe to leave this setting in place.",
        key.spelling(source),
        source.label(),
    );
    style::gray(&format!("{message}\n  {guidance}\n"), color)
}

fn render_dotenv(diagnostic: &ConfigDiagnostic) -> (String, String) {
    let (message, suggestion) = match &diagnostic.reason {
        DiagnosticReason::Unusable(reason) => (
            format!(
                "Warning: Ignoring {}: {reason}. No variables were loaded from it.",
                diagnostic.path.display()
            ),
            "  Set LINEAR_IGNORE_ENV_FILE=1 to skip .env loading entirely.",
        ),
        DiagnosticReason::InvalidLines(keys) => (
            format!(
                "Warning: Ignoring {} in {}: the line could not be parsed.",
                keys.join(", "),
                diagnostic.path.display()
            ),
            "  Check for an unclosed quote or a malformed KEY=value line.",
        ),
        DiagnosticReason::Unexpanded { key, reference } => (
            format!(
                "Warning: Ignoring {key} in {}: .env values are not expanded, so {reference} would be used literally.",
                diagnostic.path.display()
            ),
            "  Put the value itself in .env or the environment, or single-quote it to keep a literal $.",
        ),
    };
    (message, suggestion.to_owned())
}

#[cfg(test)]
mod tests;
