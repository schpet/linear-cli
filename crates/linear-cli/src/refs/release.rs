//! Releases, referenced by UUID, exact name or exact version.
use std::collections::HashSet;

use super::release_pipeline::Pipeline;
use crate::client::LinearClient;
use crate::error::{Error, Result};
use crate::graphql::operations::common::IdVariables;
use crate::graphql::operations::initiative::IDComparator;
use crate::graphql::operations::release::{
    GetReleasePipeline, ReleasePipelineFilter, ResolveReleases, ResolveReleasesVariables,
};
use crate::graphql::pagination::{self, Page};

/// The ID of the release `input` names, among the releases of `pipeline` when
/// one is given: two pipelines may well use the same version. A release that
/// matches by both name and version, or shows up on two pages, counts once.
pub async fn resolve(
    client: &LinearClient,
    input: &str,
    pipeline: Option<&Pipeline>,
) -> Result<String> {
    super::reject_linear_url(input, "a release name, version, or UUID")?;
    if super::is_linear_uuid(input) {
        // Linear's spelling, so one release is never sent twice.
        let id = input.to_ascii_lowercase();
        if let Some(pipeline) = pipeline {
            check_pipeline(client, &id, pipeline).await?;
        }
        return Ok(id);
    }
    let filter = pipeline.map(|pipeline| ReleasePipelineFilter {
        id: IDComparator {
            eq: Some(cynic::Id::new(&pipeline.id)),
        },
    });
    let nodes = pagination::collect(None, |after, first| {
        let variables = ResolveReleasesVariables {
            input: input.to_owned(),
            pipeline: filter.clone(),
            first,
            after,
        };
        async move {
            let data: ResolveReleases = client.query(variables).await?;
            Ok(Page {
                nodes: data.releases.nodes,
                page_info: data.releases.page_info,
            })
        }
    })
    .await?;
    let mut seen = HashSet::new();
    let mut matches: Vec<_> = nodes
        .into_iter()
        .filter(|node| seen.insert(node.id.inner().to_owned()))
        .collect();
    if matches.len() > 1 {
        return Err(super::ambiguous(
            "Release",
            input,
            matches.iter().map(|node| {
                let version = match &node.version {
                    Some(version) => format!(" ({version})"),
                    None => String::new(),
                };
                format!(
                    "{}{version} in {}: {}",
                    node.name,
                    node.pipeline.name,
                    node.id.inner()
                )
            }),
        )
        .with_hint("Pass the release UUID instead."));
    }
    matches
        .pop()
        .map(|node| node.id.into_inner())
        .ok_or_else(|| {
            match pipeline {
                Some(pipeline) => not_in(input, pipeline),
                None => Error::not_found("Release", input),
            }
            .with_hint("Pass a release UUID, exact release name, or exact version.")
        })
}

/// Refuses the release `id` when it belongs to another pipeline.
async fn check_pipeline(client: &LinearClient, id: &str, pipeline: &Pipeline) -> Result<()> {
    let data: GetReleasePipeline = client
        .query(IdVariables { id: id.to_owned() })
        .await
        .map_err(|failure| failure.or_not_found("Release", id))?;
    let actual = data.release.pipeline;
    if actual.id.inner() == pipeline.id {
        return Ok(());
    }
    Err(not_in(id, pipeline).with_hint(format!(
        "That release belongs to the pipeline \"{}\".",
        actual.name
    )))
}

fn not_in(input: &str, pipeline: &Pipeline) -> Error {
    Error::not_found(
        "Release",
        &format!("{input} in the pipeline \"{}\"", pipeline.name),
    )
}
