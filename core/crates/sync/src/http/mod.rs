// The TablePro Sync transport (0051, Protocol; 0054, Transports): `/v2/sync` over HTTP for one sign-in. It is bound
// to that sign-in when it opens, so a call made after the sign-in ended or changed is refused rather than sent under
// another account. Each call carries the bearer, and the device's DPoP proof where the caller names one.

mod account;
mod errors;
mod events;
mod history;
mod live;
mod wire;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::{AUTHORIZATION, ETAG, HeaderMap, HeaderValue};
use reqwest::{Method, RequestBuilder, Response, StatusCode};
use secrecy::{ExposeSecret as _, SecretString};
use tablepro_cloud_api::v2::types;
use tablepro_cloud_api::{ApiError, StepUpChallenge, dpop_nonce, dpop_nonce_challenge, read_capped};
use tablepro_keys::dpop::{DpopRequest, proof as dpop_proof};
use tablepro_keys::encoding::{AccountId, KeyDeviceId, Origin, TeamId, Version};
use tablepro_records::Kind;

use crate::api::events::{EventStream, NoStream};
use crate::api::history::KeptCopy;
use crate::api::ids::{Cursor, DeviceRowId, IdempotencyKey, ScopeName};
use crate::api::key_flows::VaultMaker;
use crate::api::scopes::{Role, ScopesAnswer, SignInMethod};
use crate::api::transport::{
    ClearedKeyDevice, DpopKey, LibraryReadiness, LibrarySeal, Proof, PullRequest, PulledPage, PushAnswer, PushBatch,
    RowKeyDevice, ServiceTransport, Transport, TransportError,
};
use crate::api::vaults::{TeamVaults, Vault};
use crate::engine::Backoff;
use crate::live::{Follow, LiveTransport};

// A page stops at 4 MiB of records but never inside a change set, which can itself take a 4 MiB push and its 10,000
// records' columns (0051, Limits; Pull), so a page is bounded well above both. A push's answer holds one outcome per
// change, up to 10,000, and a scopes body one member row per seat of every team.
const PAGE_BYTES: usize = 32 << 20;
const ANSWER_BYTES: usize = 8 << 20;
// The most rows a device page holds, and the pages read before a server that keeps answering with a cursor is cut off.
const DEVICE_PAGE: u32 = 200;
const DEVICE_PAGES: usize = 10;
const DPOP: &str = "DPoP";
const IDEMPOTENCY_KEY: &str = "Idempotency-Key";
const IF_KEY_DEVICE: &str = "If-Key-Device";
// Every `/v2/sync` call asks for personal records sealed (0114, Clients ask for sealed records).
const SEALED_RECORDS: &str = "TablePro-Sealed-Records";
// And names itself as one that reads a team's sealed library, without which the server hides such a team (0152).
const SEALED_LIBRARY: &str = "TablePro-Sealed-Library";
// The key suites this build reads, comma-separated. It keeps an object of any other for its update (0051, Key suites).
const KEY_SUITES: &str = "TablePro-Key-Suites";
const KEY_DEVICE: &str = "Key-Device";

// A page or a push keeps going while its bytes move, so a slow link still syncs and a stalled one fails: its answer
// starts within the first-byte time, each read of the answer comes within `idle_read` of the last, and the call ends
// by `deadline` in place of the client's whole-call timeout (0105). A push's first byte waits on its upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferBudget {
    pub page_first_byte: Duration,
    pub push_first_byte: Duration,
    pub idle_read: Duration,
    pub deadline: Duration,
}

impl TransferBudget {
    pub const STANDARD: Self = Self {
        page_first_byte: Duration::from_secs(30),
        push_first_byte: Duration::from_secs(60),
        idle_read: Duration::from_secs(30),
        deadline: Duration::from_secs(10 * 60),
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transfer {
    Page,
    Push,
}

// The sign-in a bearer is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedInAs {
    // The `/v2` base, `https://api.tablepro.app/v2`.
    pub api: String,
    pub origin: String,
    // The sign-in key, which names the server and the account file.
    pub sign_in: String,
    pub account_id: Option<String>,
    pub device_id: Option<String>,
    pub session_id: Option<String>,
}

// A bearer and the sign-in it is of, read in one hold of the account's session (K2 hazard 13).
#[derive(Debug, Clone)]
pub struct SignedIn {
    pub token: SecretString,
    pub of: SignedInAs,
}

#[async_trait]
pub trait SignIn: Send + Sync {
    // The sign-in as the account holds it, with no call: the transport binds to it, so an engine opens offline.
    async fn signed_in_as(&self) -> Result<SignedInAs, TransportError>;

    async fn signed_in(&self) -> Result<SignedIn, TransportError>;

    // The server answered 401 to this token, so the next read refreshes it.
    async fn rejected(&self, token: &SecretString);

    // The server answered `device_removed` to this token: the row was removed, so the sign-in ends.
    async fn device_removed(&self, token: &SecretString);
}

// What the transport was opened for, which every later call must still be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub api: String,
    pub origin: Origin,
    pub sign_in: String,
    pub account: AccountId,
    pub device_row: DeviceRowId,
    session_id: Option<String>,
}

impl Binding {
    fn of(signed_in: &SignedInAs) -> Result<Self, TransportError> {
        let account = signed_in.account_id.as_deref().and_then(wire::account);
        let device_row = signed_in.device_id.clone().map(DeviceRowId);
        let origin = Origin::parse(&signed_in.origin).map_err(|_| TransportError::Server {
            status: 0,
            code: "sync.bad_origin".to_owned(),
            retry_after_ms: None,
        })?;
        match (account, device_row) {
            (Some(account), Some(device_row)) if wire::device_row_ok(&device_row) => Ok(Self {
                api: signed_in.api.trim_end_matches('/').to_owned(),
                origin,
                sign_in: signed_in.sign_in.clone(),
                account,
                device_row,
                session_id: signed_in.session_id.clone(),
            }),
            // Not registered yet, as over the device limit, or a sign-in the server named no account for.
            _ => Err(TransportError::SignedOut),
        }
    }

    // The sign-in's id in the account's process, which a sign-in or a restore renews.
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    // The same sign-in as the one the transport opened for: server, account, device row and session.
    pub fn holds(&self, signed_in: &SignedInAs) -> bool {
        Self::of(signed_in).is_ok_and(|now| now == *self)
    }
}

pub struct HttpTransport {
    sign_in: std::sync::Arc<dyn SignIn>,
    http: reqwest::Client,
    binding: Binding,
    // The server's last `DPoP-Nonce`, which the next proof carries (RFC 9449 section 8).
    nonce: Mutex<Option<String>>,
    // Until when the last 429's `Retry-After` holds every call: the limit counts all of the sign-in's `/v2` calls, so
    // one call's 429 is every call's (0051, Rate limits).
    held_until: Mutex<Option<tokio::time::Instant>>,
    // How long the scopes body, a pass's first call, waits for its answer to start.
    answer_within: Duration,
    transfers: TransferBudget,
}

impl std::fmt::Debug for HttpTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpTransport")
            .field("binding", &self.binding)
            .finish_non_exhaustive()
    }
}

// What one try of a call sends, rebuilt for each retry with a fresh proof.
struct Call<'a> {
    method: Method,
    path: String,
    query: Vec<(&'static str, String)>,
    headers: Vec<(&'static str, String)>,
    body: Option<Vec<u8>>,
    proof: Option<&'a DpopKey>,
    transfer: Option<Transfer>,
}

impl HttpTransport {
    // Reads the sign-in once and keeps it; an account with no device row yet is not one to sync.
    pub async fn open(sign_in: std::sync::Arc<dyn SignIn>, http: reqwest::Client) -> Result<Self, TransportError> {
        let binding = Binding::of(&sign_in.signed_in_as().await?)?;
        Ok(Self {
            sign_in,
            http,
            binding,
            nonce: Mutex::new(None),
            held_until: Mutex::new(None),
            answer_within: tablepro_cloud_api::ANSWER_TIMEOUT,
            transfers: TransferBudget::STANDARD,
        })
    }

    #[must_use]
    pub fn answering_within(mut self, within: Duration) -> Self {
        self.answer_within = within;
        self
    }

    #[must_use]
    pub fn transferring_within(mut self, budget: TransferBudget) -> Self {
        self.transfers = budget;
        self
    }

    pub fn binding(&self) -> &Binding {
        &self.binding
    }

    fn nonce(&self) -> MutexGuard<'_, Option<String>> {
        self.nonce.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn held_until(&self) -> MutexGuard<'_, Option<tokio::time::Instant>> {
        self.held_until.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // A call inside the hold answers the 429 again, with the wait left, and never reaches the server.
    fn waited(&self) -> Result<(), TransportError> {
        let now = tokio::time::Instant::now();
        match *self.held_until() {
            Some(until) if until > now => Err(TransportError::RateLimited {
                retry_after_ms: Some(u64::try_from((until - now).as_millis()).unwrap_or(u64::MAX).max(1)),
            }),
            _ => Ok(()),
        }
    }

    // The scheduler's wait has the same cap, so a hold never outlasts the retry it gates.
    fn hold(&self, retry_after_ms: u64) {
        let wait = Duration::from_millis(retry_after_ms.min(Backoff::MAX_RETRY_AFTER_MS));
        let until = tokio::time::Instant::now() + wait;
        let mut held = self.held_until();
        if held.is_none_or(|held| held < until) {
            *held = Some(until);
        }
    }

    async fn token(&self) -> Result<SecretString, TransportError> {
        self.bound(self.sign_in.signed_in().await?)
    }

    fn bound(&self, now: SignedIn) -> Result<SecretString, TransportError> {
        if !self.binding.holds(&now.of) {
            return Err(TransportError::SignedOut);
        }
        Ok(now.token)
    }

    fn request(&self, call: &Call<'_>, token: &SecretString) -> Result<RequestBuilder, TransportError> {
        let url = format!("{}{}", self.binding.api, call.path);
        let mut request = self
            .http
            .request(call.method.clone(), &url)
            .header(AUTHORIZATION, sensitive(&format!("Bearer {}", token.expose_secret()))?);
        if !call.query.is_empty() {
            request = request.query(&call.query);
        }
        for (name, value) in &call.headers {
            request = request.header(*name, value);
        }
        if call.path.starts_with("/sync/") || call.path == "/sync" {
            request = request
                .header(SEALED_RECORDS, "1")
                .header(SEALED_LIBRARY, "1")
                .header(KEY_SUITES, tablepro_keys::encoding::SUITE);
        }
        if let Some(key) = call.proof {
            let nonce = self.nonce().clone();
            let iat = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs());
            let signed = dpop_proof(
                &key.0,
                DpopRequest {
                    method: call.method.as_str(),
                    url: &url,
                    access_token: token.expose_secret(),
                    iat,
                    nonce: nonce.as_deref(),
                },
            )
            .map_err(|error| TransportError::Server {
                status: 0,
                code: error.code().to_owned(),
                retry_after_ms: None,
            })?;
            request = request.header(DPOP, sensitive(&signed)?);
        }
        if let Some(body) = &call.body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.clone());
        }
        if call.transfer.is_some() {
            request = request.timeout(self.transfers.deadline);
        }
        Ok(request)
    }

    async fn send(&self, call: &Call<'_>) -> Result<(Response, SecretString), TransportError> {
        let within = call.transfer.map(|transfer| match transfer {
            Transfer::Page => self.transfers.page_first_byte,
            Transfer::Push => self.transfers.push_first_byte,
        });
        self.send_within(call, within).await
    }

    // One retry with the server's nonce and one with a fresh token; a 401 after both ends the sign-in's calls. Every
    // other answer goes back to the caller as it came. With `within`, an answer that has not started by then is the
    // network's failure: a server that took the connection and sends nothing back is out of reach. The answer comes
    // with the token it was sent under.
    async fn send_within(
        &self,
        call: &Call<'_>,
        within: Option<Duration>,
    ) -> Result<(Response, SecretString), TransportError> {
        let (mut nonce_retried, mut token_retried) = (false, false);
        loop {
            self.waited()?;
            let token = self.token().await?;
            let sent = self.request(call, &token)?.send();
            let sent = match within {
                Some(within) => tokio::time::timeout(within, sent)
                    .await
                    .map_err(|_| TransportError::Network {
                        detail: format!("no answer within {within:?}"),
                    })?,
                None => sent.await,
            };
            let answer = sent.map_err(|error| TransportError::Network {
                detail: tablepro_cloud_api::http_text(error),
            })?;
            if let Some(nonce) = dpop_nonce(answer.headers()) {
                *self.nonce() = Some(nonce);
            }
            if answer.status() != StatusCode::UNAUTHORIZED {
                return Ok((answer, token));
            }
            if let Some(challenge) = StepUpChallenge::from_headers(answer.headers()) {
                return Err(errors::step_up(challenge));
            }
            if call.proof.is_some() && dpop_nonce_challenge(answer.headers()).is_some() {
                if nonce_retried {
                    return Err(TransportError::UseDpopNonce);
                }
                nonce_retried = true;
                continue;
            }
            if token_retried {
                return Err(TransportError::SignedOut);
            }
            token_retried = true;
            self.sign_in.rejected(&token).await;
        }
    }

    async fn body(answer: Response, limit: usize) -> Result<(StatusCode, HeaderMap, Vec<u8>), TransportError> {
        let (status, headers) = (answer.status(), answer.headers().clone());
        let body = read_capped(answer, limit).await.map_err(|error| match error {
            ApiError::Unreachable(detail) => TransportError::Network { detail },
            _ => too_large_answer(),
        })?;
        Ok((status, headers, body))
    }

    async fn transfer_body(
        &self,
        mut answer: Response,
        limit: usize,
    ) -> Result<(StatusCode, HeaderMap, Vec<u8>), TransportError> {
        let (status, headers) = (answer.status(), answer.headers().clone());
        let idle = self.transfers.idle_read;
        let mut body = Vec::new();
        loop {
            let read = tokio::time::timeout(idle, answer.chunk())
                .await
                .map_err(|_| TransportError::Network {
                    detail: format!("the answer stopped for {idle:?}"),
                })?;
            let chunk = read.map_err(|error| TransportError::Network {
                detail: tablepro_cloud_api::http_text(error),
            })?;
            let Some(chunk) = chunk else {
                return Ok((status, headers, body));
            };
            if body.len() + chunk.len() > limit {
                return Err(too_large_answer());
            }
            body.extend_from_slice(&chunk);
        }
    }

    // A 2xx answer's body; any other status as its refusal.
    async fn answered(&self, call: &Call<'_>, limit: usize) -> Result<Vec<u8>, TransportError> {
        let (answer, token) = self.send(call).await?;
        let (status, headers, body) = match call.transfer {
            Some(_) => self.transfer_body(answer, limit).await?,
            None => Self::body(answer, limit).await?,
        };
        if status.is_success() {
            Ok(body)
        } else {
            Err(self.refused(&token, status, &headers, &body).await)
        }
    }

    // A refusal as its error. `device_removed` also ends the sign-in it answered, so the app shows the device was
    // removed at once rather than at the account's next call.
    async fn refused(
        &self,
        token: &SecretString,
        status: StatusCode,
        headers: &HeaderMap,
        body: &[u8],
    ) -> TransportError {
        let error = errors::refusal(status, headers, body);
        match &error {
            TransportError::DeviceRemoved => self.sign_in.device_removed(token).await,
            TransportError::RateLimited {
                retry_after_ms: Some(wait),
            } => self.hold(*wait),
            _ => {}
        }
        error
    }

    fn proof(proof: &Proof) -> Option<&DpopKey> {
        match proof {
            Proof::None => None,
            Proof::Dpop(key) => Some(key),
        }
    }
}

// Past the cap: a retry reads the same answer, so no status lets the scheduler try again.
fn too_large_answer() -> TransportError {
    TransportError::Server {
        status: 0,
        code: "answer_too_large".to_owned(),
        retry_after_ms: None,
    }
}

// A credential in a header, which a request's Debug never prints.
fn sensitive(value: &str) -> Result<HeaderValue, TransportError> {
    let mut header = HeaderValue::from_str(value).map_err(|_| TransportError::Server {
        status: 0,
        code: "bad_credential".to_owned(),
        retry_after_ms: None,
    })?;
    header.set_sensitive(true);
    Ok(header)
}

fn vault_call<'a>(method: Method, path: String, body: Option<Vec<u8>>, proof: Option<&'a DpopKey>) -> Call<'a> {
    Call {
        method,
        path,
        query: Vec::new(),
        headers: Vec::new(),
        body,
        proof,
        transfer: None,
    }
}

fn vaults_call(team: TeamId) -> Call<'static> {
    let path = format!("/sync/teams/{}/vaults", ScopeName::Team(team).wire());
    vault_call(Method::GET, path, None, None)
}

fn vault_path(vault: TeamId) -> String {
    format!("/sync/vaults/{}", ScopeName::Team(vault).wire())
}

fn person_path(vault: TeamId, account: AccountId) -> String {
    format!("{}/people/{}", vault_path(vault), wire::account_text(account))
}

fn library_path(team: TeamId) -> String {
    format!("/sync/scopes/{}/library", ScopeName::Team(team).wire())
}

fn stopped_path(team: TeamId) -> String {
    format!("/sync/scopes/{}/stopped", ScopeName::Team(team).wire())
}

#[async_trait]
impl Transport for HttpTransport {
    async fn pull(&self, request: PullRequest) -> Result<PulledPage, TransportError> {
        let mut query = Vec::new();
        match request.cursor {
            None => {}
            Some(Cursor::Service(cursor)) => query.push(("cursor", cursor)),
            Some(Cursor::CloudKit(_)) => return Err(TransportError::ValidationFailed),
        }
        if let Some(limit) = request.limit {
            query.push(("limit", limit.to_string()));
        }
        let call = Call {
            method: Method::GET,
            path: format!("/sync/scopes/{}/changes", request.scope.wire()),
            query,
            headers: Vec::new(),
            body: None,
            proof: Self::proof(&request.proof),
            transfer: Some(Transfer::Page),
        };
        let body = self.answered(&call, PAGE_BYTES).await?;
        wire::page(&body).map_err(|_| errors::malformed(StatusCode::OK))
    }

    async fn push(&self, batch: PushBatch) -> Result<PushAnswer, TransportError> {
        let (Some(epoch), Some(key)) = (batch.epoch, &batch.idempotency_key) else {
            return Err(TransportError::ValidationFailed);
        };
        let body = wire::push_body(epoch, &batch.changes).map_err(|_| TransportError::ValidationFailed)?;
        let call = Call {
            method: Method::POST,
            path: format!("/sync/scopes/{}/changes", batch.scope.wire()),
            query: Vec::new(),
            headers: vec![(IDEMPOTENCY_KEY, key.0.clone())],
            body: Some(body),
            proof: Self::proof(&batch.proof),
            transfer: Some(Transfer::Push),
        };
        let answer = self.answered(&call, ANSWER_BYTES).await?;
        let outcomes = wire::outcomes(&answer, &batch.changes).map_err(|_| errors::malformed(StatusCode::OK))?;
        Ok(PushAnswer { outcomes })
    }
}

#[async_trait]
impl ServiceTransport for HttpTransport {
    async fn scopes(&self, if_none_match: Option<String>, proof: Proof) -> Result<ScopesAnswer, TransportError> {
        let call = Call {
            method: Method::GET,
            path: "/sync/scopes".to_owned(),
            query: Vec::new(),
            headers: if_none_match
                .iter()
                .map(|etag| ("If-None-Match", etag.clone()))
                .collect(),
            body: None,
            proof: Self::proof(&proof),
            transfer: None,
        };
        let (answer, token) = self.send_within(&call, Some(self.answer_within)).await?;
        let (status, headers, body) = Self::body(answer, ANSWER_BYTES).await?;
        match status {
            StatusCode::NOT_MODIFIED if if_none_match.is_some() => Ok(ScopesAnswer::NotModified),
            // 0051, Releases: a server with no `/v2/sync`.
            StatusCode::NOT_FOUND => Err(TransportError::ServerTooOld),
            status if status.is_success() => {
                let mut body: serde_json::Value =
                    serde_json::from_slice(&body).map_err(|_| errors::malformed(status))?;
                let extras = wire::extras(&mut body).map_err(|_| errors::malformed(status))?;
                let parsed: types::SyncScopes = serde_json::from_value(body).map_err(|_| errors::malformed(status))?;
                let etag = headers
                    .get(ETAG)
                    .and_then(|value| value.to_str().ok())
                    .ok_or_else(|| errors::malformed(status))?
                    .to_owned();
                Ok(ScopesAnswer::Body {
                    body: Box::new(wire::scopes(parsed, &extras).map_err(|_| errors::malformed(status))?),
                    etag,
                    served_to: SignInMethod::of_access_token(&token),
                })
            }
            status => Err(self.refused(&token, status, &headers, &body).await),
        }
    }

    async fn events(
        &self,
        first_comment_within: Duration,
        follow: Option<Follow>,
    ) -> Result<Box<dyn EventStream>, NoStream> {
        self.open_events(first_comment_within, follow).await
    }

    fn live(self: Arc<Self>) -> Option<Arc<dyn LiveTransport>> {
        Some(self)
    }

    async fn revoke_key_device(&self, proof: DpopKey) -> Result<(), TransportError> {
        let call = Call {
            method: Method::DELETE,
            path: "/sync/key-device".to_owned(),
            query: Vec::new(),
            headers: Vec::new(),
            body: None,
            proof: Some(&proof),
            transfer: None,
        };
        self.answered(&call, ANSWER_BYTES).await.map(|_| ())
    }

    async fn report_stopped(&self, team: TeamId, version: Version, proof: DpopKey) -> Result<(), TransportError> {
        let call = Call {
            method: Method::PUT,
            path: stopped_path(team),
            query: Vec::new(),
            headers: Vec::new(),
            body: Some(format!(r#"{{"version":{}}}"#, version.get()).into_bytes()),
            proof: Some(&proof),
            transfer: None,
        };
        self.answered(&call, ANSWER_BYTES).await.map(|_| ())
    }

    async fn withdraw_stopped(&self, team: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        let call = Call {
            method: Method::DELETE,
            path: stopped_path(team),
            query: Vec::new(),
            headers: Vec::new(),
            body: None,
            proof: Some(&proof),
            transfer: None,
        };
        self.answered(&call, ANSWER_BYTES).await.map(|_| ())
    }

    async fn remove_device_row(
        &self,
        device: DeviceRowId,
        expected: Option<KeyDeviceId>,
        proof: DpopKey,
    ) -> Result<ClearedKeyDevice, TransportError> {
        if !wire::device_row_ok(&device) {
            return Err(TransportError::ValidationFailed);
        }
        let call = Call {
            method: Method::DELETE,
            path: format!("/devices/{}", device.0),
            query: Vec::new(),
            headers: vec![(IF_KEY_DEVICE, wire::key_device_header(expected))],
            body: None,
            proof: Some(&proof),
            transfer: None,
        };
        let (answer, token) = self.send(&call).await?;
        let (status, headers, body) = Self::body(answer, ANSWER_BYTES).await?;
        if !status.is_success() {
            return Err(self.refused(&token, status, &headers, &body).await);
        }
        match headers.get(KEY_DEVICE) {
            None => Ok(ClearedKeyDevice::NotSaid),
            Some(value) => {
                let cleared = value
                    .to_str()
                    .ok()
                    .and_then(wire::cleared_key_device)
                    .ok_or_else(|| errors::malformed(status))?;
                Ok(ClearedKeyDevice::Said(cleared))
            }
        }
    }

    async fn rows_with_key_devices(&self) -> Result<Vec<RowKeyDevice>, TransportError> {
        let mut rows = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..DEVICE_PAGES {
            let mut query = vec![("limit", DEVICE_PAGE.to_string())];
            if let Some(cursor) = cursor.take() {
                query.push(("cursor", cursor));
            }
            let call = Call {
                method: Method::GET,
                path: "/devices".to_owned(),
                query,
                headers: Vec::new(),
                body: None,
                proof: None,
                transfer: None,
            };
            let body = self.answered(&call, ANSWER_BYTES).await?;
            let (page, next) = wire::device_page(&body).map_err(|_| errors::malformed(StatusCode::OK))?;
            rows.extend(page);
            match next {
                Some(next) => cursor = Some(next),
                None => return Ok(rows),
            }
        }
        // A list cut short could leave out a row that holds a key device, which the review would take for removed.
        Err(errors::malformed(StatusCode::OK))
    }

    async fn vault_makers(&self, team: TeamId) -> Result<Vec<(TeamId, VaultMaker)>, TransportError> {
        let body = self.answered(&vaults_call(team), ANSWER_BYTES).await?;
        wire::vault_makers(&body).map_err(|_| errors::malformed(StatusCode::OK))
    }

    async fn vaults(&self, team: TeamId) -> Result<TeamVaults, TransportError> {
        let body = self.answered(&vaults_call(team), ANSWER_BYTES).await?;
        wire::team_vaults(&body).map_err(|_| errors::malformed(StatusCode::OK))
    }

    async fn create_vault(
        &self,
        team: TeamId,
        name: String,
        key: IdempotencyKey,
        proof: DpopKey,
    ) -> Result<Vault, TransportError> {
        let call = Call {
            method: Method::POST,
            headers: vec![(IDEMPOTENCY_KEY, key.0)],
            body: Some(wire::vault_name(&name).map_err(|_| TransportError::ValidationFailed)?),
            proof: Some(&proof),
            ..vaults_call(team)
        };
        let body = self.answered(&call, ANSWER_BYTES).await?;
        wire::one_vault(&body).map_err(|_| errors::malformed(StatusCode::CREATED))
    }

    async fn rename_vault(&self, vault: TeamId, name: String, proof: DpopKey) -> Result<Vault, TransportError> {
        let body = wire::vault_name(&name).map_err(|_| TransportError::ValidationFailed)?;
        let call = vault_call(Method::PATCH, vault_path(vault), Some(body), Some(&proof));
        let body = self.answered(&call, ANSWER_BYTES).await?;
        wire::one_vault(&body).map_err(|_| errors::malformed(StatusCode::OK))
    }

    async fn put_vault_person(
        &self,
        vault: TeamId,
        account: AccountId,
        role: Role,
        proof: DpopKey,
    ) -> Result<Vault, TransportError> {
        let body = format!(r#"{{"role":"{}"}}"#, role.as_str()).into_bytes();
        let call = vault_call(Method::PUT, person_path(vault, account), Some(body), Some(&proof));
        let body = self.answered(&call, ANSWER_BYTES).await?;
        wire::one_vault(&body).map_err(|_| errors::malformed(StatusCode::OK))
    }

    async fn remove_vault_person(&self, vault: TeamId, account: AccountId, proof: Proof) -> Result<(), TransportError> {
        let proof = match &proof {
            Proof::Dpop(key) => Some(key),
            Proof::None => None,
        };
        let call = vault_call(Method::DELETE, person_path(vault, account), None, proof);
        self.answered(&call, ANSWER_BYTES).await.map(|_| ())
    }

    async fn delete_vault(&self, vault: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        let call = vault_call(Method::DELETE, vault_path(vault), None, Some(&proof));
        self.answered(&call, ANSWER_BYTES).await.map(|_| ())
    }

    // As long as a page can be, so it gets a page's time.
    async fn record_versions(&self, vault: TeamId, kind: Kind, id: String) -> Result<Vec<KeptCopy>, TransportError> {
        let call = Call {
            transfer: Some(Transfer::Page),
            ..vault_call(Method::GET, history::path(vault, kind, &id), None, None)
        };
        let body = self.answered(&call, ANSWER_BYTES).await?;
        history::copies(&body).map_err(|_| errors::malformed(StatusCode::OK))
    }

    async fn clear_record_versions(
        &self,
        vault: TeamId,
        kind: Kind,
        id: String,
        proof: DpopKey,
    ) -> Result<(), TransportError> {
        let call = vault_call(Method::DELETE, history::path(vault, kind, &id), None, Some(&proof));
        self.answered(&call, ANSWER_BYTES).await.map(|_| ())
    }

    async fn clear_vault_versions(&self, vault: TeamId, proof: DpopKey) -> Result<(), TransportError> {
        let path = format!("/sync/scopes/{}/versions", ScopeName::Team(vault).wire());
        let call = vault_call(Method::DELETE, path, None, Some(&proof));
        self.answered(&call, ANSWER_BYTES).await.map(|_| ())
    }

    async fn library(&self, team: TeamId, proof: DpopKey) -> Result<LibraryReadiness, TransportError> {
        let call = Call {
            method: Method::GET,
            path: library_path(team),
            query: Vec::new(),
            headers: Vec::new(),
            body: None,
            proof: Some(&proof),
            transfer: None,
        };
        let body = self.answered(&call, ANSWER_BYTES).await?;
        wire::readiness(&body).map_err(|_| errors::malformed(StatusCode::OK))
    }

    async fn seal_library(
        &self,
        team: TeamId,
        marker: serde_json::Value,
        acknowledged: Vec<AccountId>,
        proof: DpopKey,
    ) -> Result<LibrarySeal, TransportError> {
        let body = wire::seal_body(&marker, &acknowledged).map_err(|_| TransportError::ValidationFailed)?;
        let call = Call {
            method: Method::POST,
            path: format!("{}/seal", library_path(team)),
            query: Vec::new(),
            headers: Vec::new(),
            body: Some(body),
            proof: Some(&proof),
            transfer: None,
        };
        let answer = self.answered(&call, ANSWER_BYTES).await?;
        wire::sealing(&answer).map_err(|_| errors::malformed(StatusCode::OK))
    }
}

#[cfg(test)]
mod tests;
