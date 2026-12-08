use super::*;
use crate::auth::ApiKeyInput;
use crate::refs::WorkspaceScope;

#[test]
fn display_workspace_comes_from_each_issue_url() {
    for workspace in ["workspace-one", "workspace-two"] {
        let url = format!("https://linear.app/{workspace}/issue/DEMO-42/example");
        let issue = IssueReference::new("DEMO-42", Some(&url));
        assert_eq!(issue.workspace_url_key.as_deref(), Some(workspace));
        assert_eq!(issue.url, Some(url.as_str()));
    }
    assert!(
        IssueReference::new("DEMO-42", None)
            .workspace_url_key
            .is_none()
    );
}

#[test]
fn identifiers_numbers_and_urls_become_references() {
    let key = ApiKeyInput::Absent;
    let scope = WorkspaceScope::new(Some("acme"), key.clone());
    for (input, team, expected) in [
        ("", Some("ENG"), None),
        ("eng-7", None, Some("ENG-7")),
        ("0", Some("ENG"), None),
        ("01", Some("ENG"), None),
        ("1", Some("eng"), Some("ENG-1")),
        (
            "99999999999999999999999999999",
            Some("eng"),
            Some("ENG-99999999999999999999999999999"),
        ),
        ("7", Some("bad_team"), None),
        (
            "https://linear.app/acme/issue/eng-7/title#comment-abcdef12",
            None,
            Some("ENG-7"),
        ),
    ] {
        assert_eq!(
            prepare_issue_reference(input, team, &scope)
                .expect("reference")
                .as_deref(),
            expected,
            "{input:?}"
        );
    }
    let error = prepare_issue_reference("7", None, &scope).expect_err("missing team");
    assert_eq!(error.message(), "Issue number 7 needs a team");
    let error = prepare_issue_reference("https://linear.app/foreign/issue/ENG-7", None, &scope)
        .expect_err("foreign URL");
    assert!(error.message().contains("this is the \"acme\" workspace"));
    let error = prepare_issue_reference("https://linear.app/foreign/team/eng", None, &scope)
        .expect_err("workspace before kind");
    assert!(error.message().contains("this is the \"acme\" workspace"));
}

#[test]
fn related_issues_link_into_the_same_workspace() {
    let issue = IssueReference::new(
        "DEMO-42",
        Some("https://linear.app/acme/issue/DEMO-42/example"),
    );
    assert_eq!(
        issue.related_url("demo-7").as_deref(),
        Some("https://linear.app/acme/issue/DEMO-7")
    );
    for identifier in ["DEMO", "DEMO-0", "DEMO-7/../x", "DE MO-7", ""] {
        assert_eq!(issue.related_url(identifier), None, "{identifier}");
    }
    assert_eq!(
        IssueReference::new("DEMO-42", None).related_url("DEMO-7"),
        None
    );
    let encoded = IssueReference::new(
        "DEMO-42",
        Some("https://linear.app/ac%2Fme/issue/DEMO-42/example"),
    );
    assert_eq!(encoded.related_url("DEMO-7"), None);
}
