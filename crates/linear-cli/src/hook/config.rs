//! Reading `[hooks.<id>]` from the global and project config files.
//!
//! A problem in a hook's definition never stops the config from loading:
//! it is kept, and fails only the covered writes the hook is on (every
//! covered write when even that cannot be read), `linear config check` and
//! `linear hook trust`. Reads and other commands are unaffected.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{Hook, Op, Origin, Phase};
use crate::commands::json::quoted;
use crate::config::{ConfigTier, lexical_config_path};
use crate::error::Error;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    /// Read on its own first, to know which writes a problem stops.
    #[serde(rename = "on")]
    _on: toml::Value,
    check: Option<String>,
    rewrite: Option<String>,
}

const HINT: &str = "Declare each hook as [hooks.<id>] with `on`, a list of operations such as `[\"issue.create\", \"comment.create\"]` (`linear hook schema` lists them all), and exactly one of `check = \"path\"` or `rewrite = \"path\"`.";

pub(super) const OWN_DIRECTORY_HINT: &str = "Give the hook's program a directory of its own: every file beside it is part of what is trusted.";

/// The hooks of both config tiers: those that can run, what is wrong with
/// the others, and notes about operations this version does not know.
#[derive(Clone, Debug, Default)]
pub struct HookConfig {
    /// The hooks that can run, sorted by ID.
    pub hooks: Vec<Hook>,
    /// Sorted by ID, those without one first.
    pub problems: Vec<Problem>,
    pub notes: Vec<String>,
}

/// A hook definition that cannot run.
#[derive(Clone, Debug)]
pub struct Problem {
    /// The hook it is about, when that is known; `--skip-hook` can skip it.
    pub id: Option<String>,
    pub scope: Scope,
    pub message: String,
    pub hint: String,
}

/// The covered writes a [`Problem`] stops.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Scope {
    /// Every covered write: the problem hides which operations it is on.
    Every,
    /// The writes of these operations, sorted.
    Ops(Vec<Op>),
}

impl Problem {
    pub fn affects(&self, op: Op) -> bool {
        match &self.scope {
            Scope::Every => true,
            Scope::Ops(ops) => ops.contains(&op),
        }
    }

    pub fn error(&self) -> Error {
        Error::new(self.message.clone()).with_hint(self.hint.clone())
    }
}

impl HookConfig {
    /// The problems that stop a write of `op`.
    pub fn problems_on(&self, op: Op) -> impl Iterator<Item = &Problem> {
        self.problems
            .iter()
            .filter(move |problem| problem.affects(op))
    }
}

/// What one tier declares under an ID: the hook, or why it cannot run.
struct Declared {
    id: String,
    /// The known operations, when `on` could be read.
    ops: Option<Vec<Op>>,
    outcome: Outcome,
}

enum Outcome {
    Runs(Hook),
    /// Every operation it names is unknown here, so it never runs.
    Inert,
    Fails(Problem),
}

/// Every hook of both tiers. `root` is the repository root a project hook
/// belongs to, and `home` expands a leading `~/`.
pub fn load(
    global: Option<&ConfigTier>,
    project: Option<&ConfigTier>,
    root: Option<&Path>,
    home: Option<&str>,
) -> HookConfig {
    let mut config = HookConfig::default();
    // The tier each readable ID was first declared in, with its operations.
    let mut first: BTreeMap<String, (PathBuf, Vec<Op>)> = BTreeMap::new();
    let mut collided = BTreeSet::new();
    for (tier, is_project) in [(global, false), (project, true)] {
        let Some(tier) = tier else { continue };
        for declared in tier_hooks(tier, is_project, root, home, &mut config) {
            if let Some(ops) = &declared.ops {
                if let Some((path, earlier)) = first.get(&declared.id) {
                    let mut union = earlier.clone();
                    union.extend(ops.iter().copied());
                    union.sort();
                    union.dedup();
                    config.problems.push(Problem {
                        id: Some(declared.id.clone()),
                        scope: Scope::Ops(union),
                        message: format!(
                            "hook {} is declared in both {} and {}",
                            key(&declared.id),
                            escaped(&path.display().to_string()),
                            escaped(&tier.path.display().to_string())
                        ),
                        hint: "Rename or remove one of them.".to_owned(),
                    });
                    collided.insert(declared.id.clone());
                } else {
                    first.insert(declared.id.clone(), (tier.path.clone(), ops.clone()));
                }
            }
            match declared.outcome {
                Outcome::Runs(hook) => config.hooks.push(hook),
                Outcome::Inert => {}
                Outcome::Fails(problem) => config.problems.push(problem),
            }
        }
    }
    // Neither of two hooks with one ID runs: trust and `--skip-hook` name
    // hooks by ID.
    config.hooks.retain(|hook| !collided.contains(&hook.id));
    config.hooks.sort_by(|a, b| a.id.cmp(&b.id));
    config.problems.sort_by(|a, b| a.id.cmp(&b.id));
    config
}

fn tier_hooks(
    tier: &ConfigTier,
    is_project: bool,
    root: Option<&Path>,
    home: Option<&str>,
    config: &mut HookConfig,
) -> Vec<Declared> {
    let Some(section) = tier.table.get("hooks") else {
        return Vec::new();
    };
    let shown = escaped(&tier.path.display().to_string());
    // Messages can quote the config file: they are kept to one line of
    // printable text.
    let invalid = |id: Option<&str>, scope: Scope, message: &str| Problem {
        id: id.map(str::to_owned),
        scope,
        message: match id {
            Some(id) => format!(
                "invalid config file {shown}: [hooks.{}]: {}",
                key(id),
                escaped(message)
            ),
            None => format!("invalid config file {shown}: {}", escaped(message)),
        },
        hint: HINT.to_owned(),
    };
    let Some(definitions) = section.as_table() else {
        config.problems.push(invalid(
            None,
            Scope::Every,
            "[hooks] must be a table of hooks",
        ));
        return Vec::new();
    };
    let directory = tier.path.parent().unwrap_or(Path::new(""));
    let mut declared = Vec::new();
    for (id, definition) in definitions {
        let unreadable = |message: &str| Declared {
            id: id.clone(),
            ops: None,
            outcome: Outcome::Fails(invalid(Some(id), Scope::Every, message)),
        };
        let Some(on) = definition.as_table().and_then(|table| table.get("on")) else {
            declared.push(unreadable(
                "it must be a table with `on`, the operations it is on",
            ));
            continue;
        };
        let Some(names) = on
            .as_array()
            .and_then(|names| {
                names
                    .iter()
                    .map(toml::Value::as_str)
                    .collect::<Option<Vec<_>>>()
            })
            .filter(|names| !names.is_empty())
        else {
            declared.push(unreadable(
                "`on` must be a list naming at least one operation",
            ));
            continue;
        };
        // A repeat is an error even of a name this version does not know.
        let repeated = names
            .iter()
            .enumerate()
            .any(|(index, name)| names.iter().take(index).any(|other| other == name));
        let mut ops = Vec::new();
        let mut unknown = Vec::new();
        for name in &names {
            match Op::from_name(name) {
                Some(op) => ops.push(op),
                None => {
                    let name = escaped(&quoted(name));
                    if !unknown.contains(&name) {
                        unknown.push(name);
                    }
                }
            }
        }
        ops.sort();
        ops.dedup();
        if !unknown.is_empty() {
            let unknown = unknown.join(", ");
            config.notes.push(if ops.is_empty() {
                format!(
                    "hook {} in {shown} is only on {unknown}, which this version of linear does not run; it is ignored",
                    key(id)
                )
            } else {
                let known = ops.iter().map(|op| op.name()).collect::<Vec<_>>().join(", ");
                format!(
                    "hook {} in {shown} is also on {unknown}, which this version of linear does not run; it runs on {known}",
                    key(id)
                )
            });
        }
        if ops.is_empty() {
            declared.push(Declared {
                id: id.clone(),
                ops: Some(ops),
                outcome: Outcome::Inert,
            });
            continue;
        }
        let fails =
            |message: &str| Outcome::Fails(invalid(Some(id), Scope::Ops(ops.clone()), message));
        let outcome = match definition_hook(id, definition, &ops, repeated, directory, home) {
            Err(Failure::Invalid(message)) => fails(&message),
            Err(Failure::OwnDirectory(message)) => Outcome::Fails(Problem {
                hint: OWN_DIRECTORY_HINT.to_owned(),
                ..invalid(Some(id), Scope::Ops(ops.clone()), &message)
            }),
            Err(Failure::UnsupportedRewrite(unsupported)) => Outcome::Fails(Problem {
                hint: format!(
                    "Use `check` to accept or refuse them. A rewrite replaces the Markdown a write sends, so it can be on {}.",
                    quoted_ops(Op::ALL.into_iter().filter(|op| op.rewritable()))
                ),
                ..invalid(
                    Some(id),
                    Scope::Ops(ops.clone()),
                    &format!(
                        "{} can only be checked, not rewritten",
                        quoted_ops(unsupported.into_iter())
                    ),
                )
            }),
            Ok((phase, program)) => Outcome::Runs(Hook {
                id: id.clone(),
                on: ops.clone(),
                phase,
                program,
                origin: if is_project {
                    Origin::Project {
                        config: tier.path.clone(),
                        checkout: root.unwrap_or(directory).to_path_buf(),
                    }
                } else {
                    Origin::Global
                },
            }),
        };
        declared.push(Declared {
            id: id.clone(),
            ops: Some(ops),
            outcome,
        });
    }
    declared
}

/// `id` as a TOML key: bare when it may be, quoted otherwise.
pub(crate) fn key(id: &str) -> String {
    if !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        id.to_owned()
    } else {
        escaped(&quoted(id))
    }
}

/// `text` with every control character, line separator and format
/// character escaped as `\u{…}`, so text from a config file stays on one
/// line, cannot drive the terminal, and cannot reorder what is shown.
pub(crate) fn escaped(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') || is_format(c) {
                format!("\\u{{{:x}}}", u32::from(c))
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// Whether `c` is in Unicode's Format category (Cf): invisible characters
/// such as bidirectional controls and zero-width joiners.
fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{600}'..='\u{605}'
            | '\u{61c}'
            | '\u{6dd}'
            | '\u{70f}'
            | '\u{890}'..='\u{891}'
            | '\u{8e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

/// Why a definition whose operations are known cannot run.
enum Failure {
    Invalid(String),
    OwnDirectory(String),
    /// A rewrite on these operations, which can only be checked.
    UnsupportedRewrite(Vec<Op>),
}

/// `ops` as `` `a`, `b` and `c` ``.
fn quoted_ops(ops: impl Iterator<Item = Op>) -> String {
    let ops = ops.map(|op| format!("`{op}`")).collect::<Vec<_>>();
    match ops.as_slice() {
        [] => unreachable!("a list of operations is never empty"),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The phase and program of a definition on the known `ops`.
fn definition_hook(
    id: &str,
    definition: &toml::Value,
    ops: &[Op],
    repeated: bool,
    directory: &Path,
    home: Option<&str>,
) -> Result<(Phase, PathBuf), Failure> {
    let definition: Definition = definition
        .clone()
        .try_into()
        .map_err(|error: toml::de::Error| Failure::Invalid(error.message().to_owned()))?;
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(Failure::Invalid(
            "an ID may only contain letters, digits, `-` and `_`".to_owned(),
        ));
    }
    if repeated {
        return Err(Failure::Invalid("`on` names an operation twice".to_owned()));
    }
    let (phase, path) = match (definition.check, definition.rewrite) {
        (Some(path), None) => (Phase::Check, path),
        (None, Some(path)) => (Phase::Rewrite, path),
        (Some(_), Some(_)) | (None, None) => {
            return Err(Failure::Invalid(
                "set exactly one of `check` or `rewrite`".to_owned(),
            ));
        }
    };
    let unsupported = ops
        .iter()
        .copied()
        .filter(|op| !op.rewritable())
        .collect::<Vec<_>>();
    if phase == Phase::Rewrite && !unsupported.is_empty() {
        return Err(Failure::UnsupportedRewrite(unsupported));
    }
    let program = program_path(&path, directory, home).map_err(Failure::Invalid)?;
    if program
        .parent()
        .is_some_and(|parent| same_directory(parent, directory))
    {
        return Err(Failure::OwnDirectory(format!(
            "its program {} is in the config file's own directory",
            program.display()
        )));
    }
    Ok((phase, program))
}

/// Whether `a` and `b` name one directory: the same normalized spelling,
/// or, when both exist, the same directory through a link.
fn same_directory(a: &Path, b: &Path) -> bool {
    if lexical_config_path(a) == lexical_config_path(b) {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        (Err(_), _) | (_, Err(_)) => false,
    }
}

/// `path` as written in a config file in `directory`: a leading `~/` is the
/// home directory, and a relative path is relative to `directory`.
pub(super) fn program_path(
    path: &str,
    directory: &Path,
    home: Option<&str>,
) -> std::result::Result<PathBuf, String> {
    if path.is_empty() {
        return Err("the program path is empty".to_owned());
    }
    let full = match path.strip_prefix("~/") {
        Some(rest) => match home.filter(|home| !home.is_empty()) {
            Some(home) => Path::new(home).join(rest),
            None => return Err(format!("{path} starts with ~/ but HOME is not set")),
        },
        None => directory.join(path),
    };
    Ok(lexical_config_path(&full))
}

#[cfg(test)]
mod tests;
