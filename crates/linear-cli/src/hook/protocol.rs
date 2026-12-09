//! What a pre-write hook reads on stdin, and its JSON Schema, derived from
//! the same types so the two cannot disagree.
use schemars::generate::SchemaSettings;
use schemars::transform::RecursiveTransform;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::Op;
use crate::commands::text_input;
use crate::graphql::edit::Edit;
use crate::graphql::operations::comment::{AddCommentVariables, CommentCreateInput};
use crate::graphql::operations::issue::{
    CreateIssueVariables, IssueCreateInput, IssueUpdateInput, UpdateIssueVariables,
};

/// The envelope's `v`.
const PROTOCOL_VERSION: u8 = 1;

/// A write hooks run on, bound to its [`Op`] and to what a rewrite of it
/// prints.
pub trait Covered: Serialize + Sized {
    const OP: Op;
    /// What a rewrite of this write prints, or [`CheckOnly`].
    type Rewrite: Rewrite<Self>;

    fn write<'a>(&'a self, workspace: Option<&'a str>) -> Write<'a>;
}

impl Covered for CreateIssueVariables {
    const OP: Op = Op::IssueCreate;
    type Rewrite = IssueCreateRewrite;

    fn write<'a>(&'a self, workspace: Option<&'a str>) -> Write<'a> {
        Write::IssueCreate {
            workspace,
            input: &self.input,
        }
    }
}

impl Covered for UpdateIssueVariables {
    const OP: Op = Op::IssueUpdate;
    type Rewrite = CheckOnly;

    fn write<'a>(&'a self, workspace: Option<&'a str>) -> Write<'a> {
        Write::IssueUpdate {
            workspace,
            id: &self.id,
            input: &self.input,
        }
    }
}

impl Covered for AddCommentVariables {
    const OP: Op = Op::CommentCreate;
    type Rewrite = CommentRewrite;

    fn write<'a>(&'a self, workspace: Option<&'a str>) -> Write<'a> {
        Write::CommentCreate {
            workspace,
            input: &self.input,
        }
    }
}

/// `{"v":1,"op":…,"workspace":…}`, then `id` for an update, then `input`.
/// The CLI owns these names and their meanings; they are not the mutation's
/// GraphQL variables, so a later operation with a different mutation still
/// fits them.
#[derive(Serialize, JsonSchema)]
#[schemars(
    title = "linear hook input",
    description = "The write a command proposes, which a pre-write hook reads on stdin. A rewrite prints `#/$defs/CommentRewrite` for a comment or `#/$defs/IssueCreateRewrite` for a new issue, or nothing to leave the write unchanged."
)]
pub struct Envelope<'a> {
    #[schemars(schema_with = "protocol_version")]
    v: u8,
    #[serde(flatten)]
    write: Write<'a>,
}

impl<'a> Envelope<'a> {
    pub fn new(write: Write<'a>) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            write,
        }
    }
}

fn protocol_version(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "const": PROTOCOL_VERSION, "description": "The protocol version" })
}

// The operation, under `op`, with what it writes. Doc comments here would
// become schema descriptions.
#[derive(Serialize, JsonSchema)]
#[serde(tag = "op")]
pub enum Write<'a> {
    #[serde(rename = "issue.create")]
    IssueCreate {
        /// The workspace the command logs in with, or null when it uses an API key directly
        workspace: Option<&'a str>,
        input: &'a IssueCreateInput,
    },
    #[serde(rename = "issue.update")]
    IssueUpdate {
        /// The workspace the command logs in with, or null when it uses an API key directly
        workspace: Option<&'a str>,
        /// The issue being updated, as an identifier like ENG-123
        id: &'a str,
        input: &'a IssueUpdateInput,
    },
    #[serde(rename = "comment.create")]
    CommentCreate {
        /// The workspace the command logs in with, or null when it uses an API key directly
        workspace: Option<&'a str>,
        input: &'a CommentCreateInput,
    },
}

/// What a rewrite of `V` prints: a closed object naming only the input
/// fields it replaces, under their names in `input`. Fields a rewrite can
/// name are free text the command already sends; references, the target and
/// the team never are. Decoded straight from the program's output, so an
/// unknown or repeated key is an error.
pub trait Rewrite<V>: DeserializeOwned {
    /// Its name under `$defs`, or `None` when `V` can only be checked.
    const NAME: Option<&'static str>;

    /// Its closed JSON Schema. Only called when [`Self::NAME`] is set.
    fn schema() -> serde_json::Value;

    /// `write` with this output's fields in place of its own, or why they
    /// cannot replace them, completing "Hook <id> …".
    fn apply(self, write: &V) -> Result<V, String>;
}

/// The rewrite of a write that can only be checked: nothing decodes to it.
#[derive(Deserialize)]
pub enum CheckOnly {}

impl<V> Rewrite<V> for CheckOnly {
    const NAME: Option<&'static str> = None;

    fn schema() -> serde_json::Value {
        unreachable!("a write that can only be checked has no rewrite schema")
    }

    fn apply(self, _: &V) -> Result<V, String> {
        match self {}
    }
}

/// What a comment rewrite prints: the new body, and nothing else.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "What a rewrite of a comment prints to replace its body: the new Markdown body, without attachment links. Print nothing to leave the comment unchanged."
)]
pub struct CommentRewrite {
    /// Blank text is refused: a rewrite cannot empty a comment.
    // U+0085, which the CLI trims but ECMAScript's `\s` does not match,
    // counts as blank too.
    #[schemars(regex(pattern = r"[^\s\u0085]"))]
    pub body: String,
}

impl Rewrite<AddCommentVariables> for CommentRewrite {
    const NAME: Option<&'static str> = Some("CommentRewrite");

    fn schema() -> serde_json::Value {
        closed::<Self>()
    }

    /// The body is normalized like `--body-file` text, so a previewed body
    /// posted again from a file is the same.
    fn apply(self, write: &AddCommentVariables) -> Result<AddCommentVariables, String> {
        let body = text_input::normalize(&self.body);
        if body.is_empty() {
            return Err("left the body empty".to_owned());
        }
        Ok(AddCommentVariables {
            input: CommentCreateInput {
                body,
                ..write.input.clone()
            },
        })
    }
}

/// What a rewrite of a new issue prints: the new description, and nothing
/// else.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    description = "What a rewrite of a new issue prints to replace the description the command sends: the new Markdown description. It can only replace a description the command sets, never add one, since Linear fills an omitted description from a template. Print nothing to leave the issue unchanged."
)]
pub struct IssueCreateRewrite {
    /// Blank text is refused: a rewrite cannot empty a description.
    // U+0085, which the CLI trims but ECMAScript's `\s` does not match,
    // counts as blank too.
    #[schemars(regex(pattern = r"[^\s\u0085]"))]
    pub description: String,
}

impl Rewrite<CreateIssueVariables> for IssueCreateRewrite {
    const NAME: Option<&'static str> = Some("IssueCreateRewrite");

    fn schema() -> serde_json::Value {
        closed::<Self>()
    }

    /// Only a description the command sets is replaced: an omitted one is
    /// Linear's to fill from a template, which an explicit description would
    /// displace. The text is normalized like `--description-file` text.
    fn apply(self, write: &CreateIssueVariables) -> Result<CreateIssueVariables, String> {
        if !matches!(write.input.description, Edit::Set(_)) {
            return Err(format!(
                "printed a description, but this {} sends none; print nothing when `input.description` is absent",
                Op::IssueCreate
            ));
        }
        let description = text_input::normalize(&self.description);
        // Blank as the schema's pattern sees it: ECMAScript's `\s` also
        // matches U+FEFF, which Rust's whitespace does not.
        if description
            .chars()
            .all(|c| c.is_whitespace() || c == '\u{feff}')
        {
            return Err("left the description blank".to_owned());
        }
        let mut variables = write.clone();
        variables.input.description = Edit::Set(description);
        Ok(variables)
    }
}

/// What a rewrite on an operation prints: its name under `$defs` and its
/// closed schema.
pub struct RewriteOutput {
    pub name: &'static str,
    pub schema: fn() -> serde_json::Value,
}

/// What a rewrite on `op` prints, from the write type bound to `op`; `None`
/// when `op` can only be checked. Config validation, the schema and the
/// runner all follow these bindings.
pub fn rewrite(op: Op) -> Option<RewriteOutput> {
    fn bound<V: Covered>(op: Op) -> Option<RewriteOutput> {
        assert_eq!(V::OP, op, "{op} is bound to the write of {}", V::OP);
        V::Rewrite::NAME.map(|name| RewriteOutput {
            name,
            schema: V::Rewrite::schema,
        })
    }
    match op {
        Op::IssueCreate => bound::<CreateIssueVariables>(op),
        Op::IssueUpdate => bound::<UpdateIssueVariables>(op),
        Op::CommentCreate => bound::<AddCommentVariables>(op),
    }
}

/// The JSON Schema `linear hook schema` prints: the root validates what a
/// hook reads, and a `$defs` entry per rewritable operation, such as
/// `#/$defs/CommentRewrite`, what a rewrite of it prints.
///
/// It keeps to keywords common tools handle: no `format`, which strict
/// validators reject when unknown. What a hook reads is open: no object in
/// it sets `additionalProperties: false`, so a hook that validates its stdin
/// keeps working when a later version adds a key. What a rewrite prints is
/// closed, as the CLI decodes it.
pub fn schema() -> serde_json::Value {
    let settings = SchemaSettings::draft2020_12()
        .for_serialize()
        .with_transform(RecursiveTransform(|schema: &mut Schema| {
            schema.remove("format");
            if schema.get("additionalProperties") == Some(&false.into()) {
                schema.remove("additionalProperties");
            }
        }));
    let mut generated = SchemaGenerator::new(settings)
        .into_root_schema_for::<Envelope<'static>>()
        .to_value();
    let generated = generated
        .as_object_mut()
        .expect("a root schema is an object");
    let mut take = |key: &str| {
        generated
            .shift_remove(key)
            .unwrap_or_else(|| unreachable!("the root schema has {key}"))
    };
    let shared = take("properties");
    let shared_required = take("required");
    let mut schema = serde_json::Map::new();
    // People read this file: what it is first, its definitions last.
    for key in ["$schema", "title", "description", "type", "oneOf", "$defs"] {
        schema.insert(key.to_owned(), take(key));
    }
    assert!(generated.is_empty(), "unplaced root keys: {generated:?}");
    let branches = schema
        .get_mut("oneOf")
        .and_then(serde_json::Value::as_array_mut)
        .expect("oneOf is a list");
    for branch in branches {
        prepend(branch, "properties", &shared);
        prepend(branch, "required", &shared_required);
    }
    let defs = schema
        .get_mut("$defs")
        .and_then(serde_json::Value::as_object_mut)
        .expect("$defs is an object");
    for RewriteOutput { name, schema } in Op::ALL.into_iter().filter_map(rewrite) {
        let previous = defs.insert(name.to_owned(), schema());
        assert!(previous.is_none(), "{name} is defined once");
    }
    schema.into()
}

/// The schema of what a rewrite prints, generated apart from the open stdin
/// schema so it stays closed.
fn closed<T: JsonSchema>() -> serde_json::Value {
    let mut rewrite = SchemaGenerator::new(SchemaSettings::draft2020_12())
        .into_root_schema_for::<T>()
        .to_value();
    let rewrite_object = rewrite.as_object_mut().expect("a root schema is an object");
    for key in ["$schema", "title"] {
        rewrite_object
            .shift_remove(key)
            .unwrap_or_else(|| unreachable!("the rewrite schema has {key}"));
    }
    rewrite
}

/// Puts the envelope's own `shared` entries before the branch's at `key`.
fn prepend(branch: &mut serde_json::Value, key: &str, shared: &serde_json::Value) {
    let own = branch
        .get_mut(key)
        .unwrap_or_else(|| unreachable!("a branch has {key}"));
    match (std::mem::replace(own, shared.clone()), own) {
        (serde_json::Value::Object(rest), serde_json::Value::Object(merged)) => merged.extend(rest),
        (serde_json::Value::Array(rest), serde_json::Value::Array(merged)) => merged.extend(rest),
        (rest, merged) => unreachable!("{key} cannot merge {rest} into {merged}"),
    }
}

#[cfg(test)]
mod tests;
