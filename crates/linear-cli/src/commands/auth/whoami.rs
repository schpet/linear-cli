//! `auth whoami`: the authenticated user and their workspace.
use crate::auth::CredentialKind;
use crate::ctx::Ctx;
use crate::error::{Result, ResultExt};
use crate::graphql::operations::user::AuthStatus;

pub fn run(ctx: &Ctx) -> Result<()> {
    whoami(ctx).context("Failed to get user info")
}

fn whoami(ctx: &Ctx) -> Result<()> {
    let kind = ctx.credential()?.kind();
    let client = ctx.client()?;
    let status: AuthStatus = ctx.spin(true, client.query(()))?;
    ctx.print(render(&status, kind))
}

fn render(status: &AuthStatus, kind: CredentialKind) -> String {
    let viewer = &status.viewer;
    let organization = &viewer.organization;
    let mut output = format!(
        "Workspace: {}\n  Slug: {}\n  URL: https://linear.app/{}\nUser: {}\n",
        organization.name, organization.url_key, organization.url_key, viewer.name
    );
    if viewer.display_name != viewer.name {
        output.push_str(&format!("  Display name: {}\n", viewer.display_name));
    }
    output.push_str(&format!("  Email: {}\n", viewer.email));
    if viewer.admin {
        output.push_str("  Role: admin\n");
    } else if viewer.guest {
        output.push_str("  Role: guest\n");
    }
    output.push_str(match kind {
        CredentialKind::ApiKey => "Auth: API key\n",
        CredentialKind::OAuth => "Auth: OAuth\n",
    });
    output
}
