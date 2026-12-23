//! Release lookup by name or version, and the pipeline a release belongs to.

use super::common::IdVariablesFields;
use super::initiative::IDComparator;
use crate::graphql::pagination::PageInfo;
use crate::graphql::schema;

#[derive(cynic::QueryVariables, Clone, Debug)]
pub struct ResolveReleasesVariables {
    pub input: String,
    /// Left out, rather than sent as null, to look in every pipeline.
    #[cynic(skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<ReleasePipelineFilter>,
    pub first: i32,
    pub after: Option<String>,
}

#[derive(cynic::InputObject, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ReleasePipelineFilter")]
pub struct ReleasePipelineFilter {
    pub id: IDComparator,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(
    schema = "linear",
    graphql_type = "Query",
    variables = "ResolveReleasesVariables"
)]
pub struct ResolveReleases {
    #[arguments(filter: { pipeline: $pipeline, or: [{ name: { eqIgnoreCase: $input } }, { version: { eq: $input } }] }, first: $first, after: $after)]
    pub releases: ReleaseConnection,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ReleaseConnection")]
pub struct ReleaseConnection {
    pub nodes: Vec<ReleaseNode>,
    pub page_info: PageInfo,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Release")]
pub struct ReleaseNode {
    pub id: cynic::Id,
    pub name: String,
    pub version: Option<String>,
    pub pipeline: ReleasePipelineName,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "ReleasePipeline")]
pub struct ReleasePipelineName {
    pub id: cynic::Id,
    pub name: String,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Query", variables = "IdVariables")]
pub struct GetReleasePipeline {
    #[arguments(id: $id)]
    pub release: ReleaseWithPipeline,
}

#[derive(cynic::QueryFragment, Clone, Debug)]
#[cynic(schema = "linear", graphql_type = "Release")]
pub struct ReleaseWithPipeline {
    pub pipeline: ReleasePipelineName,
}
