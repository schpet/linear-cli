//! The Linear API client: GraphQL operations plus the other HTTP requests the
//! CLI makes with the same connection settings (the raw `api` command, signed
//! uploads and Markdown image or attachment downloads, in [`http`]).
//!
//! Each [`LinearClient`] owns one `reqwest` client. Proxies come from the
//! standard `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY`/`NO_PROXY` variables, which
//! reqwest reads itself. Certificates are verified against the operating
//! system's roots and the bundled Mozilla roots, plus any bundle named in
//! [`ClientConfig`].
//!
//! GraphQL responses are captured whole (status, headers, body up to a cap)
//! and then classified: GraphQL `errors` win over the HTTP status, and a
//! non-2xx body without GraphQL errors is an HTTP failure that keeps its bytes.
//!
//! Secrets: every stored `reqwest::Error` has its URL stripped, and failures
//! only print the endpoint's scheme/host/port, never its path or query.
//! `AuthHeader` redacts itself in `Debug` and `Display`, and the key or token
//! in use is redacted from retained response bodies.
//!
//! Authentication: a client sends either a fixed header (an API key) or the
//! header of an [`OAuthSession`], asked for right before each send so that an
//! access token about to expire is renewed first.

mod config;
mod error;
mod http;

use crate::hook::{Covered, Prepared};
use std::sync::Arc;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use serde::Serialize;
use serde::de::DeserializeOwned;

use cynic::Operation;

use crate::auth::oauth::session::OAuthSession;
use crate::error::Error;
use crate::graphql::envelope::{GraphQlRequest, ResponseError, parse_response};

pub use config::{AuthHeader, ClientBuildError, ClientConfig, Deadline, EndpointUrl, ResponseCap};
pub use error::{HttpBodyShape, RawHttpResponse, RequestError, classify_failure};

use config::build_client;
use error::redact;
// The OAuth token client (`auth::oauth::token`) shares the connection
// settings and the bounded body reader.
pub(crate) use config::build_token_client;
pub(crate) use error::SanitizedReqwestError;
pub(crate) use http::{ExchangeFailure, classify_network, collect};

/// `Content-Type` sent on every GraphQL POST.
pub const CONTENT_TYPE_VALUE: &str = "application/json";

/// Classifies a captured response for a typed operation.
///
/// GraphQL errors take precedence at any status; other non-2xx responses are
/// HTTP failures. A body that is not JSON at all is reported with its status
/// and content type rather than as a parser error.
pub fn classify_typed<T: DeserializeOwned>(response: RawHttpResponse) -> Result<T, RequestError> {
    let parsed = match parse_response::<T>(&response.body) {
        Err(ResponseError::MalformedJson(source)) if !declares_json(&response.headers) => {
            Err(ResponseError::NotJson {
                status: response.status,
                content_type: content_type(&response.headers),
                source,
            })
        }
        other => other,
    };
    match (parsed, response.status.is_success()) {
        (Ok(data), true) => Ok(data),
        (Ok(_), false) => Err(RequestError::Http {
            response: Box::new(response),
            body: HttpBodyShape::Data,
        }),
        (
            Err(ResponseError::GraphQl {
                errors,
                partial_data,
            }),
            _,
        ) => Err(RequestError::GraphQl {
            status: response.status,
            headers: response.headers,
            errors,
            partial_data,
        }),
        (Err(error), true) => Err(RequestError::Response(error)),
        (Err(error), false) => Err(RequestError::Http {
            response: Box::new(response),
            body: HttpBodyShape::Unusable(error),
        }),
    }
}

pub(super) fn content_type(headers: &HeaderMap) -> Option<String> {
    headers
        .get(CONTENT_TYPE)
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
}

fn declares_json(headers: &HeaderMap) -> bool {
    content_type(headers).is_some_and(|value| value.to_ascii_lowercase().contains("json"))
}

/// How a client authenticates its requests to Linear.
#[derive(Clone, Debug)]
pub enum ClientAuth {
    /// The same header on every request: an API key.
    Static(AuthHeader),
    /// An OAuth login, whose access token is renewed when it is due.
    OAuth(Arc<OAuthSession>),
}

impl From<AuthHeader> for ClientAuth {
    fn from(header: AuthHeader) -> Self {
        Self::Static(header)
    }
}

impl ClientAuth {
    /// The header to send now. An OAuth session renews its grant first when
    /// it is due or was rejected.
    pub async fn header(&self) -> Result<AuthHeader, Error> {
        match self {
            Self::Static(header) => Ok(header.clone()),
            Self::OAuth(session) => session.header().await,
        }
    }

    /// Notes that Linear rejected `used` as an authentication failure (not
    /// a permission error). When the header came from an OAuth session,
    /// which then renews its grant before the next request, returns the
    /// command that logs in to its workspace again.
    fn rejected(&self, used: &AuthHeader) -> Option<String> {
        match self {
            Self::Static(_) => None,
            Self::OAuth(session) => {
                session.mark_stale(used);
                Some(session.login_command())
            }
        }
    }
}

/// One configured HTTP client bound to an endpoint and credential.
#[derive(Clone, Debug)]
pub struct LinearClient {
    /// Requests to `endpoint`.
    http: reqwest::Client,
    /// Downloads and signed uploads, to other hosts: always through the
    /// environment's proxies, even when `http` connects directly.
    storage: reqwest::Client,
    endpoint: EndpointUrl,
    auth: ClientAuth,
    deadline: Deadline,
    max_response_bytes: ResponseCap,
    download_deadline: Deadline,
    max_download_bytes: ResponseCap,
}

impl LinearClient {
    pub fn new(
        endpoint: EndpointUrl,
        auth: impl Into<ClientAuth>,
        config: ClientConfig,
    ) -> Result<Self, ClientBuildError> {
        let storage = build_client(&ClientConfig {
            direct: false,
            ..config.clone()
        })?;
        Ok(Self {
            http: if config.direct {
                build_client(&config)?
            } else {
                storage.clone()
            },
            storage,
            endpoint,
            auth: auth.into(),
            deadline: config.deadline,
            max_response_bytes: config.max_response_bytes,
            download_deadline: config.download_deadline,
            max_download_bytes: config.max_download_bytes,
        })
    }

    /// The `Authorization` header the next request would carry, renewing
    /// an OAuth grant first when it is due (see [`OAuthSession::header`]).
    pub async fn authorization(&self) -> Result<AuthHeader, Error> {
        self.auth.header().await
    }

    pub fn endpoint(&self) -> &EndpointUrl {
        &self.endpoint
    }

    /// Runs a query operation; `Q`'s derive fixes the document and the
    /// variables type.
    pub async fn query<Q, V>(&self, variables: V) -> Result<Q, RequestError>
    where
        Q: cynic::QueryBuilder<V> + DeserializeOwned,
        V: Serialize,
    {
        self.execute(Q::build(variables)).await
    }

    /// Runs a mutation operation. Mutations are sent once and never retried.
    /// Sends a write that passed its pre-write hooks. Every mutation a
    /// command sends goes through here, so none can skip them; `linear api`
    /// sends its own documents.
    pub async fn mutate<M>(&self, write: Prepared<M>) -> Result<M, RequestError>
    where
        M: Covered + cynic::MutationBuilder<M::Variables> + DeserializeOwned,
        M::Variables: Serialize,
    {
        self.execute(M::build(write.into_inner())).await
    }

    /// Sends a built operation and decodes its data as `T`, usually the
    /// operation's own type.
    pub async fn execute<T, F, V>(&self, operation: Operation<F, V>) -> Result<T, RequestError>
    where
        T: DeserializeOwned,
        V: Serialize,
    {
        let request = GraphQlRequest::new(operation).map_err(RequestError::RequestBody)?;
        self.execute_request(&request).await
    }

    /// Sends a request body and decodes its data as `T`. For documents built
    /// at run time, such as `linear schema`'s batched type queries.
    pub async fn execute_request<T: DeserializeOwned>(
        &self,
        request: &GraphQlRequest,
    ) -> Result<T, RequestError> {
        let (response, header) = self.exchange(request).await?;
        self.classify(response, &header)
    }

    /// Sends a request body and returns the exact response.
    #[cfg(test)]
    pub async fn send_request(
        &self,
        request: &GraphQlRequest,
    ) -> Result<RawHttpResponse, RequestError> {
        let (response, _) = self.exchange(request).await?;
        Ok(response)
    }

    /// Sends a request body and returns the response and the header it
    /// was sent with.
    async fn exchange(
        &self,
        request: &GraphQlRequest,
    ) -> Result<(RawHttpResponse, AuthHeader), RequestError> {
        let body = serde_json::to_vec(request).map_err(RequestError::RequestBody)?;
        let header = self
            .auth
            .header()
            .await
            .map_err(|error| RequestError::Credentials(Box::new(error)))?;
        let response = self.post(body, &header).await?;
        Ok((response, header))
    }

    async fn post(
        &self,
        body: Vec<u8>,
        header: &AuthHeader,
    ) -> Result<RawHttpResponse, RequestError> {
        let response = self
            .http
            .post(self.endpoint.url.clone())
            .timeout(self.deadline.duration())
            .header(AUTHORIZATION, header.header_value())
            .header(CONTENT_TYPE, HeaderValue::from_static(CONTENT_TYPE_VALUE))
            .body(body)
            .send()
            .await
            .map_err(|error| self.failure(classify_network(error)))?;
        collect(response, self.max_response_bytes)
            .await
            .map_err(|failure| self.failure(failure))
    }

    /// [`classify_typed`], with the key or token in `header` redacted from
    /// retained HTTP bodies. An authentication failure of an OAuth request
    /// marks its session stale (the request is not sent again) and is
    /// wrapped in [`RequestError::OAuthRejected`].
    fn classify<T: DeserializeOwned>(
        &self,
        response: RawHttpResponse,
        header: &AuthHeader,
    ) -> Result<T, RequestError> {
        classify_typed(response).map_err(|failure| {
            let failure = match failure {
                RequestError::Http { mut response, body } => {
                    response.body = redact(&response.body, header.secret().expose().as_bytes());
                    RequestError::Http { response, body }
                }
                other => other,
            };
            if failure.is_authentication_failure()
                && let Some(login) = self.auth.rejected(header)
            {
                RequestError::OAuthRejected {
                    failure: Box::new(failure),
                    login,
                }
            } else {
                failure
            }
        })
    }

    fn failure(&self, failure: ExchangeFailure) -> RequestError {
        match failure {
            ExchangeFailure::ResponseTooLarge { status, limit } => {
                RequestError::ResponseTooLarge { status, limit }
            }
            ExchangeFailure::Timeout => RequestError::Timeout {
                origin: self.endpoint.origin.clone(),
                deadline: self.deadline,
            },
            ExchangeFailure::Network { phase, source } => RequestError::Network {
                origin: self.endpoint.origin.clone(),
                phase,
                source,
            },
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use tests::{client_to, server};
