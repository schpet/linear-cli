//! `auth token`: print the API key or OAuth access token the other commands
//! would use.
use crate::cli::auth::AuthToken;
use crate::ctx::{self, Credential, Ctx};
use crate::error::{Result, ResultExt};

pub fn run(ctx: &Ctx, args: &AuthToken) -> Result<()> {
    token(ctx, args).context("Failed to get API token")
}

fn token(ctx: &Ctx, args: &AuthToken) -> Result<()> {
    let line = match ctx.credential()? {
        Credential::ApiKey { secret, .. } if !args.header => secret.expose().to_owned(),
        Credential::ApiKey { secret, .. } => {
            format!(
                "Authorization: {}",
                ctx::api_key_header(secret)?.value().expose()
            )
        }
        Credential::OAuth { .. } => {
            let client = ctx.client()?;
            // Renewed first when it expires within the session's margin, so
            // the token printed stays valid for a while.
            let header = ctx.block_on(client.authorization())?;
            if args.header {
                format!("Authorization: {}", header.value().expose())
            } else {
                header.secret().expose().to_owned()
            }
        }
    };
    ctx.print(format!("{line}\n"))
}
