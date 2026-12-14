//! The schema against what the CLI actually serializes. Fixtures are
//! exhaustive struct literals, so a new input field fails to compile here
//! until it is given a value and a schema.
use std::collections::BTreeSet;

use chrono::NaiveDate;
use serde_json::{Value, json};

use super::*;
use crate::graphql::edit::Edit;
use crate::graphql::operations::comment::{AddComment, CommentCreateInput};
use crate::graphql::operations::issue::{
    CreateIssue, IssueCreateInput, IssueUpdateInput, SlaDayCountType, UpdateIssue,
};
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

fn input<M: Covered>(variables: &M::Variables) -> serde_json::Map<String, Value> {
    let envelope = serde_json::to_value(Envelope::new(M::write(variables, None))).expect("encodes");
    let Value::Object(input) = envelope["input"].clone() else {
        panic!("input is an object: {envelope}")
    };
    input
}

fn keys(input: &serde_json::Map<String, Value>) -> BTreeSet<String> {
    input.keys().cloned().collect()
}

/// Checks `$defs.<name>` against what `fixture` serializes.
fn matches_serialization<M: Covered>(name: &str, fixture: fn(Fill) -> M::Variables) {
    let schema = schema();
    let def = &schema["$defs"][name];
    let properties = def["properties"].as_object().expect("properties");
    let full = input::<M>(&fixture(Fill::Set));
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
        keys(&input::<M>(&fixture(Fill::Minimal))),
        "{name} required"
    );
    // Every value sent, null included, has a type its property allows.
    for (key, value) in full.iter().chain(&input::<M>(&fixture(Fill::Clear))) {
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
    matches_serialization::<CreateIssue>("IssueCreateInput", create);
    matches_serialization::<UpdateIssue>("IssueUpdateInput", update);
    matches_serialization::<AddComment>("CommentCreateInput", comment);
}

fn op_of<M: Covered>(variables: &M::Variables) {
    let envelope =
        serde_json::to_value(Envelope::new(M::write(variables, Some("acme".to_owned()))))
            .expect("encodes");
    assert_eq!(envelope["op"], M::OP.name());
    assert_eq!(
        Op::from_name(envelope["op"].as_str().expect("a name")).expect("an op"),
        M::OP
    );
    assert_eq!(envelope["v"], 1);
    assert_eq!(envelope["workspace"], "acme");
}

#[test]
fn each_write_is_sent_under_its_op() {
    op_of::<CreateIssue>(&create(Fill::Minimal));
    op_of::<UpdateIssue>(&update(Fill::Minimal));
    op_of::<AddComment>(&comment(Fill::Minimal));
}

#[test]
fn each_op_branch_is_open_and_lists_the_envelope_in_wire_order() {
    let schema = schema();
    assert!(schema.get("unevaluatedProperties").is_none());
    let branches = schema["oneOf"].as_array().expect("one branch per op");
    assert_eq!(branches.len(), Op::ALL.len());
    for (branch, op) in branches.iter().zip(Op::ALL) {
        // `id` names what the write changes, when it already exists.
        let id =
            !(op.name().ends_with(".create") || matches!(op, Op::AttachmentLink | Op::FileUpload));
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
        let description = branch["description"].as_str().expect("a description");
        match markdown_field(op) {
            Some(field) => assert!(
                description.contains(&format!("A rewrite can change `input.{field}`")),
                "{op}: {description}"
            ),
            None => assert!(description.contains("Check only"), "{op}: {description}"),
        }
    }
}

#[test]
fn the_schema_has_no_format_keywords() {
    let text = schema().to_string();
    assert!(!text.contains("\"format\""), "{text}");
}

/// Every object a hook reads keeps unknown keys and every string takes any
/// value, so a hook that validates its stdin keeps working when linear adds
/// a key or Linear adds an enum value.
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
    walk("#", &schema());
}

#[test]
fn rewrites_change_the_fields_linear_documents_as_markdown() {
    let rewritable = Op::ALL
        .into_iter()
        .filter_map(|op| markdown_field(op).map(|field| (op, field)))
        .collect::<Vec<_>>();
    assert_eq!(
        rewritable,
        [
            (Op::IssueCreate, "description"),
            (Op::IssueUpdate, "description"),
            (Op::CommentCreate, "body"),
            (Op::CommentUpdate, "body"),
            (Op::DocumentCreate, "content"),
            (Op::DocumentUpdate, "content"),
            (Op::ProjectCreate, "content"),
            (Op::ProjectUpdate, "content"),
            (Op::ProjectUpdateCreate, "body"),
            (Op::ProjectUpdateUpdate, "body"),
            (Op::MilestoneCreate, "description"),
            (Op::MilestoneUpdate, "description"),
            (Op::InitiativeUpdateCreate, "body"),
            (Op::InitiativeUpdateUpdate, "body"),
        ]
    );
}

/// `written` after a rewrite that edits the write it read with `change`.
fn rewritten<M: Covered>(
    written: &M::Variables,
    change: impl FnOnce(&mut Value),
) -> Result<M::Variables, String> {
    let read = Envelope::new(M::write(written, Some("acme".to_owned())));
    let mut printed = serde_json::to_value(&read).expect("encodes");
    change(&mut printed);
    rewrite::<M>(written, &read, printed.to_string().as_bytes())
}

/// Every field a write can send survives a rewrite, printed back or not.
#[test]
fn a_rewrite_changes_only_the_text() {
    for fill in [Fill::Set, Fill::Clear, Fill::Minimal] {
        let mut written = create(fill);
        written.input.description = Edit::Set("Steps.".to_owned());
        let mut expected = written.clone();
        expected.input.description = Edit::Set("    code\n- item".to_owned());
        let expected = serde_json::to_value(&expected).expect("encodes");
        let text = "\u{feff}    code\n- item\n\n";
        for result in [
            rewritten::<CreateIssue>(&written, |write| {
                write["input"]["description"] = json!(text);
            }),
            rewritten::<CreateIssue>(&written, |write| {
                *write = json!({ "input": { "description": text } });
            }),
        ] {
            let result = result.expect("a changed description");
            assert_eq!(serde_json::to_value(&result).expect("encodes"), expected);
        }
    }
}

/// A hook that reads numbers as floats prints `3` back as `3.0`.
#[test]
fn a_rewrite_may_print_a_number_another_way_but_not_change_it() {
    let mut written = create(Fill::Set);
    written.input.estimate = Edit::Set(3);
    let print = |estimate: Value| {
        rewritten::<CreateIssue>(&written, |write| write["input"]["estimate"] = estimate)
    };
    assert!(print(json!(3.0)).is_ok());
    for changed in [json!(3.5), json!("3"), json!(null)] {
        let Err(error) = print(changed) else {
            panic!("a changed estimate")
        };
        assert!(error.contains("changed `input.estimate`"), "{error}");
    }
}

/// An omitted text is Linear's to fill or keep, and a cleared one is the
/// caller's choice: a rewrite can print them back but not set them.
#[test]
fn a_rewrite_cannot_add_text_the_write_does_not_send() {
    for description in [Edit::Unchanged, Edit::Clear] {
        let mut written = update(Fill::Set);
        written.input.description = description.clone();
        let same = rewritten::<UpdateIssue>(&written, |_| {}).expect("nothing changed");
        assert_eq!(same.input.description, description);
        let Err(error) = rewritten::<UpdateIssue>(&written, |write| {
            write["input"]["description"] = json!("Credit.");
        }) else {
            panic!("nothing to replace")
        };
        assert!(
            error.contains("this issue.update sends no text there"),
            "{error}"
        );
    }
}

/// Blank includes U+FEFF, which Rust doesn't count as whitespace. Text that
/// was already blank, such as the body of a comment with only attachments,
/// can be printed back.
#[test]
fn a_rewrite_cannot_blank_the_text() {
    let mut written = comment(Fill::Minimal);
    for blank in [" \n\t", " \u{feff}", "\u{85}", "\u{feff}\u{2003}"] {
        written.input.body = "Hi".to_owned();
        let Err(error) = rewritten::<AddComment>(&written, |write| {
            write["input"]["body"] = json!(blank);
        }) else {
            panic!("blank")
        };
        assert_eq!(error, "left `input.body` blank", "{blank:?}");
        written.input.body = String::new();
        rewritten::<AddComment>(&written, |_| {}).expect("already empty");
    }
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
