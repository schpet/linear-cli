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
use crate::graphql::scalars::{DateTime, Json, TimelessDate};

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

fn label_update(fill: Fill) -> UpdateIssueLabelVariables {
    use crate::graphql::operations::label::LabelGroupType;
    let set = matches!(fill, Fill::Set);
    UpdateIssueLabelVariables {
        id: "label".to_owned(),
        input: IssueLabelUpdateInput {
            name: set.then(|| "Area".to_owned()),
            color: set.then(|| "#abcdef".to_owned()),
            group_type: set.then_some(LabelGroupType::MultiSelect),
            description: edit(fill, "Product area".to_owned()),
            parent_id: edit(fill, "group".to_owned()),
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

fn attachment_update(fill: Fill) -> UpdateAttachmentVariables {
    UpdateAttachmentVariables {
        id: "attachment".to_owned(),
        input: AttachmentUpdateInput {
            title: "Spec".to_owned(),
            subtitle: edit(fill, "v2".to_owned()),
        },
    }
}

fn notification_update(fill: Fill) -> UpdateNotificationVariables {
    let time = DateTime(date().0.and_time(chrono::NaiveTime::MIN).and_utc());
    UpdateNotificationVariables {
        id: "notification".to_owned(),
        input: NotificationUpdateInput {
            read_at: edit(fill, time),
            snoozed_until_at: edit(fill, time),
        },
    }
}

/// Every field, though a note covers either listed releases or a range.
fn release_note_create(fill: Fill) -> CreateReleaseNoteVariables {
    let s = |value: &str| matches!(fill, Fill::Set).then(|| value.to_owned());
    CreateReleaseNoteVariables {
        input: ReleaseNoteCreateInput {
            pipeline_id: "pipeline".to_owned(),
            title: s("title"),
            content: s("text"),
            release_ids: list(fill),
            range_from_release_id: s("oldest"),
            range_to_release_id: s("newest"),
        },
    }
}

fn release_note_update(fill: Fill) -> UpdateReleaseNoteVariables {
    let s = |value: &str| matches!(fill, Fill::Set).then(|| value.to_owned());
    UpdateReleaseNoteVariables {
        id: "note".to_owned(),
        input: ReleaseNoteUpdateInput {
            title: s("title"),
            content: s("text"),
            release_ids: list(fill),
            range_from_release_id: s("oldest"),
            range_to_release_id: s("newest"),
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
    matches_serialization::<UpdateIssueLabel>("IssueLabelUpdateInput", label_update);
    matches_serialization::<AddComment>("CommentCreateInput", comment);
    matches_serialization::<UpdateAttachment>("AttachmentUpdateInput", attachment_update);
    matches_serialization::<UpdateNotification>("NotificationUpdateInput", notification_update);
    matches_serialization::<CreateReleaseNote>("ReleaseNoteCreateInput", release_note_create);
    matches_serialization::<UpdateReleaseNote>("ReleaseNoteUpdateInput", release_note_update);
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
        let expected = if rewritable(op) {
            "Can be rewritten."
        } else {
            "Check only."
        };
        assert!(description.starts_with(expected), "{op}: {description}");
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

/// What is created or updated can be rewritten. Links, files and removals
/// hold nothing but what they are on.
#[test]
fn creates_and_updates_can_be_rewritten_and_links_only_checked() {
    let check_only = Op::ALL
        .into_iter()
        .filter(|&op| !rewritable(op))
        .filter(|op| op.name().ends_with(".create") || op.name().ends_with(".update"))
        .collect::<Vec<_>>();
    assert_eq!(
        check_only,
        [
            Op::IssueRelationCreate,
            Op::AttachmentCreate,
            Op::InitiativeProjectCreate
        ]
    );
    for op in Op::ALL.into_iter().filter(|&op| rewritable(op)) {
        assert!(
            op.name().ends_with(".create") || op.name().ends_with(".update"),
            "{op}"
        );
    }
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

/// Every field a write can send survives a rewrite, printed back or left out.
#[test]
fn a_rewrite_keeps_every_field_it_does_not_change() {
    fn keeps<M: Covered>(fixture: fn(Fill) -> M::Variables) {
        for fill in [Fill::Set, Fill::Clear, Fill::Minimal] {
            let written = fixture(fill);
            let sent = input::<M>(&written);
            for result in [
                rewritten::<M>(&written, |_| {}),
                rewritten::<M>(&written, |write| *write = json!({ "input": {} })),
            ] {
                let result = result.unwrap_or_else(|error| panic!("{}: {error}", M::OP));
                assert_eq!(input::<M>(&result), sent, "{}", M::OP);
            }
        }
    }
    keeps::<CreateIssue>(create);
    keeps::<UpdateIssue>(update);
    keeps::<UpdateIssueLabel>(label_update);
    keeps::<AddComment>(comment);
    keeps::<UpdateAttachment>(attachment_update);
    keeps::<UpdateNotification>(notification_update);
    keeps::<CreateReleaseNote>(release_note_create);
    keeps::<UpdateReleaseNote>(release_note_update);
}

/// A rewrite changes, adds and removes values, on an update leaving alone,
/// clearing and setting each as the flags of `issue update` do.
#[test]
fn a_rewrite_changes_adds_and_removes_values() {
    let mut written = update(Fill::Minimal);
    written.input.title = Edit::Set("Crash".to_owned());
    let result = rewritten::<UpdateIssue>(&written, |write| {
        write["input"] = json!({
            "title": "editor: crash \n",
            "priority": 2,
            "dueDate": "2026-12-24",
            "estimate": null,
            "labelIds": ["a", "b"],
        });
    })
    .expect("valid fields");
    let mut expected = written.input.clone();
    // Sent as it was printed, whitespace included.
    expected.title = Edit::Set("editor: crash \n".to_owned());
    expected.priority = Edit::Set(2);
    expected.due_date = Edit::Set("2026-12-24".parse::<NaiveDate>().expect("a date").into());
    expected.estimate = Edit::Clear;
    expected.label_ids = Some(vec!["a".to_owned(), "b".to_owned()]);
    assert_eq!(result.input, expected);
    assert_eq!(result.id, written.id);

    let mut written = comment(Fill::Set);
    written.input.parent_id = Some("parent".to_owned());
    let result =
        rewritten::<AddComment>(&written, |write| write["input"]["parentId"] = json!(null))
            .expect("null removes a value");
    assert_eq!(result.input.parent_id, None);
}

/// A null an update can't send is refused, not dropped: the field would keep
/// its value with nothing said.
#[test]
fn a_null_an_update_cannot_send_is_an_error() {
    let Err(error) = rewritten::<UpdateIssue>(&update(Fill::Minimal), |write| {
        write["input"]["labelIds"] = json!(null);
    }) else {
        panic!("labels are replaced, not cleared")
    };
    assert!(
        error.starts_with("printed null for `input.labelIds`, which this update can't clear"),
        "{error}"
    );
}

#[test]
fn a_rewrite_that_prints_an_invalid_input_is_told_which_key() {
    for (key, value, message) in [
        (
            "priorty",
            json!(1),
            "invalid `input.priorty`: unknown field",
        ),
        (
            "priority",
            json!("high"),
            "invalid `input.priority`: invalid type",
        ),
        (
            "dueDate",
            json!("soon"),
            "invalid `input.dueDate`: invalid TimelessDate",
        ),
        (
            "labelIds",
            json!([1]),
            "invalid `input.labelIds`: invalid type",
        ),
        (
            "teamId",
            json!(null),
            "invalid `input.teamId`: invalid type: null",
        ),
    ] {
        let Err(error) = rewritten::<CreateIssue>(&create(Fill::Set), |write| {
            write["input"][key] = value;
        }) else {
            panic!("{key} is invalid")
        };
        assert!(error.contains(message), "{error}");
    }
}

/// What the write is, and what it is on, stay as they are.
#[test]
fn a_rewrite_can_change_nothing_but_the_input() {
    for (key, value) in [
        ("v", json!(2)),
        ("op", json!("issue.create")),
        ("workspace", json!("other")),
        ("id", json!("ENG-2")),
        ("body", json!("x")),
    ] {
        let Err(error) = rewritten::<UpdateIssue>(&update(Fill::Set), |write| {
            write[key] = value;
        }) else {
            panic!("{key} can't change")
        };
        assert_eq!(
            error,
            format!("changed `{key}`; a rewrite can only change `input`")
        );
    }
}

/// A hook that reads numbers as floats prints `3` back as `3.0`.
#[test]
fn a_rewrite_may_print_an_unchanged_number_another_way() {
    let mut written = create(Fill::Set);
    written.input.estimate = Edit::Set(3);
    let result =
        rewritten::<CreateIssue>(&written, |write| write["input"]["estimate"] = json!(3.0))
            .expect("the same number");
    assert_eq!(result.input, written.input);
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
