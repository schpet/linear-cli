//! Golden pre-write hook envelopes: the JSON a hook reads for each command's
//! flags, pinned through the binary with `--dry-run`. Every field gets a
//! UUID of its own, so a value sent in the wrong field fails, and no
//! preview may send a mutation or upload.
use serde_json::{Value, json};

use crate::support::{Cli, MockLinear};
use crate::team::resolved;

const TEAM: &str = "e0000000-0000-4000-8000-000000000001";
const OTHER_TEAM: &str = "e0000000-0000-4000-8000-000000000002";
const TODO: &str = "e0000000-0000-4000-8000-000000000003";
const IN_PROGRESS: &str = "e0000000-0000-4000-8000-000000000004";
const DONE: &str = "e0000000-0000-4000-8000-000000000005";
const ASSIGNEE: &str = "e0000000-0000-4000-8000-000000000006";
const VIEWER: &str = "e0000000-0000-4000-8000-000000000007";
const DELEGATE: &str = "e0000000-0000-4000-8000-000000000008";
const BUG: &str = "e0000000-0000-4000-8000-000000000009";
const UI: &str = "e0000000-0000-4000-8000-00000000000a";
const PROJECT: &str = "e0000000-0000-4000-8000-00000000000b";
const PARENT_PROJECT: &str = "e0000000-0000-4000-8000-00000000000c";
const MILESTONE: &str = "e0000000-0000-4000-8000-00000000000d";
const ACTIVE_CYCLE: &str = "e0000000-0000-4000-8000-00000000000e";
const NEXT_CYCLE: &str = "e0000000-0000-4000-8000-00000000000f";
const PARENT: &str = "e0000000-0000-4000-8000-000000000010";
const TEMPLATE: &str = "e0000000-0000-4000-8000-000000000011";
const REPLY_TO: &str = "e0000000-0000-4000-8000-000000000012";
const COMMENT: &str = "e0000000-0000-4000-8000-000000000013";
const ISSUE: &str = "e0000000-0000-4000-8000-000000000014";
const PROJECT_TARGET: &str = "e0000000-0000-4000-8000-000000000015";
const INITIATIVE: &str = "e0000000-0000-4000-8000-000000000016";
const DOCUMENT: &str = "e0000000-0000-4000-8000-000000000017";
const DOCUMENT_CONTENT: &str = "e0000000-0000-4000-8000-000000000018";

/// The envelope `args` prints with `--dry-run`, which proposes one write,
/// checking that nothing was sent or uploaded.
#[track_caller]
fn preview(api: &MockLinear, cli: &Cli, args: &[&str]) -> Value {
    let mut envelopes = previews(api, cli, args);
    assert_eq!(envelopes.len(), 1, "{envelopes:#?}");
    envelopes.remove(0)
}

/// Every envelope `args` prints with `--dry-run`, in order, checking that
/// nothing was sent or uploaded.
#[track_caller]
fn previews(api: &MockLinear, cli: &Cli, args: &[&str]) -> Vec<Value> {
    let mut args = args.to_vec();
    args.push("--dry-run");
    let run = cli.run(&args);
    run.success();
    for request in api.requests() {
        assert_ne!(request.method, "PUT", "{run}");
        assert!(
            !request.query.trim_start().starts_with("mutation"),
            "{:?} sent a mutation\n{run}",
            request.operation
        );
    }
    serde_json::Deserializer::from_str(&run.stdout)
        .into_iter::<Value>()
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_else(|error| panic!("{error}\n{run}"))
}

fn create(input: Value) -> Value {
    json!({ "v": 1, "op": "issue.create", "workspace": null, "input": input })
}

fn update(id: &str, input: Value) -> Value {
    json!({ "v": 1, "op": "issue.update", "workspace": null, "id": id, "input": input })
}

fn comment(input: Value) -> Value {
    json!({ "v": 1, "op": "comment.create", "workspace": null, "input": input })
}

fn states() -> Value {
    json!({ "team": { "states": { "nodes": [
        { "id": TODO, "name": "Todo", "type": "unstarted", "position": 1 },
        { "id": IN_PROGRESS, "name": "In Progress", "type": "started", "position": 2 },
        { "id": DONE, "name": "Done", "type": "completed", "position": 3 }
    ], "pageInfo": { "hasNextPage": false, "endCursor": null } } } })
}

fn ada() -> Value {
    json!({ "users": { "nodes": [{
        "id": ASSIGNEE, "email": "ada@example.com", "displayName": "ada", "name": "Ada Lovelace"
    }] } })
}

fn agents() -> Value {
    json!({ "users": {
        "nodes": [{
            "id": DELEGATE, "name": "Linear", "displayName": "linear",
            "email": "linear@agents.linear.app", "isMe": false
        }],
        "pageInfo": { "hasNextPage": false, "endCursor": null }
    } })
}

/// The two labels, answered by name since they are looked up at once.
fn labels(api: &MockLinear, team: &str) {
    for (id, name) in [(BUG, "Bug"), (UI, "UI")] {
        api.on_variables(
            "GetIssueLabelIdByNameForTeam",
            json!({ "name": name, "teamKey": team }),
            json!({ "issueLabels": { "nodes": [{ "id": id, "name": name }] } }),
        );
    }
}

fn cycles() -> Value {
    json!({ "team": {
        "key": "ENG", "cyclesEnabled": true,
        "cycles": {
            "nodes": [{
                "id": NEXT_CYCLE, "number": 6, "name": "Next", "startsAt": "2999-01-01T00:00:00.000Z",
                "isNext": true, "isPrevious": false
            }],
            "pageInfo": { "hasNextPage": false, "endCursor": null }
        },
        "activeCycle": { "id": ACTIVE_CYCLE, "number": 5, "name": "Current" }
    } })
}

fn project_lookup(api: &MockLinear) {
    api.on(
        "GetProjectIdByName",
        json!({ "projects": { "nodes": [{ "id": PROJECT }] } }),
    )
    .on(
        "GetProjectMilestonesForLookup",
        json!({ "project": { "projectMilestones": { "nodes": [{ "id": MILESTONE, "name": "Beta" }] } } }),
    );
}

fn parent(api: &MockLinear) {
    api.on("GetIssueId", json!({ "issue": { "id": PARENT } })).on(
        "GetParentIssueData",
        json!({ "issue": { "title": "Parent", "identifier": "ENG-9", "project": { "id": PARENT_PROJECT } } }),
    );
}

#[test]
fn issue_create_with_every_field() {
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved(TEAM, "ENG", "Engineering"))
        .on("GetWorkflowStates", states())
        .on("LookupUser", ada())
        .on("ListAgentUsers", agents())
        .on("GetTeamCyclesForLookup", cycles());
    labels(&api, "ENG");
    project_lookup(&api);
    parent(&api);
    let cli = Cli::for_api(&api);
    let envelope = preview(
        &api,
        &cli,
        &[
            "issue",
            "create",
            "--no-interactive",
            "--no-use-default-template",
            "-t",
            "Fix the login",
            "--team",
            "eng",
            "-a",
            "ada",
            "--delegate",
            "linear",
            "-l",
            "UI",
            "-l",
            "Bug",
            "--project",
            "Roadmap",
            "--milestone",
            "Beta",
            "--cycle",
            "active",
            "-s",
            "started",
            "-p",
            "2",
            "--estimate",
            "0",
            "--due-date",
            "2026-01-31",
            "--parent",
            "ENG-9",
            "-d",
            "Steps to reproduce",
        ],
    );
    assert_eq!(
        envelope,
        create(json!({
            "title": "Fix the login",
            "assigneeId": ASSIGNEE,
            "delegateId": DELEGATE,
            "dueDate": "2026-01-31",
            "parentId": PARENT,
            "priority": 2,
            "estimate": 0,
            "labelIds": [UI, BUG],
            "teamId": TEAM,
            "projectId": PROJECT,
            "projectMilestoneId": MILESTONE,
            "cycleId": ACTIVE_CYCLE,
            "stateId": IN_PROGRESS,
            "useDefaultTemplate": false,
            "description": "Steps to reproduce",
        }))
    );
}

/// The fewest flags, which still send an empty label list, and a parent
/// whose project the issue inherits.
#[test]
fn issue_create_minimal_and_with_an_inherited_project() {
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved(TEAM, "ENG", "Engineering"));
    let cli = Cli::for_api(&api).env("LINEAR_TEAM_ID", "ENG");
    assert_eq!(
        preview(
            &api,
            &cli,
            &["issue", "create", "--no-interactive", "-t", "Plain"]
        ),
        create(
            json!({ "title": "Plain", "labelIds": [], "teamId": TEAM, "useDefaultTemplate": true })
        )
    );

    api.on("ResolveTeam", resolved(TEAM, "ENG", "Engineering"));
    parent(&api);
    assert_eq!(
        preview(
            &api,
            &cli,
            &[
                "issue",
                "create",
                "--no-interactive",
                "-t",
                "Child",
                "--parent",
                "ENG-9"
            ],
        ),
        create(json!({
            "title": "Child", "parentId": PARENT, "labelIds": [], "teamId": TEAM,
            "projectId": PARENT_PROJECT, "useDefaultTemplate": true
        }))
    );
}

/// A named template replaces the default one; --start assigns you and
/// takes the first started status.
#[test]
fn issue_create_from_a_template_and_started() {
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved(TEAM, "ENG", "Engineering"))
        .on(
            "GetTemplates",
            json!({ "templates": [{
                "id": TEMPLATE, "name": "Bug report", "description": null, "type": "issue",
                "icon": null, "color": null, "hasFormFields": false, "lastAppliedAt": null,
                "sortOrder": 0, "createdAt": "2025-01-01T00:00:00.000Z",
                "updatedAt": "2025-01-01T00:00:00.000Z", "team": null, "inheritedFrom": null,
                "creator": null, "templateData": "{}"
            }] }),
        );
    let cli = Cli::for_api(&api)
        .env("LINEAR_TEAM_ID", "ENG")
        .env("LINEAR_ISSUE_CREATE_ASSIGN_SELF", "never");
    assert_eq!(
        preview(
            &api,
            &cli,
            &[
                "issue",
                "create",
                "--no-interactive",
                "--template",
                "Bug report"
            ],
        ),
        create(json!({ "labelIds": [], "teamId": TEAM, "templateId": TEMPLATE }))
    );

    api.on("ResolveTeam", resolved(TEAM, "ENG", "Engineering"))
        .on("GetWorkflowStates", states())
        .on("GetViewerId", json!({ "viewer": { "id": VIEWER } }));
    assert_eq!(
        preview(
            &api,
            &cli,
            &["issue", "create", "--no-interactive", "-t", "Go", "--start"],
        ),
        create(json!({
            "title": "Go", "assigneeId": VIEWER, "labelIds": [], "teamId": TEAM,
            "stateId": IN_PROGRESS, "useDefaultTemplate": true
        }))
    );
}

/// The description, from a file or stdin, as the issue would get it.
#[test]
fn issue_create_reads_the_description_from_a_file_or_stdin() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api)
        .env("LINEAR_TEAM_ID", "ENG")
        .file("cwd/body.md", "# Heading\n\nBody text\n");
    api.on("ResolveTeam", resolved(TEAM, "ENG", "Engineering"));
    assert_eq!(
        preview(
            &api,
            &cli,
            &[
                "issue",
                "create",
                "--no-interactive",
                "-t",
                "File",
                "--description-file",
                "body.md"
            ],
        ),
        create(json!({
            "title": "File", "labelIds": [], "teamId": TEAM, "useDefaultTemplate": true,
            "description": "# Heading\n\nBody text"
        }))
    );
    api.on("ResolveTeam", resolved(TEAM, "ENG", "Engineering"));
    let cli = cli.stdin(b"Piped description\n");
    assert_eq!(
        preview(
            &api,
            &cli,
            &[
                "issue",
                "create",
                "--no-interactive",
                "-t",
                "Piped",
                "--description-file",
                "-"
            ],
        ),
        create(json!({
            "title": "Piped", "labelIds": [], "teamId": TEAM, "useDefaultTemplate": true,
            "description": "Piped description"
        }))
    );
}

/// The `-i` wizard previews the issue it would create, after its question.
/// Its project question answered with none is an explicit null.
#[test]
fn issue_create_wizard() {
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved(TEAM, "ENG", "Engineering"))
        .on("GetWorkflowStates", states())
        .on(
            "GetIssueLabels",
            json!({ "issueLabels": {
                "nodes": [], "pageInfo": { "hasNextPage": false, "endCursor": null }
            } }),
        );
    let run = Cli::for_api(&api)
        .stub_bin("git", "exit 1")
        .stub_bin("jj", "exit 1")
        .env("LINEAR_TEAM_ID", "ENG")
        .env("LINEAR_ISSUE_CREATE_ASSIGN_SELF", "never")
        .run_tty(
            &["issue", "create", "-i", "--dry-run"],
            &[
                ("Title:", "Fix it\r"),
                ("Description (optional", "It broke\r"),
                ("What next?", "\r"),
                ("Start this issue now", "\r"),
            ],
        );
    // A dry run sends nothing, so it asks for no confirmation.
    run.success();
    assert!(!run.stdout.contains("Create issue \"Fix it\""), "{run}");
    let (_, json) = run
        .stdout
        .split_once("\n{")
        .expect("the envelope follows the prompts");
    let envelope: Value = serde_json::from_str(&format!("{{{json}")).expect("envelope");
    assert_eq!(
        envelope,
        create(json!({
            "title": "Fix it", "labelIds": [], "teamId": TEAM, "projectId": null, "stateId": TODO,
            "useDefaultTemplate": true, "description": "It broke"
        }))
    );
    assert!(!api.operations().contains(&"CreateIssue".to_owned()));
}

#[test]
fn issue_update_with_every_field() {
    let api = MockLinear::start();
    api.on("ResolveTeam", resolved(OTHER_TEAM, "APP", "Apps"))
        .on("GetWorkflowStates", states())
        .on("LookupUser", ada())
        .on("ListAgentUsers", agents())
        .on("GetTeamCyclesForLookup", cycles());
    labels(&api, "APP");
    project_lookup(&api);
    api.on("GetIssueId", json!({ "issue": { "id": PARENT } }));
    let cli = Cli::for_api(&api);
    let envelope = preview(
        &api,
        &cli,
        &[
            "issue",
            "update",
            "https://linear.app/acme/issue/eng-1/old-title",
            "--team",
            "APP",
            "-s",
            "Done",
            "-a",
            "ada",
            "--delegate",
            "linear",
            "-l",
            "Bug",
            "-l",
            "UI",
            "--project",
            "Roadmap",
            "--milestone",
            "Beta",
            "--cycle",
            "next",
            "--parent",
            "ENG-9",
            "--due-date",
            "2026-02-01",
            "--estimate",
            "5",
            "-p",
            "Urgent",
            "-t",
            "Renamed",
            "-d",
            "New body",
        ],
    );
    assert_eq!(
        envelope,
        update(
            "ENG-1",
            json!({
                "title": "Renamed",
                "assigneeId": ASSIGNEE,
                "delegateId": DELEGATE,
                "dueDate": "2026-02-01",
                "parentId": PARENT,
                "priority": 1,
                "estimate": 5,
                "labelIds": [BUG, UI],
                "teamId": OTHER_TEAM,
                "projectId": PROJECT,
                "projectMilestoneId": MILESTONE,
                "cycleId": NEXT_CYCLE,
                "stateId": DONE,
                "description": "New body",
            })
        )
    );
}

/// Each clear flag is a null, and nothing else is in the input.
#[test]
fn issue_update_clears_fields_with_nulls() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    assert_eq!(
        preview(
            &api,
            &cli,
            &[
                "issue",
                "update",
                "ENG-1",
                "--unassign",
                "--clear-delegate",
                "--clear-due-date",
                "--clear-parent",
                "--clear-estimate",
                "--clear-project",
                "--clear-milestone",
                "--clear-cycle",
            ],
        ),
        update(
            "ENG-1",
            json!({
                "assigneeId": null, "delegateId": null, "dueDate": null, "parentId": null,
                "estimate": null, "projectId": null, "projectMilestoneId": null, "cycleId": null,
            })
        )
    );
}

/// --label replaces the labels; --add-label and --remove-label change them.
#[test]
fn issue_update_replaces_or_changes_labels() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    api.on("ResolveTeam", resolved(TEAM, "ENG", "Engineering"));
    labels(&api, "ENG");
    assert_eq!(
        preview(
            &api,
            &cli,
            &["issue", "update", "ENG-1", "-l", "Bug", "-l", "UI"]
        ),
        update("ENG-1", json!({ "labelIds": [BUG, UI] }))
    );
    api.on("ResolveTeam", resolved(TEAM, "ENG", "Engineering"));
    labels(&api, "ENG");
    assert_eq!(
        preview(
            &api,
            &cli,
            &[
                "issue",
                "update",
                "ENG-1",
                "--add-label",
                "Bug",
                "--remove-label",
                "UI"
            ],
        ),
        update(
            "ENG-1",
            json!({ "addedLabelIds": [BUG], "removedLabelIds": [UI] })
        )
    );
}

/// An issue comment named by a lowercase URL, its body from a file, as a
/// reply with a chosen ID.
#[test]
fn issue_comment_reply_with_an_id() {
    let api = MockLinear::start();
    api.on("GetIssueId", json!({ "issue": { "id": ISSUE } }))
        .on(
            "GetReplyParent",
            json!({ "comment": {
                "parentId": null, "issueId": ISSUE, "projectId": null,
                "initiativeId": null, "documentContentId": null
            } }),
        );
    let cli = Cli::for_api(&api).file("cwd/body.md", "From a file\n");
    assert_eq!(
        preview(
            &api,
            &cli,
            &[
                "issue",
                "comment",
                "add",
                "https://linear.app/acme/issue/eng-1/some-title",
                "--body-file",
                "body.md",
                "--reply-to",
                REPLY_TO,
                "--id",
                COMMENT,
            ],
        ),
        comment(json!({
            "body": "From a file", "parentId": REPLY_TO, "id": COMMENT, "issueId": "ENG-1"
        }))
    );
}

/// Project, initiative and document comments, the document's by its
/// content's UUID.
#[test]
fn project_initiative_and_document_comments() {
    let api = MockLinear::start();
    let cli = Cli::for_api(&api);
    assert_eq!(
        preview(
            &api,
            &cli,
            &[
                "project",
                "comment",
                "add",
                PROJECT_TARGET,
                "--body",
                "On the project"
            ],
        ),
        comment(json!({ "body": "On the project", "projectId": PROJECT_TARGET }))
    );
    assert_eq!(
        preview(
            &api,
            &cli,
            &[
                "initiative",
                "comment",
                "add",
                INITIATIVE,
                "--body",
                "On the initiative"
            ],
        ),
        comment(json!({ "body": "On the initiative", "initiativeId": INITIATIVE }))
    );
    api.on(
        "GetDocumentCommentTarget",
        json!({ "document": {
            "id": DOCUMENT, "title": "Design notes", "documentContentId": DOCUMENT_CONTENT
        } }),
    );
    assert_eq!(
        preview(
            &api,
            &cli,
            &[
                "document",
                "comment",
                "add",
                DOCUMENT,
                "--body",
                "On the document"
            ],
        ),
        comment(json!({ "body": "On the document", "documentContentId": DOCUMENT_CONTENT }))
    );
}

/// An issue comment with files previews each upload, then only its text:
/// the links are added once it is approved. `issue attach --comment`
/// previews the upload, the comment as any comment, then the attachment
/// carrying it. A named workspace credential is the envelope's `workspace`.
#[test]
fn comment_text_with_attachments_and_a_named_workspace() {
    let api = MockLinear::start();
    let cli = Cli::new()
        .endpoint(&api)
        .credentials("default = \"acme\"\nacme = \"key-acme\"\n")
        .file("cwd/shot.png", "png-bytes");
    let file = json!({ "filename": "shot.png", "contentType": "image/png", "size": 9,
                       "makePublic": false });
    let upload = json!({ "v": 1, "op": "file.upload", "workspace": "acme", "input": file });
    let envelopes = previews(
        &api,
        &cli,
        &[
            "issue", "comment", "add", "ENG-1", "--body", "See", "--attach", "shot.png",
        ],
    );
    assert_eq!(
        envelopes,
        [
            upload.clone(),
            json!({ "v": 1, "op": "comment.create", "workspace": "acme",
                    "input": { "body": "See", "issueId": "ENG-1" } })
        ]
    );
    api.on("GetIssueId", json!({ "issue": { "id": ISSUE } }));
    let envelopes = previews(
        &api,
        &cli,
        &[
            "issue",
            "attach",
            "ENG-1",
            "shot.png",
            "--comment",
            "Screenshot attached",
        ],
    );
    assert_eq!(
        envelopes,
        [
            upload,
            json!({ "v": 1, "op": "comment.create", "workspace": "acme",
                    "input": { "body": "Screenshot attached", "issueId": "ENG-1" } }),
            json!({ "v": 1, "op": "attachment.create", "workspace": "acme",
                    "input": { "issueId": ISSUE, "title": "shot.png", "urlFromUpload": file,
                               "commentBody": "Screenshot attached" } }),
        ]
    );
}
