//! The schema against what the CLI actually serializes. Fixtures are
//! exhaustive struct literals, so a new input field fails to compile here
//! until it is given a value and a schema.
use std::collections::BTreeSet;

use chrono::NaiveDate;
use serde_json::{Value, json};

use super::*;
use crate::graphql::edit::Edit;
use crate::graphql::operations::comment::CommentCreateInput;
use crate::graphql::operations::issue::{IssueCreateInput, IssueUpdateInput, SlaDayCountType};
use crate::graphql::scalars::{Json, TimelessDate};

#[derive(Clone, Copy)]
enum Fill {
    /// Every field sent with a value.
    Set,
    /// Every nullable field sent as null; lists omitted.
    Clear,
    /// Only the required fields.
    Minimal,
}

fn edit<T>(fill: Fill, value: T) -> Edit<T> {
    match fill {
        Fill::Set => Edit::Set(value),
        Fill::Clear => Edit::Clear,
        Fill::Minimal => Edit::Unchanged,
    }
}

fn list(fill: Fill) -> Option<Vec<String>> {
    match fill {
        Fill::Set => Some(vec!["label".to_owned()]),
        Fill::Clear | Fill::Minimal => None,
    }
}

fn date() -> TimelessDate {
    TimelessDate(NaiveDate::from_ymd_opt(2026, 1, 2).expect("a valid date"))
}

fn create(fill: Fill) -> CreateIssueVariables {
    let s = |value: &str| edit(fill, value.to_owned());
    CreateIssueVariables {
        input: IssueCreateInput {
            title: s("title"),
            assignee_id: s("user"),
            delegate_id: s("agent"),
            due_date: edit(fill, date()),
            parent_id: s("parent"),
            priority: edit(fill, 1),
            estimate: edit(fill, 2),
            label_ids: list(fill),
            team_id: "team".to_owned(),
            project_id: s("project"),
            project_milestone_id: s("milestone"),
            cycle_id: s("cycle"),
            state_id: s("state"),
            template_id: s("template"),
            use_default_template: edit(fill, true),
            description: s("description"),
        },
    }
}

fn update(fill: Fill) -> UpdateIssueVariables {
    let s = |value: &str| edit(fill, value.to_owned());
    UpdateIssueVariables {
        id: "ENG-1".to_owned(),
        input: IssueUpdateInput {
            title: s("title"),
            assignee_id: s("user"),
            delegate_id: s("agent"),
            due_date: edit(fill, date()),
            parent_id: s("parent"),
            priority: edit(fill, 1),
            estimate: edit(fill, 2),
            description: s("description"),
            description_data: edit(fill, Json("{}".to_owned())),
            trashed: edit(fill, true),
            sla_type: edit(fill, SlaDayCountType::OnlyBusinessDays),
            label_ids: list(fill),
            added_label_ids: list(fill),
            removed_label_ids: list(fill),
            team_id: s("team"),
            project_id: s("project"),
            project_milestone_id: s("milestone"),
            cycle_id: s("cycle"),
            state_id: s("state"),
        },
    }
}

fn comment(fill: Fill) -> AddCommentVariables {
    let s = |value: &str| match fill {
        Fill::Set => Some(value.to_owned()),
        Fill::Clear | Fill::Minimal => None,
    };
    AddCommentVariables {
        input: CommentCreateInput {
            body: "Hi".to_owned(),
            parent_id: s("parent"),
            id: s("comment"),
            issue_id: s("ENG-1"),
            document_content_id: s("document"),
            project_id: s("project"),
            initiative_id: s("initiative"),
        },
    }
}

fn input<V: Covered>(variables: &V) -> serde_json::Map<String, Value> {
    let envelope = serde_json::to_value(Envelope::new(variables.write(None))).expect("encodes");
    let Value::Object(input) = envelope["input"].clone() else {
        panic!("input is an object: {envelope}")
    };
    input
}

fn keys(input: &serde_json::Map<String, Value>) -> BTreeSet<String> {
    input.keys().cloned().collect()
}

/// Checks `$defs.<name>` against what `fixture` serializes.
fn matches_serialization<V: Covered>(name: &str, fixture: fn(Fill) -> V) {
    let schema = schema();
    let def = &schema["$defs"][name];
    let properties = def["properties"].as_object().expect("properties");
    let full = input(&fixture(Fill::Set));
    assert_eq!(
        properties.keys().cloned().collect::<BTreeSet<_>>(),
        keys(&full),
        "{name} properties"
    );
    let required = def["required"]
        .as_array()
        .map_or_else(BTreeSet::new, |required| {
            required
                .iter()
                .map(|key| key.as_str().expect("a key").to_owned())
                .collect()
        });
    assert_eq!(
        required,
        keys(&input(&fixture(Fill::Minimal))),
        "{name} required"
    );
    // Every value sent, null included, has a type its property allows.
    for (key, value) in full.iter().chain(&input(&fixture(Fill::Clear))) {
        let allowed = &properties[key]["type"];
        let allowed = match allowed {
            Value::String(one) => vec![one.as_str()],
            Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
            _ => panic!("{name}.{key} has no type: {allowed}"),
        };
        let kind = match value {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(number) if number.is_i64() || number.is_u64() => "integer",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        assert!(
            allowed.contains(&kind) || (kind == "integer" && allowed.contains(&"number")),
            "{name}.{key} is sent as {value} but its schema allows {allowed:?}"
        );
    }
    assert!(def.get("additionalProperties").is_none(), "{name} is open");
    for (key, value) in &full {
        if value.is_array() {
            assert_eq!(
                properties[key],
                json!({ "type": "array", "items": { "type": "string" } }),
                "{name}.{key}"
            );
        }
    }
}

#[test]
fn input_schemas_match_what_the_cli_sends() {
    matches_serialization("IssueCreateInput", create);
    matches_serialization("IssueUpdateInput", update);
    matches_serialization("CommentCreateInput", comment);
}

fn op_of<V: Covered>(variables: &V) {
    let envelope =
        serde_json::to_value(Envelope::new(variables.write(Some("acme")))).expect("encodes");
    assert_eq!(envelope["op"], V::OP.name());
    assert_eq!(
        serde_json::from_value::<Op>(envelope["op"].clone()).expect("an op"),
        V::OP
    );
    assert_eq!(envelope["v"], 1);
    assert_eq!(envelope["workspace"], "acme");
}

#[test]
fn each_write_is_sent_under_its_op() {
    op_of(&create(Fill::Minimal));
    op_of(&update(Fill::Minimal));
    op_of(&comment(Fill::Minimal));
}

#[test]
fn each_op_branch_is_open_and_lists_the_envelope_in_wire_order() {
    let schema = schema();
    assert!(schema.get("unevaluatedProperties").is_none());
    let branches = schema["oneOf"].as_array().expect("one branch per op");
    let ops = [Op::IssueCreate, Op::IssueUpdate, Op::CommentCreate];
    assert_eq!(branches.len(), ops.len());
    for (branch, op) in branches.iter().zip(ops) {
        let id = op == Op::IssueUpdate;
        let fields = ["v", "op", "workspace", "id", "input"]
            .into_iter()
            .filter(|field| id || *field != "id")
            .collect::<Vec<_>>();
        let properties = branch["properties"].as_object().expect("properties");
        assert_eq!(properties.keys().collect::<Vec<_>>(), fields, "{op}");
        assert_eq!(branch["required"], json!(fields), "{op}");
        assert!(branch.get("additionalProperties").is_none(), "{op} is open");
        assert_eq!(properties["v"]["const"], 1, "{op}");
        assert_eq!(properties["op"]["const"], op.name());
    }
}

#[test]
fn the_schema_has_no_format_keywords() {
    let text = schema().to_string();
    assert!(!text.contains("\"format\""), "{text}");
}

/// Every object a hook reads keeps unknown keys and every string takes any
/// value, so a hook that validates its stdin keeps working when linear adds
/// a key or Linear adds an enum value. Only what a rewrite prints is closed.
#[test]
fn the_schema_is_open_and_has_no_enums() {
    fn walk(path: &str, value: &Value) {
        match value {
            Value::Object(map) => {
                assert_ne!(
                    map.get("additionalProperties"),
                    Some(&Value::Bool(false)),
                    "{path} is closed"
                );
                assert!(map.get("enum").is_none(), "{path} has an enum");
                for (key, child) in map {
                    walk(&format!("{path}/{key}"), child);
                }
            }
            Value::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    walk(&format!("{path}/{index}"), child);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
    let mut schema = schema();
    let defs = schema["$defs"].as_object_mut().expect("$defs");
    for name in ["CommentRewrite", "IssueCreateRewrite"] {
        defs.shift_remove(name)
            .unwrap_or_else(|| panic!("{name} is defined"));
    }
    walk("#", &schema);
}

/// A rewrite prints exactly one text field, not blank, closed like the CLI's
/// decoder; an operation that can only be checked has no output.
#[test]
fn each_rewrite_output_is_closed_and_holds_only_its_field() {
    let schema = schema();
    let outputs = Op::ALL
        .into_iter()
        .map(|op| (op, rewrite(op).map(|output| output.name)))
        .collect::<Vec<_>>();
    assert_eq!(
        outputs,
        [
            (Op::IssueCreate, Some("IssueCreateRewrite")),
            (Op::IssueUpdate, None),
            (Op::CommentCreate, Some("CommentRewrite")),
        ]
    );
    for (name, field, blank) in [
        ("CommentRewrite", "body", "a comment"),
        ("IssueCreateRewrite", "description", "a description"),
    ] {
        let output = &schema["$defs"][name];
        assert_eq!(output["type"], "object", "{name}");
        assert_eq!(output["additionalProperties"], false, "{name}");
        assert_eq!(output["required"], json!([field]), "{name}");
        assert_eq!(
            output["properties"],
            json!({ field: {
                "type": "string",
                "description": format!("Blank text is refused: a rewrite cannot empty {blank}."),
                "pattern": "[^\\s\\u0085]"
            } }),
            "{name}"
        );
        let keys = output
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            keys,
            BTreeSet::from([
                "type",
                "properties",
                "required",
                "additionalProperties",
                "description"
            ]),
            "{name}"
        );
    }
}

fn issue_rewrite(description: &str) -> IssueCreateRewrite {
    IssueCreateRewrite {
        description: description.to_owned(),
    }
}

/// An omitted description is Linear's to fill from a template, and a cleared
/// one is the caller's choice: a rewrite replaces only text the command sets.
#[test]
fn an_issue_rewrite_replaces_only_a_description_the_command_sets() {
    let mut written = create(Fill::Minimal);
    written.input.description = Edit::Set("Steps.".to_owned());
    let rewritten = issue_rewrite("\u{feff}Steps.\n\n_Credit._\n\n")
        .apply(&written)
        .expect("replaces a set description");
    let mut expected = written.clone();
    expected.input.description = Edit::Set("Steps.\n\n_Credit._".to_owned());
    assert_eq!(
        serde_json::to_value(&rewritten).expect("encodes"),
        serde_json::to_value(&expected).expect("encodes")
    );

    for description in [Edit::Unchanged, Edit::Clear] {
        let mut written = create(Fill::Set);
        written.input.description = description;
        let error = issue_rewrite("Credit.")
            .apply(&written)
            .expect_err("nothing to replace");
        assert!(error.contains("sends none"), "{error}");
    }
}

/// Blank as the published pattern sees it, which also counts U+FEFF and
/// U+0085; indentation inside the text is kept.
#[test]
fn an_issue_rewrite_cannot_blank_the_description() {
    let mut written = create(Fill::Minimal);
    written.input.description = Edit::Set("Steps.".to_owned());
    for blank in ["", " \n\t", " \u{feff}", "\u{85}", "\u{feff}\u{2003}"] {
        let error = issue_rewrite(blank).apply(&written).expect_err("blank");
        assert_eq!(error, "left the description blank", "{blank:?}");
    }
    let indented = issue_rewrite("    code\n- item")
        .apply(&written)
        .expect("indented Markdown");
    assert_eq!(
        indented.input.description,
        Edit::Set("    code\n- item".to_owned())
    );
}

#[test]
fn sla_type_lists_its_current_values_in_its_description() {
    let schema = schema();
    let property = &schema["$defs"]["IssueUpdateInput"]["properties"]["slaType"];
    assert_eq!(property["type"], json!(["string", "null"]));
    let description = property["description"].as_str().expect("a description");
    for value in [SlaDayCountType::All, SlaDayCountType::OnlyBusinessDays] {
        // A new variant fails to compile here until it is listed above.
        match value {
            SlaDayCountType::All | SlaDayCountType::OnlyBusinessDays => {}
        }
        let wire = serde_json::to_value(value).expect("encodes");
        let wire = wire.as_str().expect("a string");
        assert!(description.contains(&format!("`{wire}`")), "{description}");
    }
}
