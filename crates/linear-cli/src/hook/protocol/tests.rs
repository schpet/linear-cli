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
use crate::graphql::operations::status_update::{
    InitiativeEditInput, InitiativeEditVariables, ProjectEditInput, ProjectEditVariables,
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
        match rewrite(op) {
            Some(output) => assert!(
                description.contains(&format!("`#/$defs/{}`", output.name)),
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
    for output in Op::ALL.into_iter().filter_map(rewrite) {
        defs.shift_remove(output.name)
            .unwrap_or_else(|| panic!("{} is defined", output.name));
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
    let rewritable = outputs
        .iter()
        .filter_map(|(op, name)| name.map(|name| (*op, name)))
        .collect::<Vec<_>>();
    assert_eq!(
        rewritable,
        [
            (Op::IssueCreate, "IssueCreateRewrite"),
            (Op::IssueUpdate, "IssueUpdateRewrite"),
            (Op::CommentCreate, "CommentRewrite"),
            (Op::CommentUpdate, "CommentUpdateRewrite"),
            (Op::DocumentCreate, "DocumentCreateRewrite"),
            (Op::DocumentUpdate, "DocumentUpdateRewrite"),
            (Op::ProjectCreate, "ProjectCreateRewrite"),
            (Op::ProjectUpdate, "ProjectUpdateRewrite"),
            (Op::ProjectUpdateCreate, "ProjectUpdateCreateRewrite"),
            (Op::ProjectUpdateUpdate, "ProjectUpdateUpdateRewrite"),
            (Op::MilestoneCreate, "MilestoneCreateRewrite"),
            (Op::MilestoneUpdate, "MilestoneUpdateRewrite"),
            (Op::InitiativeUpdateCreate, "InitiativeUpdateCreateRewrite"),
            (Op::InitiativeUpdateUpdate, "InitiativeUpdateUpdateRewrite"),
        ]
    );
    for (op, name) in &outputs {
        assert_eq!(name.is_some(), op.rewritable(), "{op}");
    }
    let field = |name: &str| match name {
        "IssueCreateRewrite"
        | "IssueUpdateRewrite"
        | "MilestoneCreateRewrite"
        | "MilestoneUpdateRewrite" => "description",
        "DocumentCreateRewrite"
        | "DocumentUpdateRewrite"
        | "ProjectCreateRewrite"
        | "ProjectUpdateRewrite" => "content",
        _ => "body",
    };
    // The two published in 4.2.0-alpha.2 keep their wording.
    let blank = |name: &str| match name {
        "CommentRewrite" => "a comment",
        "IssueCreateRewrite" => "a description",
        _ => "it",
    };
    for (_, name) in rewritable {
        let (field, blank) = (field(name), blank(name));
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
        assert_eq!(error, "left `description` blank", "{blank:?}");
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

/// An update sends text only when it changes it, so a rewrite of an update
/// that leaves the text alone, or clears it, has nothing to replace.
#[test]
fn an_update_rewrite_replaces_only_text_the_update_sends() {
    let mut written = update(Fill::Minimal);
    written.input.description = Edit::Set("Steps.".to_owned());
    let rewritten = IssueUpdateRewrite {
        description: "Steps.\n\n_Credit._\n".to_owned(),
    }
    .apply(&written)
    .expect("replaces a description the update sets");
    assert_eq!(
        rewritten.input.description,
        Edit::Set("Steps.\n\n_Credit._".to_owned())
    );
    assert_eq!(rewritten.input.title, Edit::Unchanged);

    for description in [Edit::Unchanged, Edit::Clear] {
        let mut written = update(Fill::Set);
        written.input.description = description;
        let error = IssueUpdateRewrite {
            description: "Credit.".to_owned(),
        }
        .apply(&written)
        .expect_err("nothing to replace");
        assert_eq!(
            error,
            "printed `description`, but this issue.update sends none; print nothing when `input.description` is absent"
        );
    }
}

/// A status update edit that changes only its health sends no body, so a
/// rewrite cannot add one.
#[test]
fn a_status_update_rewrite_cannot_add_a_body_to_a_health_edit() {
    let health_only = ProjectEditVariables {
        id: "update".to_owned(),
        input: ProjectEditInput {
            body: None,
            health: Some(crate::graphql::operations::status_update::ProjectHealthInput::AtRisk),
        },
    };
    let error = ProjectUpdateUpdateRewrite {
        body: "Credit.".to_owned(),
    }
    .apply(&health_only)
    .expect_err("no body to replace");
    assert!(
        error.contains("project-update.update sends none"),
        "{error}"
    );

    let with_body = InitiativeEditVariables {
        id: "update".to_owned(),
        input: InitiativeEditInput {
            body: Some("On track.".to_owned()),
            health: None,
        },
    };
    let rewritten = InitiativeUpdateUpdateRewrite {
        body: "On track.\n\n_Credit._".to_owned(),
    }
    .apply(&with_body)
    .expect("replaces the body");
    assert_eq!(
        rewritten.input.body.as_deref(),
        Some("On track.\n\n_Credit._")
    );
    assert!(rewritten.input.health.is_none());
}
