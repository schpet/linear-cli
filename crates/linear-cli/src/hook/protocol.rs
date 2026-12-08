//! What a pre-write hook reads on stdin, and its JSON Schema, derived from
//! the same types so the two cannot disagree.
use schemars::generate::SchemaSettings;
use schemars::transform::RecursiveTransform;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

use super::Op;
use crate::graphql::operations::comment::{AddCommentVariables, CommentCreateInput};
use crate::graphql::operations::issue::{
    CreateIssueVariables, IssueCreateInput, IssueUpdateInput, UpdateIssueVariables,
};

/// The envelope's `v`.
const PROTOCOL_VERSION: u8 = 1;

/// A write hooks run on, bound to its [`Op`].
pub trait Covered: Serialize {
    const OP: Op;

    fn write<'a>(&'a self, workspace: Option<&'a str>) -> Write<'a>;
}

impl Covered for CreateIssueVariables {
    const OP: Op = Op::IssueCreate;

    fn write<'a>(&'a self, workspace: Option<&'a str>) -> Write<'a> {
        Write::IssueCreate {
            workspace,
            input: &self.input,
        }
    }
}

impl Covered for UpdateIssueVariables {
    const OP: Op = Op::IssueUpdate;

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
    description = "The write a command proposes, which a pre-write hook reads on stdin. A rewrite of a comment prints `#/$defs/CommentRewrite`, or nothing to leave it unchanged."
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

/// What a comment rewrite prints: the new body, and nothing else. Decoded
/// straight from the program's output, so an unknown or repeated key is an
/// error.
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

/// The JSON Schema `linear hook schema` prints: the root validates what a
/// hook reads, `#/$defs/CommentRewrite` what a comment rewrite prints.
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
    // Generated apart from the open stdin schema, so it stays closed.
    let mut rewrite = SchemaGenerator::new(SchemaSettings::draft2020_12())
        .into_root_schema_for::<CommentRewrite>()
        .to_value();
    let rewrite_object = rewrite.as_object_mut().expect("a root schema is an object");
    for key in ["$schema", "title"] {
        rewrite_object
            .shift_remove(key)
            .unwrap_or_else(|| unreachable!("the rewrite schema has {key}"));
    }
    let previous = schema
        .get_mut("$defs")
        .and_then(serde_json::Value::as_object_mut)
        .expect("$defs is an object")
        .insert("CommentRewrite".to_owned(), rewrite);
    assert!(previous.is_none(), "CommentRewrite is defined once");
    schema.into()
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
