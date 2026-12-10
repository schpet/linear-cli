//! Helpers shared by the document commands.
use std::path::Path;

use crate::cli::values::TextSource;
use crate::client::{LinearClient, RequestError};
use crate::commands::text_input;
use crate::ctx::Ctx;
use crate::error::{Error, Result};
use crate::graphql::operations::common::IdVariables;
use crate::graphql::operations::document::{
    DocumentDetails, DocumentUpdateInput, GetDocumentForDelete,
};

use super::target::{self, Kind, PreparedTarget};

/// The document's slug ID or UUID from a document argument, which may be a URL.
pub fn reference(ctx: &Ctx, input: &str) -> Result<String> {
    crate::refs::document::parse(input, &ctx.scope()?)
}

/// The document `id` (a slug ID or UUID) names, if it exists.
pub async fn details(client: &LinearClient, id: &str) -> Result<Option<DocumentDetails>> {
    let data: GetDocumentForDelete = client
        .query(IdVariables { id: id.to_owned() })
        .await
        .map_err(|failure| not_found(failure, id))?;
    Ok(data.document)
}

/// The UUID of the document `id` names: a write's envelope names the
/// document by UUID, whatever reference the user gave. A UUID is taken
/// as it is, in Linear's lowercase spelling.
pub async fn uuid(client: &LinearClient, id: &str, original: &str) -> Result<String> {
    if crate::refs::is_linear_uuid(id) {
        return Ok(id.to_ascii_lowercase());
    }
    details(client, id)
        .await?
        .map(|document| document.id.into_inner())
        .ok_or_else(|| Error::not_found("Document", original))
}

/// `document(id:)` is non-null, so Linear reports a missing document as a
/// GraphQL error.
pub fn not_found(failure: RequestError, original: &str) -> Error {
    failure.or_not_found("Document", original)
}

/// Looks up the target and sets its ID in the field for its kind.
pub async fn attach(
    client: &LinearClient,
    input: &mut DocumentUpdateInput,
    target: Option<&PreparedTarget>,
) -> Result<()> {
    let Some(target) = target else {
        return Ok(());
    };
    let (kind, id) = target::resolve(target, client).await?;
    set_target(input, kind, id);
    Ok(())
}

/// Sets the attachment's ID in the field for its kind.
pub fn set_target(input: &mut DocumentUpdateInput, kind: Kind, id: String) {
    let field = match kind {
        Kind::Project => &mut input.project_id,
        Kind::Issue => &mut input.issue_id,
        Kind::Initiative => &mut input.initiative_id,
        Kind::Team => &mut input.team_id,
        Kind::Cycle => &mut input.cycle_id,
        Kind::Release => &mut input.release_id,
    };
    *field = Some(id);
}

pub fn read_file(path: &Path) -> Result<Option<String>> {
    read_source(&TextSource::File(path.to_owned()))
}

pub fn read_source(source: &TextSource) -> Result<Option<String>> {
    text_input::read_source(source).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Error::new(format!("File not found: {source}"))
        } else {
            Error::new(format!("Failed to read {source}: {error}")).with_source(error)
        }
    })
}
