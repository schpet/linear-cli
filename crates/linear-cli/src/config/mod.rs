//! Config files, `.env`, environment variables and network settings.
mod discover;
mod dotenv;
mod network;
mod options;
mod parse;
mod runtime;
mod source;
mod startup;
mod templates;

pub use options::{
    AssignSelf, ConfigOptions, ConfigSecret, EndpointSource, IssueSort, OptionSource,
    ResolvedEndpoint,
};
pub use parse::{ConfigTier, parse_config_tier};
pub use runtime::ProcessEnvSnapshot;
pub(crate) use source::absent;
/// Crate-internal lexical path normalization shared with credential discovery.
pub(crate) use source::lexical as lexical_config_path;
pub use source::{
    ConfigInputs, FileKind, FileSource, MAX_CONFIG_BYTES, OsFamily, RawConfigFile, RealFileSource,
    repo_root,
};
pub use startup::{
    ChildEnvOverlay, DisplaySettings, RetiredSetting, StartupConfig, load_startup,
    render_diagnostic, render_retired_setting,
};
pub use templates::{apply_template_overrides, load_template_config};

#[cfg(test)]
mod test_support;
#[cfg(test)]
pub(crate) use test_support::fixture_path;

#[cfg(test)]
pub(crate) use dotenv::{ConfigDiagnostic, DiagnosticReason, SelectedEnv};
#[cfg(test)]
pub(crate) use options::OptionInputs;

#[cfg(test)]
mod templates_tests;
