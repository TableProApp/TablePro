//! The slice of the BigQuery REST v2 API the driver uses, over hyper with
//! rustls on aws-lc-rs. BigQuery's endpoint is Google's own fixed host,
//! so the first pass reaches it directly rather than through the
//! connection's transport. Routing egress through an SSH forward or a
//! proxy is a gap.

use http::header::{AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use http::{HeaderValue, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Bytes;
use hyper_rustls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use secrecy::ExposeSecret;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::sync::Arc;
use tablepro_core::{DriverError, TlsConfig};
use tablepro_gcp_auth::{TokenProvider, scopes};
use tablepro_net::tls::build_client_config;

use crate::errors::{from_auth, protocol, refused, transport};

const HOST: &str = "bigquery.googleapis.com";
const ANSWER_LIMIT: usize = 64 << 20;

/// A BigQuery dataset, as a schema.
#[derive(Debug, serde::Deserialize)]
pub(crate) struct DatasetList {
    #[serde(default)]
    pub datasets: Vec<DatasetEntry>,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct DatasetEntry {
    #[serde(rename = "datasetReference")]
    pub reference: DatasetReference,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct DatasetReference {
    #[serde(rename = "datasetId")]
    pub dataset_id: String,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct TableList {
    #[serde(default)]
    pub tables: Vec<TableEntry>,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct TableEntry {
    #[serde(rename = "tableReference")]
    pub reference: TableReference,
    #[serde(default, rename = "type")]
    pub table_type: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct TableReference {
    #[serde(rename = "tableId")]
    pub table_id: String,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct Table {
    #[serde(default)]
    pub schema: Option<TableSchema>,
    #[serde(default, rename = "numRows")]
    pub num_rows: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub(crate) struct TableSchema {
    #[serde(default)]
    pub fields: Vec<FieldSchema>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct FieldSchema {
    pub name: String,
    #[serde(rename = "type")]
    pub field_type: String,
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct QueryRequest {
    pub query: String,
    #[serde(rename = "useLegacySql")]
    pub use_legacy_sql: bool,
    #[serde(rename = "maxResults")]
    pub max_results: u64,
    #[serde(rename = "timeoutMs")]
    pub timeout_ms: u64,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct QueryResponse {
    #[serde(default)]
    pub schema: Option<TableSchema>,
    #[serde(default)]
    pub rows: Option<Vec<Row>>,
    #[serde(default, rename = "totalRows")]
    pub total_rows: Option<String>,
    #[serde(default, rename = "jobComplete")]
    pub job_complete: bool,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct Row {
    #[serde(default)]
    pub f: Vec<Cell>,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct Cell {
    #[serde(default)]
    pub v: serde_json::Value,
}

/// The BigQuery API for one project.
pub(crate) struct BigQueryApi {
    http: Client<HttpsConnector<HttpConnector>, Full<Bytes>>,
    base: String,
    agent: HeaderValue,
    auth: Arc<TokenProvider>,
    project: String,
}

impl BigQueryApi {
    pub(crate) fn new(auth: Arc<TokenProvider>, project: String, agent: String) -> Result<Self, DriverError> {
        // Google's endpoint is HTTPS with the system trust, built on
        // aws-lc-rs through the shared TLS path.
        let config = build_client_config(&TlsConfig::verify_full())
            .map_err(crate::errors::transport)?
            .ok_or_else(|| crate::errors::protocol("VerifyFull built no TLS config"))?;
        let https = hyper_rustls::HttpsConnectorBuilder::new()
            .with_tls_config((*config).clone())
            .https_only()
            .enable_http1()
            .build();
        Ok(Self {
            http: Client::builder(TokioExecutor::new()).build(https),
            base: format!("https://{HOST}/bigquery/v2"),
            agent: HeaderValue::from_str(&agent).unwrap_or(HeaderValue::from_static("TablePro")),
            auth,
            project,
        })
    }

    pub(crate) fn project(&self) -> &str {
        &self.project
    }

    pub(crate) async fn list_datasets(&self) -> Result<DatasetList, DriverError> {
        self.get(&format!("/projects/{}/datasets?maxResults=1000", self.project)).await
    }

    pub(crate) async fn list_tables(&self, dataset: &str) -> Result<TableList, DriverError> {
        self.get(&format!(
            "/projects/{}/datasets/{dataset}/tables?maxResults=1000",
            self.project
        ))
        .await
    }

    pub(crate) async fn get_table(&self, dataset: &str, table: &str) -> Result<Table, DriverError> {
        self.get(&format!("/projects/{}/datasets/{dataset}/tables/{table}", self.project))
            .await
    }

    pub(crate) async fn query(&self, request: &QueryRequest) -> Result<QueryResponse, DriverError> {
        self.post(&format!("/projects/{}/queries", self.project), request).await
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, DriverError> {
        let request = self.request(Method::GET, path).await?.body(Full::new(Bytes::new()));
        self.send(request.map_err(protocol)?).await
    }

    async fn post<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T, DriverError> {
        let bytes = serde_json::to_vec(body).map_err(protocol)?;
        let builder = self
            .request(Method::POST, path)
            .await?
            .header(CONTENT_TYPE, "application/json");
        self.send(builder.body(Full::new(Bytes::from(bytes))).map_err(protocol)?).await
    }

    async fn request(&self, method: Method, path: &str) -> Result<http::request::Builder, DriverError> {
        let bearer = self.auth.bearer(scopes::CLOUD_PLATFORM).await.map_err(from_auth)?;
        let mut authorization =
            HeaderValue::from_str(bearer.expose_secret()).map_err(|_| protocol("the access token is not a header"))?;
        authorization.set_sensitive(true);
        Ok(Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.base))
            .header(USER_AGENT, self.agent.clone())
            .header(AUTHORIZATION, authorization))
    }

    async fn send<T: DeserializeOwned>(&self, request: Request<Full<Bytes>>) -> Result<T, DriverError> {
        let response = self.http.request(request).await.map_err(transport)?;
        let status = response.status();
        let body = Limited::new(response.into_body(), ANSWER_LIMIT)
            .collect()
            .await
            .map_err(transport)?
            .to_bytes();
        if status != StatusCode::OK {
            return Err(refused(status, &body));
        }
        serde_json::from_slice(&body).map_err(protocol)
    }
}

impl std::fmt::Debug for BigQueryApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BigQueryApi").field("project", &self.project).finish_non_exhaustive()
    }
}
