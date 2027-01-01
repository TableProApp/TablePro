use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use chrono::{TimeDelta, Utc};
use secrecy::SecretString;
use tablepro_cloud_api::{Bearer, http_client, v2};
use tokio::sync::{Mutex, broadcast, watch};
use tokio::time::Instant;

use crate::account_error::AccountError;
use crate::account_file::{self, AccountFile};
use crate::account_settings::AccountSettings;
use crate::account_status::{AccountStatus, EntitlementProblem, SignedIn};
use crate::browser::{BrowserLauncher, WebAuthenticator};
use crate::entitlement::Entitlement;
use crate::license::License;
use crate::machine_id::MachineId;
use crate::oauth::Tokens;
use crate::policy::ManagedPolicy;
use crate::server::{ServerError, ServerInfo, ServerSettings};
use crate::sign_in_method::SignInMethod;
use crate::token_vault::{RefreshTokenVault, RefreshTokenVaults, SingleVault};

#[cfg(test)]
mod company_tests;
mod device_calls;
mod entitlement_calls;
#[cfg(test)]
mod install_tests;
#[cfg(test)]
mod mac_tests;
mod plan_calls;
mod refresh;
mod restore;
mod rotation;
#[cfg(test)]
mod rotation_tests;
mod server_calls;
mod server_state;
mod session;
mod share_calls;
mod sign_in;
mod step_up;
#[cfg(test)]
mod step_up_tests;
mod team_calls;

pub use rotation::CLOSE_LIMIT;
pub(crate) use server_state::{Licensed, Server, Trust};
use session::{Call, Session};
use sign_in::{SIGN_OUT_BACKLOG, new_session_id};

const ACCESS_TOKEN_MARGIN: TimeDelta = TimeDelta::seconds(60);

// An `expires_in` past this is read as this: the wall clock cannot hold some values a server can send.
const ACCESS_TOKEN_CAP: Duration = Duration::from_secs(24 * 60 * 60);

pub const REFRESH_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

pub const RETRY_INTERVAL: Duration = Duration::from_secs(60 * 60);

// Every operation holds the session, so a token refresh is single-flight.
#[derive(Clone)]
pub struct Account {
    inner: Arc<Inner>,
}

// What the app passes in: where each sign-in keeps its refresh token, the browser, and for a client whose redirect is
// a custom scheme, the platform's web authentication session.
pub struct AccountHosts {
    pub vaults: Arc<dyn RefreshTokenVaults>,
    pub browser: Arc<dyn BrowserLauncher>,
    pub web_authenticator: Option<Arc<dyn WebAuthenticator>>,
}

// Why a sign-in ended, for the app's telemetry and Team Library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignOutCause {
    Requested,
    // The server refused the refresh token: its family was revoked, or a token was replayed.
    Refused,
    DeviceRevoked,
    // The person picked another server, or the organization named one.
    ServerChanged,
    // Another copy of the app over the same keyring signed out, or signed in to another account.
    OtherCopy,
}

// A bearer for a /v2 call made outside the account, with the server and sign-in it is of. One hold of the session
// reads it all, so a switch never pairs one sign-in's token with another's account or device.
#[derive(Debug, Clone)]
pub struct AccessToken {
    pub token: SecretString,
    pub api: String,
    // The API origin, as `ServerInfo::api_origin` gives it.
    pub origin: String,
    // None until an entitlement or /v2/me names the account, as over the device limit.
    pub account_id: Option<String>,
    // None until the device is registered.
    pub device_id: Option<String>,
    pub session_id: Option<String>,
    // The sign-in key (`SignInKey`), which names the server and the account file, as a sync state file is named.
    pub sign_in: String,
}

// The sign-in an `AccessToken` would be of, as this run holds it, without the token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedInAs {
    pub api: String,
    pub origin: String,
    pub account_id: Option<String>,
    pub device_id: Option<String>,
    pub session_id: Option<String>,
    pub sign_in: String,
}

struct Inner {
    settings: AccountSettings,
    http: reqwest::Client,
    vaults: Arc<dyn RefreshTokenVaults>,
    browser: Arc<dyn BrowserLauncher>,
    web_authenticator: Option<Arc<dyn WebAuthenticator>>,
    server: watch::Sender<Arc<Server>>,
    session: Mutex<Session>,
    status: watch::Sender<AccountStatus>,
    // How many token refreshes run, and whether the app is quitting, after which none starts.
    refreshing: watch::Sender<usize>,
    closing: AtomicBool,
    // How many entitlement refreshes in a row got no answer.
    missed: AtomicU32,
    // When run() refreshes next. Every refresh moves it, whatever asked for it.
    due: watch::Sender<Instant>,
    // Bumped by each sign-in, sign-out and server change, so an earlier sign-in still out cannot commit over them.
    attempts: AtomicU64,
    sign_outs: broadcast::Sender<SignOutCause>,
    // A company server's verified license, kept apart from the entitlement, which can fail after it.
    license: watch::Sender<Option<Arc<License>>>,
    // Which plan unlocks each feature, once tablepro.app's catalog was read.
    plans: watch::Sender<Option<Arc<crate::plans::PlanCatalog>>>,
    // The managed values the host passed last (core ADR 0055).
    policy: watch::Sender<ManagedPolicy>,
    // A change of them waits for the commits that act on them (`PolicyGate`).
    gate: Arc<crate::PolicyGate>,
    // Set once those values stop allowing the server, which only a launch changes: from then on the account calls it
    // no more.
    held: AtomicBool,
    // Held, never across an await, while the values or the server change, so each change sees the other's result.
    switching: std::sync::Mutex<()>,
    // The sign-in as the last published status had it, read without the session's lock, which a call to an
    // unreachable server can hold for as long as it waits.
    signed_in_as: std::sync::Mutex<Option<SignedInAs>>,
}

impl Account {
    // For an app that signs in to one fixed server, with its refresh token in one item. Reads the system's
    // certificates, so it belongs off the GTK thread.
    pub fn new(
        settings: AccountSettings,
        vault: Arc<dyn RefreshTokenVault>,
        browser: Arc<dyn BrowserLauncher>,
        status: watch::Sender<AccountStatus>,
    ) -> Result<Self, AccountError> {
        // One item would hand tablepro.app's token to whatever server a choice named.
        if matches!(settings.server, ServerSettings::Resolved(_)) {
            return Err(AccountError::Protocol(
                "an app with one refresh token item signs in to a fixed server".to_owned(),
            ));
        }
        let hosts = AccountHosts {
            vaults: Arc::new(SingleVault(vault)),
            browser,
            web_authenticator: None,
        };
        Self::open(settings, hosts, status)
    }

    // Reads the system's certificates and the server choice, so it belongs off the UI thread.
    pub fn open(
        settings: AccountSettings,
        hosts: AccountHosts,
        status: watch::Sender<AccountStatus>,
    ) -> Result<Self, AccountError> {
        let http = http_client(&settings.device.app_version, settings.client.system)?;
        let server = Server::initial(&settings, &http, hosts.vaults.as_ref())?;
        let policy = match &settings.server {
            ServerSettings::Resolved(policy) => policy.managed.clone(),
            ServerSettings::Fixed(_) => ManagedPolicy::default(),
        };
        let held = !policy.allows_server(&server.target.origin);
        if held {
            tracing::warn!(
                code = ServerError::Managed.code(),
                "the organization's policy does not allow the account server, so the account makes no call to it"
            );
        }
        Ok(Self {
            inner: Arc::new(Inner {
                settings,
                http,
                vaults: hosts.vaults,
                browser: hosts.browser,
                web_authenticator: hosts.web_authenticator,
                server: watch::Sender::new(Arc::new(server)),
                session: Mutex::new(Session::default()),
                status,
                refreshing: watch::Sender::new(0),
                closing: AtomicBool::new(false),
                missed: AtomicU32::new(0),
                due: watch::Sender::new(Instant::now()),
                attempts: AtomicU64::new(0),
                sign_outs: broadcast::Sender::new(SIGN_OUT_BACKLOG),
                license: watch::Sender::new(None),
                plans: watch::Sender::new(None),
                policy: watch::Sender::new(policy),
                gate: Arc::default(),
                held: AtomicBool::new(held),
                switching: std::sync::Mutex::new(()),
                signed_in_as: std::sync::Mutex::new(None),
            }),
        })
    }

    pub fn status(&self) -> watch::Receiver<AccountStatus> {
        self.inner.status.subscribe()
    }

    pub fn sign_outs(&self) -> broadcast::Receiver<SignOutCause> {
        self.inner.sign_outs.subscribe()
    }

    pub fn machine_id(&self) -> &MachineId {
        &self.inner.settings.machine_id
    }

    // The company server's license this sign-in verified last, whether or not an entitlement came with it.
    pub fn license(&self) -> Option<License> {
        self.inner.license.borrow().as_deref().cloned()
    }

    pub fn server(&self) -> ServerInfo {
        self.inner.server.borrow().info()
    }

    fn current(&self) -> Arc<Server> {
        self.inner.server.borrow().clone()
    }

    pub fn policy(&self) -> ManagedPolicy {
        self.inner.policy.borrow().clone()
    }

    // The values as the host passes them again, for what applies them at once (core ADR 0055, When a value applies).
    pub fn watch_policy(&self) -> tokio::sync::watch::Receiver<ManagedPolicy> {
        self.inner.policy.subscribe()
    }

    // What a commit acting on the values holds from its check until it lands.
    pub fn policy_gate(&self) -> Arc<crate::PolicyGate> {
        Arc::clone(&self.inner.gate)
    }

    // Share-link reads and the AI model catalog refresh ask this before any request (core ADR 0055).
    pub fn allows_tablepro_requests(&self) -> bool {
        self.inner.policy.borrow().allows_tablepro_requests()
    }

    // Values the host read again. They apply at once, but the server changes only at a launch: when they no longer
    // allow it, the account stops calling it until then, and a call already sent has its answer dropped. True when
    // they stopped it now; `report_stop` then says so in the status, which waits for a call in flight.
    pub fn apply_policy(&self, policy: ManagedPolicy) -> bool {
        let _switching = self.switching();
        let changed = self.inner.gate.change(|| {
            self.inner.policy.send_if_modified(|held| {
                let changed = *held != policy;
                *held = policy.clone();
                changed
            })
        });
        let stopped = changed && !self.is_held() && !policy.allows_server(&self.current().target.origin);
        if stopped {
            self.hold();
        }
        stopped
    }

    pub async fn report_stop(&self) {
        let session = self.session().await;
        if self.is_held() && session.refresh.is_some() {
            let kept = self.inner.status.borrow().entitlement().cloned();
            let problem = EntitlementProblem::RefreshFailed(ServerError::Managed.into());
            self.publish(&session, kept, Some(problem));
        }
    }

    fn is_held(&self) -> bool {
        self.inner.held.load(Ordering::SeqCst)
    }

    fn hold(&self) {
        if !self.inner.held.swap(true, Ordering::SeqCst) {
            tracing::warn!(
                code = ServerError::Managed.code(),
                "the organization's policy no longer allows the account server, so the account stops calling it"
            );
        }
    }

    fn switching(&self) -> std::sync::MutexGuard<'_, ()> {
        self.inner
            .switching
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    // Before every request to the server signed in to, and again before an answer is kept.
    fn reachable(&self) -> Result<(), AccountError> {
        match self.is_held() {
            true => Err(ServerError::Managed.into()),
            false => Ok(()),
        }
    }

    pub async fn run(&self) {
        self.restore().await;
        tokio::join!(self.keep_refreshing(), self.read_plans_once_signed_in());
    }

    // With no entitlement since the sign-in, such as over the device limit, /v2/me says which.
    async fn account_id(&self, session: &mut Session) -> Result<String, AccountError> {
        if let Some(account_id) = &session.account_id {
            return Ok(account_id.clone());
        }
        let fetched = self.fetch_profile(session).await;
        let account_id = self.ended_by(session, fetched).await?.id;
        session.account_id = Some(account_id.clone());
        Ok(account_id)
    }

    // A refused sign-in or a removed device ends the session, whichever call learns it.
    async fn ended_by<T>(&self, session: &mut Session, result: Result<T, AccountError>) -> Result<T, AccountError> {
        if let Err(error @ (AccountError::SignedOut | AccountError::DeviceRevoked)) = &result
            && session.refresh.is_some()
        {
            self.forget(session, cause_of(error)).await;
        }
        result
    }

    // Every call of the generated client takes its bearer here, so none reaches a company server unlicensed.
    async fn bearer(&self, session: &mut Session, renew: bool) -> Result<Bearer, AccountError> {
        self.vouched(session).await?;
        self.access(session, renew).await.map(Bearer::token)
    }

    async fn access(&self, session: &mut Session, renew: bool) -> Result<SecretString, AccountError> {
        self.reachable()?;
        if !renew && let Some(access) = session.fresh_access() {
            return Ok(access.clone());
        }
        if session.refresh.is_none() {
            return Err(AccountError::SignedOut);
        }
        session.waited(Call::Token)?;
        let server = self.connection(session, false).await?;
        server_calls::same_issuer(session, &server)?;
        let access = self.refresh_tokens(session).await?;
        self.reachable()?;
        Ok(access)
    }

    // The tokens of a new sign-in or a step-up.
    async fn adopt(&self, session: &mut Session, tokens: Tokens, save: bool) {
        if let Some(refresh) = &tokens.refresh
            && save
        {
            session.saved = rotation::keep(self.current().vault.as_ref(), refresh, session.saved.take()).await;
        }
        self.hold_tokens(session, tokens);
        // The kept issuer's and license's tag is keyed with the refresh token.
        if self.current().is_company() {
            let held = self.held_entitlement();
            self.write_file(session, held).await;
        }
    }

    fn hold_tokens(&self, session: &mut Session, tokens: Tokens) {
        let lifetime = TimeDelta::from_std(tokens.lifetime.min(ACCESS_TOKEN_CAP)).unwrap_or_default();
        session.method = SignInMethod::of_access_token(&tokens.access);
        self.show_method(session);
        if session.account_id.is_none() {
            session.account_id = server_calls::subject(&tokens.access);
        }
        session.access = Some((tokens.access, Utc::now() + lifetime));
        if let Some(refresh) = tokens.refresh {
            session.refresh = Some(refresh);
        }
    }

    // A refresh, a renewal or a step-up keeps the session, and publishes nothing else, so a method it changed is shown
    // in the status it holds. A new session's publish carries its own.
    fn show_method(&self, session: &Session) {
        self.inner.status.send_if_modified(|status| match status {
            AccountStatus::SignedIn(signed_in)
                if signed_in.session_id == session.id && signed_in.method != session.method =>
            {
                signed_in.method = session.method;
                true
            }
            _ => false,
        });
    }

    async fn settle(&self, session: &mut Session, result: Result<(), AccountError>) -> Result<(), AccountError> {
        self.reschedule(&result);
        let Err(error) = result else {
            return Ok(());
        };
        let kept = self.inner.status.borrow().entitlement().cloned();
        match &error {
            // Already forgotten when another copy of the app ended it, whose keyring item is not this run's to remove.
            AccountError::SignedOut | AccountError::DeviceRevoked if session.refresh.is_none() => {}
            AccountError::SignedOut | AccountError::DeviceRevoked => self.forget(session, cause_of(&error)).await,
            AccountError::DeviceLimitReached { devices } => {
                let problem = EntitlementProblem::DeviceLimitReached(devices.clone());
                self.publish(session, kept, Some(problem));
            }
            // A license that no longer verifies admits no key, so what it admitted before stops too.
            AccountError::License(_) => {
                session.licensed = None;
                self.write_file(session, None).await;
                self.publish(session, None, Some(EntitlementProblem::RefreshFailed(error.clone())));
            }
            other => {
                let problem = EntitlementProblem::RefreshFailed(other.clone());
                self.publish(session, kept, Some(problem));
            }
        }
        Err(error)
    }

    async fn forget(&self, session: &mut Session, cause: SignOutCause) {
        let signed_in = session.refresh.is_some();
        if !self.file_is_anothers(session).await && !self.kept_is_anothers(session).await {
            // The file first: another copy of the app reads an empty keyring without it as a sign-out.
            if let Err(error) = account_file::remove(&self.inner.settings.account_file).await {
                tracing::warn!(code = error.code(), %error, "the account file was not removed");
            }
            if let Err(error) = self.current().vault.delete_refresh_token().await {
                tracing::warn!(code = error.code(), %error, "the account's sign-in was not removed from the keyring");
            }
        }
        self.signed_out(session);
        if signed_in {
            let _ = self.inner.sign_outs.send(cause);
        }
    }

    fn signed_out(&self, session: &mut Session) {
        *session = Session::default();
        *self.held_sign_in() = None;
        self.inner.license.send_replace(None);
        self.inner.status.send_replace(AccountStatus::SignedOut);
    }

    fn held_sign_in(&self) -> std::sync::MutexGuard<'_, Option<SignedInAs>> {
        self.inner
            .signed_in_as
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    // The license first, so an app told of the status reads the license that goes with it.
    fn publish(&self, session: &Session, entitlement: Option<Entitlement>, problem: Option<EntitlementProblem>) {
        *self.held_sign_in() = session.refresh.is_some().then(|| self.signed_in_as_in(session));
        self.inner
            .license
            .send_replace(session.licensed.as_ref().map(|licensed| licensed.license.clone()));
        self.inner
            .status
            .send_replace(AccountStatus::SignedIn(Box::new(SignedIn {
                entitlement,
                problem,
                remembered: session.remembered(),
                session_id: session.id.clone(),
                method: session.method,
            })));
    }

    async fn write_file(&self, session: &Session, entitlement: Option<String>) {
        if self.kept_is_anothers(session).await {
            return;
        }
        let file = self.file_for(session, entitlement);
        if let Err(error) = account_file::write(&self.inner.settings.account_file, &file).await {
            tracing::warn!(code = error.code(), %error, "the account file was not written");
        }
    }

    fn file_for(&self, session: &Session, entitlement: Option<String>) -> AccountFile {
        let api = self.current().api.clone();
        let mut file = AccountFile {
            device_id: session.device_id.clone(),
            install_id: session.registered_install.clone(),
            account_id: session.account_id.clone(),
            entitlement,
            offline_only: false,
            license: session
                .licensed
                .as_ref()
                .map(|licensed| licensed.license.token().to_owned()),
            entitlement_keys: session.licensed.as_ref().map(|licensed| licensed.jwks.clone()),
            issuer: session.issuer.clone(),
            server: Some(api.clone()),
            trust_tag: None,
        };
        if let Some(refresh) = &session.refresh
            && self.current().is_company()
        {
            file.trust_tag = Some(server_calls::trust_tag(refresh, &api, &file));
        }
        file
    }

    // Every answer the account reads through the generated client is small: one that has not come within
    // `ANSWER_TIMEOUT` is from a server out of reach. Shares upload and read with their own client and timeout.
    fn api(&self, bearer: Bearer) -> v2::Client {
        v2::Client::new_with_client(
            &self.current().api,
            self.inner.http.clone(),
            bearer.lasting(tablepro_cloud_api::ANSWER_TIMEOUT),
        )
    }
}

fn cause_of(error: &AccountError) -> SignOutCause {
    match error {
        AccountError::DeviceRevoked => SignOutCause::DeviceRevoked,
        _ => SignOutCause::Refused,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use async_trait::async_trait;
    use chrono::TimeDelta;
    use secrecy::ExposeSecret as _;
    use tablepro_cloud_api::{CONNECT_TIMEOUT, REQUEST_TIMEOUT};
    use tablepro_core::credentials::SecretError;
    use url::Url;

    use super::refresh::{WALL_CLOCK_CHECK, wait_until_due};
    use super::*;
    use crate::account_settings::{AppClient, CallbackPage, DeviceDescription, Endpoints};
    use crate::account_status::FeatureAccess;
    use crate::entitlement::EntitlementError;
    use crate::entitlement::test_tokens::{claims, keys, sign};
    use crate::install_id::InstallId;
    use crate::server::{FixedServer, ServerSettings};

    pub(super) const FEATURE: &str = "env_var_references";

    pub(super) const ACCOUNT: &str = "acct_01k8d6wk00f8xsr79e7x052rkk";

    pub(super) const OTHER_ACCOUNT: &str = "acct_01k8d6x3q0f8xsr79e7x052zzz";

    // Counts every time the account opens it.
    pub(super) struct Keyring {
        pub(super) token: Mutex<Option<SecretString>>,
        opened: AtomicUsize,
        pub(super) refuses_store: AtomicBool,
        pub(super) refuses_load: AtomicBool,
    }

    impl Keyring {
        pub(super) fn holding(token: Option<&str>) -> Arc<Self> {
            Arc::new(Self {
                token: Mutex::new(token.map(SecretString::from)),
                opened: AtomicUsize::new(0),
                refuses_store: AtomicBool::new(false),
                refuses_load: AtomicBool::new(false),
            })
        }

        pub(super) fn opened(&self) -> usize {
            self.opened.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl RefreshTokenVault for Keyring {
        async fn load_refresh_token(&self) -> Result<Option<SecretString>, SecretError> {
            self.opened.fetch_add(1, Ordering::SeqCst);
            if self.refuses_load.load(Ordering::SeqCst) {
                return Err(SecretError::Locked);
            }
            Ok(self.token.lock().await.clone())
        }

        async fn store_refresh_token(&self, token: &SecretString) -> Result<(), SecretError> {
            self.opened.fetch_add(1, Ordering::SeqCst);
            if self.refuses_store.load(Ordering::SeqCst) {
                return Err(SecretError::Locked);
            }
            *self.token.lock().await = Some(token.clone());
            Ok(())
        }

        async fn delete_refresh_token(&self) -> Result<(), SecretError> {
            self.opened.fetch_add(1, Ordering::SeqCst);
            *self.token.lock().await = None;
            Ok(())
        }
    }

    pub(super) struct NoBrowser;

    #[async_trait]
    impl BrowserLauncher for NoBrowser {
        async fn open(&self, _: &Url) -> Result<(), String> {
            Err("a unit test opens no browser".to_owned())
        }
    }

    pub(super) fn machine() -> MachineId {
        MachineId::derive("4c4f5e2a0b6d4f3c9e8a7b6c5d4e3f20\n").expect("a machine ID")
    }

    // The first user macOS makes, uid 501.
    pub(super) fn install() -> InstallId {
        InstallId::derive(&machine(), b"501", None)
    }

    // A stand-in for tablepro.app that signs with the test key and names its issuer.
    pub(super) fn stub_settings(dir: &Path, endpoints: Endpoints) -> AccountSettings {
        AccountSettings {
            client: AppClient::LINUX,
            server: ServerSettings::Fixed(FixedServer {
                endpoints,
                keys: keys(),
                issuer: crate::fakes::ISSUER.to_owned(),
            }),
            device: DeviceDescription {
                name: "Ada's laptop".to_owned(),
                app_version: "0.1.0".to_owned(),
                os_version: "Fedora Linux 43 (Workstation Edition)".to_owned(),
            },
            machine_id: machine(),
            install_id: install(),
            account_file: dir.join("account.json"),
            callback_page: CallbackPage {
                finished: String::new(),
                unknown: String::new(),
            },
            legacy_entitlement_file: None,
        }
    }

    // Port 1 is below every system's ephemeral range, so no test's listener takes it and every request is refused.
    pub(super) fn unreachable() -> Endpoints {
        Endpoints::new("http://127.0.0.1:1", "http://127.0.0.1:1/v2").expect("the endpoints")
    }

    // Stands in for tablepro-cloud: `answer` gives the status and body for a method and path.
    pub(super) fn cloud(answer: impl Fn(&str, &str) -> (u16, String) + Send + 'static) -> Endpoints {
        cloud_with_headers(move |method, path| {
            let (status, body) = answer(method, path);
            (status, "", body)
        })
    }

    // As cloud, with header lines such as "retry-after: 30\r\n" in the answer.
    fn cloud_with_headers(answer: impl Fn(&str, &str) -> (u16, &'static str, String) + Send + 'static) -> Endpoints {
        cloud_with_bodies(move |method, path, _| answer(method, path))
    }

    // The status, header lines and body the stub answers a method, path and request body with.
    pub(super) type Answer = dyn Fn(&str, &str, &str) -> (u16, &'static str, String) + Send;

    // As cloud_with_headers, also given the request's body.
    pub(super) fn cloud_with_bodies(
        answer: impl Fn(&str, &str, &str) -> (u16, &'static str, String) + Send + 'static,
    ) -> Endpoints {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let base = format!("http://{}", listener.local_addr().expect("its address"));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &answer);
            }
        });
        Endpoints::new(&base, &format!("{base}/v2")).expect("the endpoints")
    }

    pub(super) fn serve(stream: std::net::TcpStream, answer: &Answer) {
        use std::io::{BufRead as _, Read as _, Write as _};
        let mut reader = std::io::BufReader::new(stream.try_clone().expect("a second handle"));
        let mut line = String::new();
        reader.read_line(&mut line).expect("the request line");
        let mut words = line.split_whitespace();
        let (method, path) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
        let mut length = 0;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).expect("a header");
            if header.trim().is_empty() {
                break;
            }
            if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().expect("a length");
            }
        }
        let mut request = vec![0; length];
        reader.read_exact(&mut request).expect("the body");
        let (status, headers, body) = answer(method, path, &String::from_utf8_lossy(&request));
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 {status} Stub\r\ncontent-type: application/json\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("the answer");
    }

    pub(super) const TOKENS: &str =
        r#"{"access_token":"stub-access","token_type":"Bearer","expires_in":900,"refresh_token":"stub-refresh"}"#;

    fn account(dir: &Path, keyring: Arc<Keyring>) -> Account {
        account_at(dir, keyring, unreachable())
    }

    fn account_at(dir: &Path, keyring: Arc<Keyring>, endpoints: Endpoints) -> Account {
        let settings = stub_settings(dir, endpoints);
        let status = watch::Sender::new(AccountStatus::SignedOut);
        Account::new(settings, keyring, Arc::new(NoBrowser), status).expect("an account")
    }

    // As a refresh writes it: the account goes with the entitlement.
    pub(super) async fn keep(dir: &Path, entitlement: Option<String>) {
        let file = AccountFile {
            device_id: Some("dev_01k8d6wpggfd68tbhz818p4ww4".to_owned()),
            account_id: entitlement.as_ref().map(|_| ACCOUNT.to_owned()),
            entitlement,
            ..AccountFile::default()
        };
        account_file::write(&dir.join("account.json"), &file)
            .await
            .expect("the account file");
    }

    pub(super) fn entitlement(issued: chrono::DateTime<Utc>) -> String {
        let mut claims = claims(issued, TimeDelta::days(14), &[FEATURE]);
        claims.mid = machine().as_str().to_owned();
        sign(&claims)
    }

    fn offline_file(issued: chrono::DateTime<Utc>) -> String {
        let mut claims = claims(issued, TimeDelta::days(30), &[FEATURE]);
        claims.mid = machine().as_str().to_owned();
        claims.offline = true;
        sign(&claims)
    }

    fn another_accounts_offline_file() -> String {
        let mut claims = claims(Utc::now(), TimeDelta::days(30), &["team_library"]);
        claims.mid = machine().as_str().to_owned();
        claims.offline = true;
        claims.sub = OTHER_ACCOUNT.to_owned();
        sign(&claims)
    }

    pub(super) fn signed_in(account: &Account) -> SignedIn {
        match &*account.status().borrow() {
            AccountStatus::SignedIn(signed_in) => (**signed_in).clone(),
            other => panic!("the account is not signed in: {other:?}"),
        }
    }

    pub(super) async fn stored(dir: &Path) -> AccountFile {
        account_file::read(&dir.join("account.json"))
            .await
            .expect("read")
            .expect("an account file")
    }

    // Sync opens the sign-in's state file from this while the server is out of reach (E2E F21).
    #[tokio::test]
    async fn a_restored_sign_in_names_itself_with_the_server_out_of_reach() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), Some(entitlement(Utc::now()))).await;
        let account = account(dir.path(), Keyring::holding(Some("refresh")));
        account.restore().await;

        let held = account.signed_in_as().await.expect("the sign-in");
        let token = account.access_token().await;

        assert_eq!(held.account_id.as_deref(), Some(ACCOUNT));
        assert_eq!(held.device_id.as_deref(), Some("dev_01k8d6wpggfd68tbhz818p4ww4"));
        assert_eq!(held.session_id, signed_in(&account).session_id);
        assert!(held.session_id.is_some());
        assert!(matches!(token, Err(AccountError::Unreachable(_))), "{token:?}");
    }

    // Takes each connection and says when it has one, and never answers, as a paused container behind a published
    // port does.
    fn black_hole() -> (Endpoints, std::sync::mpsc::Receiver<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let base = format!("http://{}", listener.local_addr().expect("its address"));
        let (taken, connections) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for stream in listener.incoming().flatten() {
                held.push(stream);
                let _ = taken.send(());
            }
        });
        (
            Endpoints::new(&base, &format!("{base}/v2")).expect("the endpoints"),
            connections,
        )
    }

    // E2E F21: sync opened only after the launch refresh gave up on a paused server, so the pane said Sync Off.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_sign_in_names_itself_while_a_refresh_waits_on_a_server_that_never_answers() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), Some(entitlement(Utc::now()))).await;
        let (endpoints, connections) = black_hole();
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        account.restore().await;
        let refreshing = tokio::spawn({
            let account = account.clone();
            async move { account.refresh_entitlement().await }
        });
        connections
            .recv_timeout(Duration::from_secs(5))
            .expect("the refresh reached the server");

        let held = tokio::time::timeout(Duration::from_secs(1), account.signed_in_as()).await;

        assert!(
            matches!(&held, Ok(Ok(signed_in)) if signed_in.account_id.as_deref() == Some(ACCOUNT)),
            "{held:?}"
        );
        assert!(!refreshing.is_finished());
        refreshing.abort();
    }

    // A restored sign-in whose device is not registered yet waits for the refresh that registers it, since sync cannot
    // bind to it and would hold that until it opened again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sign_in_with_no_device_yet_waits_for_the_refresh_in_flight() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let file = AccountFile {
            account_id: Some(ACCOUNT.to_owned()),
            ..AccountFile::default()
        };
        account_file::write(&dir.path().join("account.json"), &file)
            .await
            .expect("the account file");
        let (endpoints, connections) = black_hole();
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        account.restore().await;
        let refreshing = tokio::spawn({
            let account = account.clone();
            async move { account.refresh_entitlement().await }
        });
        connections
            .recv_timeout(Duration::from_secs(5))
            .expect("the refresh reached the server");

        let held = tokio::time::timeout(Duration::from_millis(500), account.signed_in_as()).await;

        assert!(held.is_err(), "{held:?}");
        refreshing.abort();
    }

    // Takes each connection and answers nothing; clearing the streams it gives back hangs up on each one.
    fn silent() -> (
        Endpoints,
        std::sync::mpsc::Receiver<()>,
        Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
    ) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let base = format!("http://{}", listener.local_addr().expect("its address"));
        let (taken, connections) = std::sync::mpsc::channel();
        let held = Arc::new(std::sync::Mutex::new(Vec::new()));
        let holding = Arc::clone(&held);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                holding.lock().expect("the streams").push(stream);
                let _ = taken.send(());
            }
        });
        (
            Endpoints::new(&base, &format!("{base}/v2")).expect("the endpoints"),
            connections,
            held,
        )
    }

    // A bearer asked for while a refresh waits on a server that answers nothing, once the refresh got no answer: the
    // bearer's answer, the refresh's, and whether the bearer called the server again. `access` is the run's own.
    async fn behind_a_silent_refresh(
        access: Option<&str>,
    ) -> (Result<AccessToken, AccountError>, Result<(), AccountError>, bool) {
        use std::future::Future as _;

        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), Some(entitlement(Utc::now()))).await;
        let (endpoints, connections, held) = silent();
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        account.restore().await;
        if let Some(access) = access {
            account.inner.session.lock().await.access = Some((
                SecretString::from(access.to_owned()),
                Utc::now() + TimeDelta::minutes(10),
            ));
        }
        let refreshing = tokio::spawn({
            let account = account.clone();
            async move { account.refresh_entitlement().await }
        });
        connections
            .recv_timeout(Duration::from_secs(5))
            .expect("the refresh reached the server");
        let mut bearer = Box::pin(account.access_token());
        std::future::poll_fn(|context| {
            assert!(bearer.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;

        held.lock().expect("the streams").clear();
        let bearer = bearer.await;
        let refreshed = refreshing.await.expect("the refresh ran");
        (bearer, refreshed, connections.try_recv().is_ok())
    }

    // E2E S14: relaunched with its server paused, a Mac showed Syncing for about 25 s. Sync's bearer waited behind the
    // launch refresh, then called the silent server again. It takes the refresh's answer and calls nothing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_bearer_asked_for_while_a_refresh_waits_on_a_silent_server_takes_its_answer() {
        let (bearer, refreshed, called_again) = behind_a_silent_refresh(None).await;

        assert!(matches!(refreshed, Err(AccountError::Unreachable(_))), "{refreshed:?}");
        assert!(matches!(bearer, Err(AccountError::Unreachable(_))), "{bearer:?}");
        assert!(!called_again, "the bearer called the server again");
    }

    // The refresh held a fresh token, so what went unanswered was its API call, which no bearer makes: the bearer the
    // run holds is given.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_bearer_the_run_holds_is_given_after_an_api_call_went_unanswered() {
        let (bearer, refreshed, called_again) = behind_a_silent_refresh(Some("held")).await;

        assert!(matches!(refreshed, Err(AccountError::Unreachable(_))), "{refreshed:?}");
        assert_eq!(
            bearer.map(|bearer| bearer.token.expose_secret().to_owned()).ok(),
            Some("held".to_owned())
        );
        assert!(!called_again);
    }

    #[tokio::test]
    async fn a_signed_out_machine_names_no_sign_in() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let account = account(dir.path(), Keyring::holding(None));
        account.restore().await;

        let held = account.signed_in_as().await;

        assert!(matches!(held, Err(AccountError::SignedOut)), "{held:?}");
    }

    #[tokio::test]
    async fn an_offline_file_unlocks_a_signed_out_machine_without_the_keyring() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let keyring = Keyring::holding(None);
        let account = account(dir.path(), keyring.clone());
        account.restore().await;

        account
            .import_offline_file(&format!("{}\n", offline_file(Utc::now())))
            .await
            .expect("imported");

        assert!(matches!(*account.status().borrow(), AccountStatus::Offline(_)));
        assert_eq!(
            account.status().borrow().feature_access(FEATURE, Utc::now()),
            FeatureAccess::Available
        );
        assert!(stored(dir.path()).await.offline_only);
        let restarted = self::account(dir.path(), keyring.clone());
        restarted.restore().await;
        assert!(matches!(*restarted.status().borrow(), AccountStatus::Offline(_)));
        assert_eq!(keyring.opened(), 0);
    }

    #[tokio::test]
    async fn a_file_for_another_machine_is_refused_and_nothing_is_kept() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let account = account(dir.path(), Keyring::holding(None));
        let mut claims = claims(Utc::now(), TimeDelta::days(30), &[FEATURE]);
        claims.offline = true;

        let imported = account.import_offline_file(&sign(&claims)).await;

        assert!(
            matches!(imported, Err(AccountError::Entitlement(EntitlementError::Machine))),
            "{imported:?}"
        );
        assert!(matches!(*account.status().borrow(), AccountStatus::SignedOut));
        assert!(!dir.path().join("account.json").exists());
    }

    #[tokio::test]
    async fn an_offline_file_that_expired_is_dropped_at_restore() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let path = dir.path().join("account.json");
        let file = AccountFile {
            device_id: None,
            account_id: None,
            entitlement: Some(offline_file(Utc::now() - TimeDelta::days(40))),
            offline_only: true,
            ..AccountFile::default()
        };
        account_file::write(&path, &file).await.expect("the account file");
        let keyring = Keyring::holding(None);
        let account = account(dir.path(), keyring.clone());

        account.restore().await;

        assert!(matches!(*account.status().borrow(), AccountStatus::SignedOut));
        assert!(!path.exists());
        assert_eq!(keyring.opened(), 0);
    }

    #[tokio::test]
    async fn signed_in_an_offline_file_replaces_the_entitlement_and_keeps_the_sign_in() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), Some(entitlement(Utc::now()))).await;
        let account = account(dir.path(), Keyring::holding(Some("refresh")));
        account.restore().await;
        let token = offline_file(Utc::now());

        account.import_offline_file(&token).await.expect("imported");

        let held = signed_in(&account);
        assert_eq!(held.entitlement.map(|it| it.claims().offline), Some(true));
        let file = stored(dir.path()).await;
        assert!(!file.offline_only);
        assert_eq!(file.entitlement.as_deref(), Some(token.as_str()));
        assert_eq!(file.device_id.as_deref(), Some("dev_01k8d6wpggfd68tbhz818p4ww4"));
        assert_eq!(file.account_id.as_deref(), Some(ACCOUNT));
    }

    #[tokio::test]
    async fn signed_in_a_file_of_another_account_is_refused_and_one_of_this_account_is_taken() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let online = entitlement(Utc::now());
        keep(dir.path(), Some(online.clone())).await;
        let account = account(dir.path(), Keyring::holding(Some("refresh")));
        account.restore().await;

        let refused = account.import_offline_file(&another_accounts_offline_file()).await;

        assert!(matches!(refused, Err(AccountError::OtherAccount)), "{refused:?}");
        let held = signed_in(&account);
        assert_eq!(
            held.entitlement.map(|it| it.claims().sub.clone()).as_deref(),
            Some(ACCOUNT)
        );
        assert_eq!(stored(dir.path()).await.entitlement.as_deref(), Some(online.as_str()));
        account
            .import_offline_file(&offline_file(Utc::now()))
            .await
            .expect("this account's file");
        assert_eq!(
            signed_in(&account).entitlement.map(|it| it.claims().offline),
            Some(true)
        );
    }

    #[tokio::test]
    async fn signed_in_after_the_entitlement_expired_a_file_of_another_account_is_still_refused() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let file = AccountFile {
            device_id: Some("dev_01k8d6wpggfd68tbhz818p4ww4".to_owned()),
            account_id: Some(ACCOUNT.to_owned()),
            entitlement: Some(entitlement(Utc::now() - TimeDelta::days(20))),
            ..AccountFile::default()
        };
        account_file::write(&dir.path().join("account.json"), &file)
            .await
            .expect("the account file");
        let account = account(dir.path(), Keyring::holding(Some("refresh")));
        account.restore().await;
        assert!(matches!(signed_in(&account).problem, Some(EntitlementProblem::Expired)));

        let refused = account.import_offline_file(&another_accounts_offline_file()).await;

        assert!(matches!(refused, Err(AccountError::OtherAccount)), "{refused:?}");
        let kept = signed_in(&account).entitlement.expect("the lapsed entitlement");
        assert_eq!(kept.claims().sub, ACCOUNT);
        assert!(!kept.is_current(Utc::now()));
        let token = offline_file(Utc::now());
        account.import_offline_file(&token).await.expect("this account's file");
        let kept = stored(dir.path()).await;
        assert_eq!(
            (kept.account_id.as_deref(), kept.entitlement.as_deref()),
            (Some(ACCOUNT), Some(token.as_str()))
        );
    }

    #[tokio::test]
    async fn over_the_device_limit_at_sign_in_the_account_service_names_the_account() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), None).await;
        let problem = r#"{"type":"about:blank","title":"Device limit reached","status":409,"code":"device_limit_reached","devices":[]}"#;
        let me = format!(r#"{{"account":{{"id":"{ACCOUNT}","email":"ada@m17.example"}},"licenses":[],"teams":[]}}"#);
        let endpoints = cloud(move |method, path| match (method, path) {
            ("POST", "/oauth/token") => (200, TOKENS.to_owned()),
            ("POST", "/v2/devices/dev_01k8d6wpggfd68tbhz818p4ww4/entitlement") => (409, problem.to_owned()),
            ("GET", "/v2/me") => (200, me.clone()),
            _ => (404, String::new()),
        });
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        account.restore().await;

        let limited = account.refresh_entitlement().await;
        let refused = account.import_offline_file(&another_accounts_offline_file()).await;

        assert!(
            matches!(limited, Err(AccountError::DeviceLimitReached { .. })),
            "{limited:?}"
        );
        assert!(matches!(refused, Err(AccountError::OtherAccount)), "{refused:?}");
        assert!(signed_in(&account).entitlement.is_none());
        account
            .import_offline_file(&offline_file(Utc::now()))
            .await
            .expect("this account's file");
        assert_eq!(
            signed_in(&account).entitlement.map(|it| it.claims().offline),
            Some(true)
        );
    }

    #[tokio::test]
    async fn a_refreshed_entitlement_keeps_its_account_in_the_file() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), None).await;
        let answer = format!(
            r#"{{"token":"{}","expires_at":"2026-11-12T00:00:00Z","refresh_after":"2026-10-30T00:00:00Z"}}"#,
            entitlement(Utc::now())
        );
        let endpoints = cloud(move |method, path| match (method, path) {
            ("POST", "/oauth/token") => (200, TOKENS.to_owned()),
            ("POST", "/v2/devices/dev_01k8d6wpggfd68tbhz818p4ww4/entitlement") => (200, answer.clone()),
            _ => (404, String::new()),
        });
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        account.restore().await;

        account.refresh_entitlement().await.expect("refreshed");

        assert_eq!(stored(dir.path()).await.account_id.as_deref(), Some(ACCOUNT));
    }

    #[tokio::test]
    async fn signed_out_the_account_service_is_not_asked() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let account = account(dir.path(), Keyring::holding(None));
        account
            .import_offline_file(&offline_file(Utc::now()))
            .await
            .expect("imported");

        let profile = account.profile().await;
        let devices = account.devices().await;
        let removed = account.remove_device("dev_01k8d6wpggfd68tbhz818p4ww4").await;

        assert!(matches!(profile, Err(AccountError::SignedOut)), "{profile:?}");
        assert!(matches!(devices, Err(AccountError::SignedOut)), "{devices:?}");
        assert!(matches!(removed, Err(AccountError::SignedOut)), "{removed:?}");
        assert!(matches!(*account.status().borrow(), AccountStatus::Offline(_)));
        assert!(dir.path().join("account.json").exists());
    }

    #[tokio::test(start_paused = true)]
    async fn without_an_account_file_the_keyring_is_never_opened() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let keyring = Keyring::holding(Some("left by an earlier install"));
        let account = account(dir.path(), keyring.clone());

        let running = tokio::spawn({
            let account = account.clone();
            async move { account.run().await }
        });
        tokio::time::sleep(REFRESH_INTERVAL * 2 + RETRY_INTERVAL).await;
        running.abort();

        assert!(matches!(*account.status().borrow(), AccountStatus::SignedOut));
        assert_eq!(keyring.opened(), 0);
    }

    #[tokio::test]
    async fn an_account_file_without_a_keyring_token_is_removed() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), None).await;
        let keyring = Keyring::holding(None);
        let account = account(dir.path(), keyring.clone());

        account.restore().await;

        assert!(matches!(*account.status().borrow(), AccountStatus::SignedOut));
        assert!(!dir.path().join("account.json").exists());
        assert_eq!(keyring.opened(), 1);
    }

    #[tokio::test]
    async fn a_kept_entitlement_unlocks_its_features_at_restore() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), Some(entitlement(Utc::now()))).await;
        let account = account(dir.path(), Keyring::holding(Some("refresh")));

        account.restore().await;

        let status = account.status().borrow().clone();
        assert!(signed_in(&account).problem.is_none());
        assert_eq!(status.feature_access(FEATURE, Utc::now()), FeatureAccess::Available);
    }

    // A plan that ends inside the 14 days: the app still shows what it left until they are over.
    #[tokio::test]
    async fn a_restart_after_a_plan_ended_early_still_knows_how_long_the_answer_stands() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let issued = Utc::now() - TimeDelta::days(6);
        let mut claims = claims(issued, TimeDelta::days(4), &[FEATURE]);
        claims.mid = machine().as_str().to_owned();
        keep(dir.path(), Some(sign(&claims))).await;
        let account = account(dir.path(), Keyring::holding(Some("refresh")));

        account.restore().await;

        let status = account.status().borrow().clone();
        let now = Utc::now();
        assert_eq!(status.feature_access(FEATURE, now), FeatureAccess::Expired);
        let until = status.answer_stands_until(now).map(|at| at.timestamp());
        assert_eq!(until, Some((issued + TimeDelta::days(14)).timestamp()));
    }

    #[tokio::test]
    async fn a_kept_entitlement_that_expired_restores_as_expired() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), Some(entitlement(Utc::now() - TimeDelta::days(20)))).await;
        let account = account(dir.path(), Keyring::holding(Some("refresh")));

        account.restore().await;

        let held = signed_in(&account);
        assert!(held.entitlement.is_some_and(|lapsed| !lapsed.is_current(Utc::now())));
        assert!(
            matches!(held.problem, Some(EntitlementProblem::Expired)),
            "{:?}",
            held.problem
        );
        assert_eq!(
            account.status().borrow().feature_access(FEATURE, Utc::now()),
            FeatureAccess::Expired
        );
    }

    // Every event the test process logs, with the thread that logged it, through the one subscriber the process takes.
    // A scoped one misses an event whose callsite another test's thread reached first, which tracing then caches as
    // wanted by no one.
    #[derive(Clone, Default)]
    struct Logged(Arc<std::sync::Mutex<Vec<(std::thread::ThreadId, Line)>>>);

    // An event's level, text and public `code`.
    type Line = (tracing::Level, String, Option<String>);

    impl Logged {
        fn installed() -> Self {
            static LOGGED: std::sync::OnceLock<Logged> = std::sync::OnceLock::new();
            LOGGED
                .get_or_init(|| {
                    let logged = Logged::default();
                    tracing::subscriber::set_global_default(logged.clone()).unwrap();
                    logged
                })
                .clone()
        }

        fn len(&self) -> usize {
            self.0.lock().unwrap().len()
        }

        // What this thread logged from `from` on.
        fn here(&self, from: usize) -> Vec<Line> {
            let thread = std::thread::current().id();
            self.0.lock().unwrap()[from..]
                .iter()
                .filter(|(logged_on, _)| *logged_on == thread)
                .map(|(_, line)| line.clone())
                .collect()
        }
    }

    impl tracing::Subscriber for Logged {
        fn register_callsite(&self, metadata: &'static tracing::Metadata<'static>) -> tracing::subscriber::Interest {
            if self.enabled(metadata) {
                tracing::subscriber::Interest::always()
            } else {
                tracing::subscriber::Interest::never()
            }
        }

        // Only the core's own crates, so the other libraries' trace lines are not kept.
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            metadata.target().starts_with("tablepro_")
        }

        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            #[derive(Default)]
            struct Fields {
                text: String,
                code: Option<String>,
            }
            impl tracing::field::Visit for Fields {
                fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                    if field.name() == "code" {
                        self.code = Some(value.to_owned());
                    }
                }

                fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                    if field.name() == "message" {
                        self.text = format!("{value:?}");
                    }
                }
            }
            let mut fields = Fields::default();
            event.record(&mut fields);
            self.0.lock().unwrap().push((
                std::thread::current().id(),
                (*event.metadata().level(), fields.text, fields.code),
            ));
        }

        fn enter(&self, _: &tracing::span::Id) {}

        fn exit(&self, _: &tracing::span::Id) {}
    }

    // A support log shows only an event's public fields, so the refresh that failed names its code there (E2E r4). On
    // the real clock: a paused one jumps ahead while the account's file write runs off the runtime.
    #[tokio::test]
    async fn a_failed_refresh_logs_its_code_at_warn() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), None).await;
        let account = account(dir.path(), Keyring::holding(Some("refresh")));
        let logged = Logged::installed();
        let from = logged.len();

        let running = tokio::spawn({
            let account = account.clone();
            async move { account.run().await }
        });
        let failed = |lines: &[Line]| {
            lines
                .iter()
                .find(|(_, text, _)| text.contains("the entitlement refresh failed"))
                .cloned()
        };
        for _ in 0..500 {
            if failed(&logged.here(from)).is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        running.abort();

        let failed = failed(&logged.here(from)).expect("the failed refresh is logged");
        assert_eq!(failed.0, tracing::Level::WARN);
        assert_eq!(failed.2.as_deref(), Some("account.unreachable"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_refresh_with_no_answer_is_tried_again_sooner_than_an_hour_with_growing_waits() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), None).await;
        let account = account(dir.path(), Keyring::holding(Some("refresh")));
        let mut status = account.status();

        let started = Instant::now();
        let running = tokio::spawn({
            let account = account.clone();
            async move { account.run().await }
        });
        let mut failures = Vec::new();
        while failures.len() < 3 {
            status.changed().await.expect("the account runs");
            if let AccountStatus::SignedIn(held) = &*status.borrow_and_update()
                && let Some(EntitlementProblem::RefreshFailed(error)) = &held.problem
            {
                assert!(matches!(error, AccountError::Unreachable(_)), "{error:?}");
                failures.push(started.elapsed());
            }
        }
        running.abort();

        // A request may run into its own timeouts first under the paused clock.
        let slack = REQUEST_TIMEOUT + CONNECT_TIMEOUT;
        assert!(failures[0] <= slack, "{failures:?}");
        for (pair, wait) in failures.windows(2).zip([5, 15].map(Duration::from_secs)) {
            let gap = pair[1] - pair[0];
            assert!(gap >= wait && gap <= wait * 3 / 2 + slack, "{failures:?}");
        }
    }

    pub(super) type Asked = Arc<std::sync::Mutex<Vec<String>>>;

    // Answers the entitlement with the device limit until `freed`, and keeps what it was asked.
    fn limit_cloud(freed: Arc<AtomicBool>, asked: Asked) -> Endpoints {
        let limited = r#"{"type":"about:blank","title":"Device limit reached","status":409,"code":"device_limit_reached","devices":[]}"#;
        let answer = format!(
            r#"{{"token":"{}","expires_at":"2026-11-12T00:00:00Z","refresh_after":"2026-10-30T00:00:00Z"}}"#,
            entitlement(Utc::now())
        );
        cloud(move |method, path| {
            asked.lock().expect("the requests").push(format!("{method} {path}"));
            match (method, path) {
                ("POST", "/oauth/token") => (200, TOKENS.to_owned()),
                ("POST", "/v2/devices/dev_01k8d6wpggfd68tbhz818p4ww4/entitlement") if freed.load(Ordering::SeqCst) => {
                    (200, answer.clone())
                }
                ("POST", "/v2/devices/dev_01k8d6wpggfd68tbhz818p4ww4/entitlement") => (409, limited.to_owned()),
                ("DELETE", "/v2/devices/dev_other") => (204, String::new()),
                _ => (404, String::new()),
            }
        })
    }

    pub(super) fn asked(asked: &Asked) -> Vec<String> {
        asked.lock().expect("the requests").clone()
    }

    fn due_in(account: &Account) -> Duration {
        account.inner.due.borrow().saturating_duration_since(Instant::now())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_next_refresh_follows_the_last_one_whoever_asked_for_it() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), None).await;
        let freed = Arc::new(AtomicBool::new(false));
        let endpoints = limit_cloud(freed.clone(), Asked::default());
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        account.restore().await;
        let minute = Duration::from_secs(60);

        let limited = account.refresh_entitlement().await;
        let after_limit = due_in(&account);
        freed.store(true, Ordering::SeqCst);
        account.refresh_entitlement().await.expect("refreshed");
        let after_success = due_in(&account);

        assert!(
            matches!(limited, Err(AccountError::DeviceLimitReached { .. })),
            "{limited:?}"
        );
        assert!(
            after_limit > RETRY_INTERVAL - minute && after_limit <= RETRY_INTERVAL,
            "{after_limit:?}"
        );
        assert!(
            after_success > REFRESH_INTERVAL - minute && after_success <= REFRESH_INTERVAL,
            "{after_success:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_removed_device_refreshes_the_entitlement_within_the_limit_too() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), Some(entitlement(Utc::now()))).await;
        let requests = Asked::default();
        let endpoints = limit_cloud(Arc::new(AtomicBool::new(true)), requests.clone());
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        account.restore().await;

        account.remove_device("dev_other").await.expect("removed");

        let asked = asked(&requests);
        let removed = asked
            .iter()
            .position(|request| request == "DELETE /v2/devices/dev_other");
        let refreshed = asked.iter().rposition(|request| request.ends_with("/entitlement"));
        assert!(
            matches!((removed, refreshed), (Some(removed), Some(refreshed)) if refreshed > removed),
            "{asked:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn becoming_active_refreshes_only_past_the_device_limit() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), None).await;
        let requests = Asked::default();
        let freed = Arc::new(AtomicBool::new(false));
        let endpoints = limit_cloud(freed.clone(), requests.clone());
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        account.restore().await;

        let before = account.refresh_past_device_limit().await;
        let limited = account.refresh_entitlement().await;
        freed.store(true, Ordering::SeqCst);
        let past = account.refresh_past_device_limit().await;
        let within = account.refresh_past_device_limit().await;

        assert!(before.is_none(), "{before:?}");
        assert!(
            matches!(limited, Err(AccountError::DeviceLimitReached { .. })),
            "{limited:?}"
        );
        assert!(matches!(past, Some(Ok(()))), "{past:?}");
        assert!(within.is_none(), "{within:?}");
        let refreshes = asked(&requests)
            .iter()
            .filter(|request| request.ends_with("/entitlement"))
            .count();
        assert_eq!(refreshes, 2);
    }

    const LIMITED: &str = r#"{"type":"about:blank","title":"Too many requests","status":429,"code":"rate_limited"}"#;

    fn sent(asked: &Asked, ending: &str) -> usize {
        self::asked(asked)
            .iter()
            .filter(|request| request.ends_with(ending))
            .count()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_429_holds_the_call_back_until_its_retry_after_passes() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), None).await;
        let requests = Asked::default();
        let answer = format!(
            r#"{{"token":"{}","expires_at":"2026-11-12T00:00:00Z","refresh_after":"2026-10-30T00:00:00Z"}}"#,
            entitlement(Utc::now())
        );
        let first = Arc::new(AtomicBool::new(true));
        let asked = requests.clone();
        let endpoints = cloud_with_headers(move |method, path| {
            asked.lock().expect("the requests").push(format!("{method} {path}"));
            match (method, path) {
                ("POST", "/oauth/token") => (200, "", TOKENS.to_owned()),
                ("POST", "/v2/devices/dev_01k8d6wpggfd68tbhz818p4ww4/entitlement")
                    if first.swap(false, Ordering::SeqCst) =>
                {
                    (429, "retry-after: 1\r\n", LIMITED.to_owned())
                }
                ("POST", "/v2/devices/dev_01k8d6wpggfd68tbhz818p4ww4/entitlement") => (200, "", answer.clone()),
                _ => (404, "", String::new()),
            }
        });
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        account.restore().await;

        let limited = account.refresh_entitlement().await;
        let held = account.refresh_entitlement().await;
        let sent_while_held = sent(&requests, "/entitlement");
        tokio::time::sleep(Duration::from_millis(1100)).await;
        let after = account.refresh_entitlement().await;

        assert!(
            matches!(limited, Err(AccountError::RateLimited { retry_after: Some(wait) }) if wait == Duration::from_secs(1)),
            "{limited:?}"
        );
        assert!(
            matches!(held, Err(AccountError::RateLimited { retry_after: Some(wait) }) if wait <= Duration::from_secs(1)),
            "{held:?}"
        );
        assert_eq!(sent_while_held, 1);
        assert!(after.is_ok(), "{after:?}");
        assert_eq!(sent(&requests, "/entitlement"), 2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_429_from_the_token_endpoint_holds_the_token_refresh_back() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), None).await;
        let requests = Asked::default();
        let asked = requests.clone();
        let endpoints = cloud_with_headers(move |method, path| {
            asked.lock().expect("the requests").push(format!("{method} {path}"));
            match (method, path) {
                ("POST", "/oauth/token") => (
                    429,
                    "retry-after: 30\r\n",
                    r#"{"error":"temporarily_unavailable"}"#.to_owned(),
                ),
                _ => (404, "", String::new()),
            }
        });
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        account.restore().await;

        let limited = account.refresh_entitlement().await;
        let held = account.profile().await;

        assert!(
            matches!(limited, Err(AccountError::RateLimited { retry_after: Some(wait) }) if wait == Duration::from_secs(30)),
            "{limited:?}"
        );
        assert!(
            matches!(held, Err(AccountError::RateLimited { retry_after: Some(wait) }) if wait <= Duration::from_secs(30)),
            "{held:?}"
        );
        assert_eq!(sent(&requests, "/oauth/token"), 1);
        assert!(matches!(*account.status().borrow(), AccountStatus::SignedIn(_)));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_access_token_the_api_refused_is_refreshed_before_the_next_call() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), None).await;
        let requests = Asked::default();
        let answer = format!(
            r#"{{"token":"{}","expires_at":"2026-11-12T00:00:00Z","refresh_after":"2026-10-30T00:00:00Z"}}"#,
            entitlement(Utc::now())
        );
        let first = Arc::new(AtomicBool::new(true));
        let log = requests.clone();
        let endpoints = cloud(move |method, path| {
            log.lock().expect("the requests").push(format!("{method} {path}"));
            match (method, path) {
                ("POST", "/oauth/token") => (200, TOKENS.to_owned()),
                ("POST", "/v2/devices/dev_01k8d6wpggfd68tbhz818p4ww4/entitlement")
                    if first.swap(false, Ordering::SeqCst) =>
                {
                    (
                        401,
                        r#"{"type":"about:blank","title":"Unauthorized","status":401,"code":"unauthorized"}"#
                            .to_owned(),
                    )
                }
                ("POST", "/v2/devices/dev_01k8d6wpggfd68tbhz818p4ww4/entitlement") => (200, answer.clone()),
                _ => (404, String::new()),
            }
        });
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        account.restore().await;

        let refused = account.refresh_entitlement().await;
        let tried_again = account.refresh_entitlement().await;

        assert!(
            matches!(refused, Err(AccountError::Refused { status: 401, .. })),
            "{refused:?}"
        );
        assert!(tried_again.is_ok(), "{tried_again:?}");
        assert_eq!(
            asked(&requests),
            [
                // A row registered with no install ID asks once a run whether the server takes one (core ADR 0097).
                "GET /.well-known/oauth-protected-resource",
                "POST /oauth/token",
                "POST /v2/devices/dev_01k8d6wpggfd68tbhz818p4ww4/entitlement",
                "POST /oauth/token",
                "POST /v2/devices/dev_01k8d6wpggfd68tbhz818p4ww4/entitlement",
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_refresh_that_came_due_during_a_sleep_runs_soon_after_the_wake() {
        let due = watch::Sender::new(Instant::now() + REFRESH_INTERVAL);
        let mut receiver = due.subscribe();
        let asleep = Arc::new(std::sync::Mutex::new(TimeDelta::zero()));
        let wall_clock = {
            let asleep = asleep.clone();
            move || Utc::now() + *asleep.lock().expect("the sleep")
        };
        let started = Instant::now();
        let waiting = tokio::spawn(async move {
            wait_until_due(&mut receiver, wall_clock).await;
            Instant::now()
        });
        tokio::time::sleep(Duration::from_secs(60)).await;

        // Instant stood still for the night; only the wall clock moved.
        *asleep.lock().expect("the sleep") = TimeDelta::days(1);
        let woke = waiting.await.expect("woke");

        assert!(woke - started <= Duration::from_secs(60) + WALL_CLOCK_CHECK);
        drop(due);
    }

    #[tokio::test(start_paused = true)]
    async fn the_schedule_wakes_at_the_time_it_was_last_moved_to() {
        let due = watch::Sender::new(Instant::now() + RETRY_INTERVAL);
        let mut receiver = due.subscribe();
        let started = Instant::now();
        let waiting = tokio::spawn(async move {
            wait_until_due(&mut receiver, Utc::now).await;
            Instant::now()
        });
        tokio::time::sleep(RETRY_INTERVAL / 2).await;

        due.send_replace(Instant::now() + REFRESH_INTERVAL);
        tokio::time::sleep(RETRY_INTERVAL).await;
        assert!(!waiting.is_finished());
        due.send_replace(Instant::now() + RETRY_INTERVAL);
        let woke = waiting.await.expect("woke");

        assert_eq!(
            (woke - started).as_secs(),
            (RETRY_INTERVAL / 2 + RETRY_INTERVAL * 2).as_secs()
        );
    }

    pub(super) fn device_answer() -> String {
        format!(
            r#"{{"id":"dev_01k8d6wpggfd68tbhz818p4ww4","machine_id":"{}","platform":"linux","name":"Ada's laptop","app_version":"0.1.0","os_version":"Fedora Linux 43 (Workstation Edition)","created_at":"2026-10-29T00:00:00Z","last_seen_at":"2026-10-29T00:00:00Z"}}"#,
            machine().as_str()
        )
    }

    pub(super) fn form(body: &str) -> HashMap<String, String> {
        url::form_urlencoded::parse(body.as_bytes()).into_owned().collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refresh_that_failed_after_the_registration_is_not_answered_with_the_unbound_token() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let file = AccountFile {
            device_id: None,
            account_id: Some(ACCOUNT.to_owned()),
            entitlement: None,
            ..AccountFile::default()
        };
        account_file::write(&dir.path().join("account.json"), &file)
            .await
            .expect("the account file");
        let requests = Asked::default();
        let tokens_asked = Arc::new(AtomicUsize::new(0));
        let answer = format!(
            r#"{{"token":"{}","expires_at":"2026-11-12T00:00:00Z","refresh_after":"2026-10-30T00:00:00Z"}}"#,
            entitlement(Utc::now())
        );
        let device = device_answer();
        let endpoints = cloud({
            let requests = requests.clone();
            let tokens_asked = tokens_asked.clone();
            move |method, path| {
                requests.lock().expect("the requests").push(format!("{method} {path}"));
                match (method, path) {
                    ("POST", "/oauth/token") if tokens_asked.fetch_add(1, Ordering::SeqCst) == 1 => {
                        (503, "upstream unavailable".to_owned())
                    }
                    ("POST", "/oauth/token") => (200, TOKENS.to_owned()),
                    ("POST", "/v2/devices") => (201, device.clone()),
                    ("POST", "/v2/devices/dev_01k8d6wpggfd68tbhz818p4ww4/entitlement") => (200, answer.clone()),
                    _ => (404, String::new()),
                }
            }
        });
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        account.restore().await;

        let failed = account.refresh_entitlement().await;
        account.refresh_entitlement().await.expect("refreshed");

        assert!(failed.is_err());
        let asked = asked(&requests);
        let tokens = asked.iter().filter(|request| *request == "POST /oauth/token").count();
        let last_token = asked.iter().rposition(|request| request == "POST /oauth/token");
        let entitlement = asked.iter().position(|request| request.ends_with("/entitlement"));
        assert_eq!(tokens, 3, "{asked:?}");
        assert!(
            matches!((last_token, entitlement), (Some(token), Some(asked_for)) if token < asked_for),
            "{asked:?}"
        );
    }

    // Keeps the authorization URL for the test to answer when it chooses.
    #[derive(Default)]
    pub(super) struct HeldBrowser {
        pub(super) opened: std::sync::Mutex<Option<Url>>,
    }

    #[async_trait]
    impl BrowserLauncher for HeldBrowser {
        async fn open(&self, url: &Url) -> Result<(), String> {
            *self.opened.lock().expect("the URL") = Some(url.clone());
            Ok(())
        }
    }

    fn held_account(dir: &Path, keyring: Arc<Keyring>, endpoints: Endpoints, browser: Arc<HeldBrowser>) -> Account {
        let settings = stub_settings(dir, endpoints);
        Account::new(settings, keyring, browser, watch::Sender::new(AccountStatus::SignedOut)).expect("an account")
    }

    // Answers the redirect the sign-in waits for, as the browser would once the user approves.
    pub(super) async fn approve(browser: &HeldBrowser) {
        answer(browser, &[("code", "late-code")]).await;
    }

    // The redirect the server sends the browser to: `pairs`, then the request's own state.
    pub(super) async fn answer(browser: &HeldBrowser, pairs: &[(&str, &str)]) {
        let url = loop {
            if let Some(url) = browser.opened.lock().expect("the URL").clone() {
                break url;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        let asked = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        let mut redirect = Url::parse(&asked("redirect_uri").expect("a redirect")).expect("a URL");
        redirect
            .query_pairs_mut()
            .extend_pairs(pairs)
            .append_pair("state", &asked("state").expect("a state"));
        reqwest::get(redirect).await.expect("the redirect delivered");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_browser_sign_in_that_comes_back_after_a_sign_out_is_revoked_not_adopted() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let revoked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let endpoints = cloud_with_bodies({
            let revoked = revoked.clone();
            move |method, path, body| match (method, path) {
                ("POST", "/oauth/token") => (200, "", TOKENS.to_owned()),
                ("POST", "/oauth/revoke") => {
                    revoked
                        .lock()
                        .expect("the revocations")
                        .push(form(body).get("token").cloned().unwrap_or_default());
                    (200, "", String::new())
                }
                _ => (404, "", String::new()),
            }
        });
        let keyring = Keyring::holding(None);
        let browser = Arc::new(HeldBrowser::default());
        let account = held_account(dir.path(), keyring.clone(), endpoints, browser.clone());
        let signing_in = tokio::spawn({
            let account = account.clone();
            async move { account.sign_in(std::future::pending()).await }
        });
        while browser.opened.lock().expect("the URL").is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        account.sign_out().await.expect("signed out");
        approve(&browser).await;
        let late = signing_in.await.expect("the sign-in task");

        assert!(matches!(late, Err(AccountError::SignInCanceled)), "{late:?}");
        assert_eq!(*revoked.lock().expect("the revocations"), ["stub-refresh"]);
        assert!(keyring.token.lock().await.is_none());
        assert!(matches!(*account.status().borrow(), AccountStatus::SignedOut));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sign_in_that_brings_no_refresh_token_leaves_the_earlier_one_as_it_was() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), Some(entitlement(Utc::now()))).await;
        let endpoints = cloud(|method, path| match (method, path) {
            ("POST", "/oauth/token") => (
                200,
                r#"{"access_token":"stub-access","token_type":"Bearer","expires_in":900}"#.to_owned(),
            ),
            _ => (404, String::new()),
        });
        let keyring = Keyring::holding(Some("earlier-refresh"));
        let browser = Arc::new(HeldBrowser::default());
        let account = held_account(dir.path(), keyring.clone(), endpoints, browser.clone());
        account.restore().await;
        let signing_in = tokio::spawn({
            let account = account.clone();
            async move { account.sign_in(std::future::pending()).await }
        });

        approve(&browser).await;
        let refused = signing_in.await.expect("the sign-in task");

        assert!(matches!(refused, Err(AccountError::Protocol(_))), "{refused:?}");
        assert_eq!(
            keyring
                .token
                .lock()
                .await
                .as_ref()
                .map(|token| token.expose_secret().to_owned())
                .as_deref(),
            Some("earlier-refresh")
        );
        assert!(signed_in(&account).entitlement.is_some());
    }

    const PRICING: &str = r#"{"country":"VN","on_sale":true,"education":{"open":false},"plans":[
        {"plan":"starter","cycle":"yearly","kind":"license","currency":"USD","amount":3900,"per_seat":false,
         "min_seats":1,"max_seats":1,"features":["data_rewind"],"discount_percent":0,"discounted_amount":3900,
         "discounted_total":3900},
        {"plan":"team","cycle":"yearly","kind":"license","currency":"USD","amount":12000,"per_seat":true,
         "min_seats":2,"max_seats":null,"features":["data_rewind","team_library"],"discount_percent":0,
         "discounted_amount":12000,"discounted_total":24000}]}"#;

    // A sign-in the server answered reads the catalog on its own; signed out, nothing is asked.
    #[tokio::test]
    async fn a_current_sign_in_reads_the_plan_catalog_while_the_account_runs() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        keep(dir.path(), None).await;
        let answer = format!(
            r#"{{"token":"{}","expires_at":"2026-11-12T00:00:00Z","refresh_after":"2026-10-30T00:00:00Z"}}"#,
            entitlement(Utc::now())
        );
        let endpoints = cloud(move |method, path| match (method, path) {
            ("POST", "/oauth/token") => (200, TOKENS.to_owned()),
            ("POST", "/v2/devices/dev_01k8d6wpggfd68tbhz818p4ww4/entitlement") => (200, answer.clone()),
            ("GET", "/v2/pricing") => (200, PRICING.to_owned()),
            _ => (404, String::new()),
        });
        let account = account_at(dir.path(), Keyring::holding(Some("refresh")), endpoints);
        let mut plans = account.plans();

        let running = tokio::spawn({
            let account = account.clone();
            async move { account.run().await }
        });
        let read = tokio::time::timeout(Duration::from_secs(20), plans.wait_for(Option::is_some)).await;
        running.abort();

        assert!(matches!(read, Ok(Ok(_))), "the catalog was not read");
        assert_eq!(account.plan_for("team_library").as_deref(), Some("team"));
    }

    #[tokio::test]
    async fn signed_out_the_plan_catalog_is_not_asked_for() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let asked = Arc::new(AtomicUsize::new(0));
        let endpoints = cloud({
            let asked = Arc::clone(&asked);
            move |_, _| {
                asked.fetch_add(1, Ordering::SeqCst);
                (404, String::new())
            }
        });
        let account = account_at(dir.path(), Keyring::holding(None), endpoints);

        let running = tokio::spawn({
            let account = account.clone();
            async move { account.run().await }
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        running.abort();

        assert_eq!(asked.load(Ordering::SeqCst), 0);
        assert_eq!(account.plan_for("team_library"), None);
    }

    // The catalog is asked for once, unsigned, and names the smallest plan that unlocks a feature.
    #[tokio::test]
    async fn the_plan_catalog_is_read_once_and_names_the_plan_that_unlocks_a_feature() {
        let dir = tempfile::tempdir().expect("a directory");
        let asked = Arc::new(AtomicUsize::new(0));
        let endpoints = cloud({
            let asked = Arc::clone(&asked);
            move |method, path| match (method, path) {
                ("GET", "/v2/pricing") => {
                    asked.fetch_add(1, Ordering::SeqCst);
                    (200, PRICING.to_owned())
                }
                _ => (404, String::new()),
            }
        });
        let account = account_at(dir.path(), Keyring::holding(None), endpoints);
        let before = account.plan_for("team_library");

        account.read_plans().await.expect("the catalog");
        account.read_plans().await.expect("the catalog kept");

        assert_eq!(before, None);
        assert_eq!(account.plan_for("team_library").as_deref(), Some("team"));
        assert_eq!(account.plan_for("data_rewind").as_deref(), Some("starter"));
        assert_eq!(account.plan_for("newer_feature"), None);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert!(account.plans().borrow().is_some());
    }
}
