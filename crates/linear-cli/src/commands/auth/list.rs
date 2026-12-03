//! `auth list`: every stored workspace with how it is authenticated and the
//! organization and user its credential belongs to, checked with one request
//! per workspace, all at once. An OAuth login is checked through its own
//! session, so an expired access token is renewed first; the store lock
//! takes the renewals one at a time.
use std::sync::Arc;

use futures_util::future::join_all;

use crate::auth::oauth;
use crate::auth::{CredentialKind, CredentialStore, StoredCredential};
use crate::client::{AuthHeader, ClientAuth, LinearClient, RequestError};
use crate::commands::table::{Cell, Column, Table};
use crate::ctx::Ctx;
use crate::error::{Failure, Result, ResultExt};
use crate::graphql::envelope::graphql_message;
use crate::graphql::operations::user::GetViewerAccount;
use crate::platform::style;

const EMPTY: &str = "No workspaces configured\nRun `linear auth login` to add a workspace\n";

struct Row {
    workspace: String,
    is_default: bool,
    kind: Option<CredentialKind>,
    outcome: Outcome,
}

/// What to do for one workspace.
enum Check {
    Request(Box<LinearClient>),
    /// The credential cannot be used; the reason is shown instead of an
    /// organization.
    Skip(String),
}

enum Outcome {
    Viewer {
        organization: String,
        name: String,
        email: String,
    },
    Failed(String),
}

pub fn run(ctx: &Ctx) -> Result<()> {
    list(ctx).context("Failed to list workspaces")
}

fn list(ctx: &Ctx) -> Result<()> {
    let store = ctx.credentials()?;
    if store.workspaces().is_empty() {
        return ctx.print(EMPTY);
    }
    let clients = clients(ctx, store)?;
    ctx.report_credential_warnings()?;
    let outcomes = ctx.spin(true, join_all(clients.iter().map(check)));
    let rows: Vec<Row> = store
        .workspaces()
        .iter()
        .zip(outcomes)
        .map(|(workspace, outcome)| Row {
            workspace: workspace.clone(),
            is_default: store.default() == Some(workspace.as_str()),
            kind: store.kind(workspace),
            outcome,
        })
        .collect();
    ctx.print(render(rows).render_for(ctx))
}

/// A client per stored workspace, or why its credential cannot be used.
fn clients(ctx: &Ctx, store: &CredentialStore) -> Result<Vec<Check>> {
    let endpoint = ctx.options().endpoint().value();
    let config = ctx.config().network_env.client_config();
    store
        .workspaces()
        .iter()
        .map(|workspace| {
            let (auth, config) = match store.credential(workspace) {
                Some(StoredCredential::ApiKey(secret)) => {
                    let Ok(key) = AuthHeader::api_key(secret.expose()) else {
                        return Ok(Check::Skip("invalid API key".to_owned()));
                    };
                    (ClientAuth::Static(key), config.clone())
                }
                Some(StoredCredential::OAuth(grant)) => {
                    // An endpoint that may not receive OAuth logins is shown
                    // in their rows, like any other credential that cannot
                    // be checked. Anything else that stops building a
                    // session (the HTTP client's configuration, say) stops
                    // every row, and fails the command.
                    let endpoints = match oauth::endpoints(ctx.options().endpoint()) {
                        Ok(endpoints) => endpoints,
                        Err(error) => return Ok(Check::Skip(error.message().to_owned())),
                    };
                    (
                        ClientAuth::OAuth(Arc::new(ctx.oauth_session(workspace, grant)?)),
                        endpoints.client_config(config.clone()),
                    )
                }
                None => return Ok(Check::Skip("missing credentials".to_owned())),
            };
            let client = LinearClient::new(endpoint.clone(), auth, config)?;
            Ok(Check::Request(Box::new(client)))
        })
        .collect()
}

async fn check(check: &Check) -> Outcome {
    let client = match check {
        Check::Request(client) => client,
        Check::Skip(reason) => return Outcome::Failed(reason.clone()),
    };
    match client.query::<GetViewerAccount, _>(()).await {
        Ok(data) => Outcome::Viewer {
            organization: data.viewer.organization.name,
            name: data.viewer.name,
            email: data.viewer.email,
        },
        Err(failure) => Outcome::Failed(failure_cell(&failure)),
    }
}

/// A short cell for a failed check: a credential Linear refused (see
/// [`Failure::Auth`]) is "invalid credentials"; an OAuth login that could not
/// be renewed says why.
fn failure_cell(failure: &RequestError) -> String {
    match failure {
        RequestError::Credentials(error) => error.message().to_owned(),
        failure if failure.failure() == Failure::Auth => "invalid credentials".to_owned(),
        RequestError::GraphQl { errors, .. } => {
            graphql_message(errors).unwrap_or_else(|| failure.to_string())
        }
        RequestError::Http { .. }
        | RequestError::ResponseTooLarge { .. }
        | RequestError::Response(_)
        | RequestError::Timeout { .. }
        | RequestError::Network { .. }
        | RequestError::RequestBody(_)
        | RequestError::OAuthRejected { .. } => failure.to_string(),
    }
}

/// One row per workspace; `*` marks the default.
fn render(rows: Vec<Row>) -> Table {
    let mut table = Table::new([
        Column::fixed(""),
        Column::fixed("WORKSPACE"),
        Column::fixed("AUTH"),
        Column::flexible("ORGANIZATION"),
        Column::flexible("USER"),
    ]);
    for row in rows {
        let marker = Cell::from(if row.is_default { "*" } else { "" });
        let (organization, user) = match row.outcome {
            Outcome::Viewer {
                organization,
                name,
                email,
            } => (
                Cell::from(organization),
                Cell::from(format!("{name} <{email}>")),
            ),
            Outcome::Failed(reason) => (Cell::styled(reason, style::red), Cell::from("")),
        };
        let auth = Cell::from(match row.kind {
            Some(CredentialKind::ApiKey) => "api key",
            Some(CredentialKind::OAuth) => "oauth",
            None => "",
        });
        table.row([marker, Cell::from(row.workspace), auth, organization, user]);
    }
    table
}
