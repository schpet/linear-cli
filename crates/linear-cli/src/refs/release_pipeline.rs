//! Release pipelines, referenced by UUID, slug ID or name.
use std::collections::HashSet;

use crate::client::LinearClient;
use crate::error::{Error, Result};
use crate::graphql::operations::release_note::{
    ListReleasePipelines, ListReleasePipelinesVariables,
};
use crate::graphql::pagination::{self, Page};

/// A resolved release pipeline.
pub struct Pipeline {
    pub id: String,
    /// Its name, or its ID as given when that is all that is known: a UUID is
    /// not looked up.
    pub name: String,
}

/// The pipeline `input` names. A name matches ignoring case.
/// Linear cannot filter pipelines by slug, and a workspace has few of them,
/// so all are fetched.
pub async fn resolve(client: &LinearClient, input: &str) -> Result<Pipeline> {
    super::reject_linear_url(input, "a release pipeline name, slug, or UUID")?;
    if super::is_linear_uuid(input) {
        // Linear's spelling, so hooks see one ID for one pipeline.
        return Ok(Pipeline {
            id: input.to_ascii_lowercase(),
            name: input.to_owned(),
        });
    }
    let mut pipelines = pagination::collect(None, |after, first| async move {
        let data: ListReleasePipelines = client
            .query(ListReleasePipelinesVariables { first, after })
            .await?;
        Ok(Page {
            nodes: data.release_pipelines.nodes,
            page_info: data.release_pipelines.page_info,
        })
    })
    .await?;
    let mut seen = HashSet::new();
    pipelines.retain(|pipeline| seen.insert(pipeline.id.inner().to_owned()));
    let name = input.to_lowercase();
    let mut matches: Vec<_> = pipelines
        .iter()
        .filter(|pipeline| pipeline.slug_id == input || pipeline.name.to_lowercase() == name)
        .collect();
    if matches.len() > 1 {
        return Err(super::ambiguous(
            "Release pipeline",
            input,
            matches.iter().map(|pipeline| {
                format!(
                    "{} ({}): {}",
                    pipeline.name,
                    pipeline.slug_id,
                    pipeline.id.inner()
                )
            }),
        )
        .with_hint("Pass the pipeline UUID instead."));
    }
    matches
        .pop()
        .map(|pipeline| Pipeline {
            id: pipeline.id.inner().to_owned(),
            name: pipeline.name.clone(),
        })
        .ok_or_else(|| {
            let names: Vec<_> = pipelines
                .iter()
                .map(|pipeline| pipeline.name.as_str())
                .collect();
            Error::not_found("Release pipeline", input).with_hint(if names.is_empty() {
                "This workspace has no release pipelines.".to_owned()
            } else {
                format!("Pass one of: {}.", names.join(", "))
            })
        })
}
