use std::sync::Arc;
use std::sync::atomic::Ordering;

use aws_lc_rs::hmac;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, AUTHORIZATION};
use secrecy::{ExposeSecret as _, SecretString};
use serde::Deserialize;
use tablepro_cloud_api::{ApiError, rate_limited, read_capped, refusal, schema_mismatch};
use tokio::time::Instant;

use super::{AccessToken, Account, Call, Licensed, Server, Session, SignOutCause, SignedInAs, Trust};
use crate::account_error::{AccountError, answer};
use crate::account_file::{self, AccountFile};
use crate::account_settings::SignInKey;
use crate::account_status::{AccountStatus, EntitlementProblem};
use crate::entitlement::EntitlementError;
use crate::entitlement_keys::EntitlementKeys;
use crate::license::{License, LicenseError};
use crate::license_keys::LicenseKeys;
use crate::server::{
    self, Choice, ServerError, ServerKind, ServerSettings, choice_file, loopback_http_allowed, parse_origin,
    write_choice,
};

// A license is a few kilobytes and a JWKS lists two keys.
const LICENSE_LIMIT: usize = 64 * 1024;
const JWKS_LIMIT: usize = 64 * 1024;
// The Mac's entitlement file holds one token.
const LEGACY_LIMIT: u64 = 64 * 1024;

#[derive(Deserialize)]
struct LicenseAnswer {
    license: String,
}

impl Account {
    // A company server's endpoints, from this run's discovery, found again when `fresh`. The session must be held, so
    // the server changes under no other call.
    pub(super) async fn connection(&self, session: &mut Session, fresh: bool) -> Result<Arc<Server>, AccountError> {
        self.reachable()?;
        let server = self.current();
        if !server.is_company() || (server.connection.is_some() && !fresh) {
            return Ok(server);
        }
        session.waited(Call::Discovery)?;
        let found = server::discover(&self.inner.http, &server.target.origin, loopback_http_allowed()).await;
        let discovered = session.answered(Call::Discovery, found)?;
        self.reachable()?;
        let connected = Arc::new(server.discovered(self.inner.settings.client, &self.inner.http, discovered)?);
        self.inner.server.send_replace(connected.clone());
        Ok(connected)
    }

    // The person's pick: a company server's API origin, or None for the organization's server or tablepro.app. A
    // server other than the one signed in to signs out of that one first; the same one keeps the sign-in.
    pub async fn choose_server(&self, url: Option<&str>) -> Result<(), AccountError> {
        if !matches!(self.inner.settings.server, ServerSettings::Resolved(_)) {
            return Err(ServerError::Managed.into());
        }
        self.reachable()?;
        let loopback = loopback_http_allowed();
        let chosen = url.map(|text| parse_origin(text, loopback)).transpose()?;
        let mut session = self.inner.session.lock().await;
        let current = self.current();
        // The values the host passed last, so a profile installed since the launch holds the person to its server.
        let policy = self.policy();
        if !current.target.others_allowed || !server::resolve(&policy, None, loopback).others_allowed {
            return Err(ServerError::Managed.into());
        }
        let target = server::resolve(&policy, chosen.as_deref(), loopback);
        // Checked again under the session, before the candidate hears anything: a refused source names no server.
        if self.is_held() || !policy.allows_server(&target.origin) {
            return Err(ServerError::Managed.into());
        }
        let discovered = match target.kind {
            // A candidate's 429 is the person's to see; it holds back nothing the current server does.
            ServerKind::Company => Some(server::discover(&self.inner.http, &target.origin, loopback).await?),
            ServerKind::Production | ServerKind::Development => None,
        };
        // Values read during the discovery may hold the person elsewhere by now.
        if self.is_held() || !self.policy().allows_server(&target.origin) {
            return Err(ServerError::Managed.into());
        }
        let path = choice_file(&self.inner.settings.account_file);
        write_choice(&path, &Choice { chosen: chosen.clone() }).await?;
        let next = Server::build(
            &self.inner.settings,
            &self.inner.http,
            self.inner.vaults.as_ref(),
            target,
            chosen,
            discovered,
        )?;
        self.inner.attempts.fetch_add(1, Ordering::SeqCst);
        if next.target.origin != current.target.origin {
            if let Some(refresh) = session.refresh.clone() {
                // A run that started offline has not found the previous server's endpoints yet.
                let revoked = match self.connection(&mut session, false).await {
                    Ok(previous) if same_issuer(&session, &previous).is_err() => {
                        Err(ServerError::Mismatch("issuer").into())
                    }
                    Ok(previous) => match previous.connection() {
                        Ok(connection) => connection.oauth.revoke(&refresh).await,
                        Err(error) => Err(error),
                    },
                    Err(error) => Err(error),
                };
                if let Err(error) = revoked {
                    tracing::warn!(code = error.code(), %error, "the previous server's sign-in was not revoked");
                }
            }
            self.forget(&mut session, SignOutCause::ServerChanged).await;
        }
        tracing::info!(
            production = next.target.kind == ServerKind::Production,
            "chose the account server"
        );
        {
            // The choice is written and the old sign-in gone, so a server values read since then refuse still takes
            // over, and the account calls it no more until the next launch.
            let _switching = self.switching();
            if !self.policy().allows_server(&next.target.origin) {
                self.hold();
            }
            self.inner.server.send_replace(Arc::new(next));
        }
        self.inner.status.send_modify(|_| {});
        Ok(())
    }

    // GET /v2/license, then the JWKS it admits (core ADR 0044, How an app trusts a customer's server).
    pub(super) async fn fetch_license(&self, session: &mut Session, keys: &LicenseKeys) -> Result<(), AccountError> {
        session.waited(Call::License)?;
        let access = self.access(session, false).await?;
        // After the token: a run that restored offline finds the server's endpoints there.
        let server = self.current();
        let fetched = self.license_token(&server.api, &access).await;
        let token = session.answered(Call::License, fetched)?;
        let license = Arc::new(License::verify(&token, keys, &server.target.origin, Utc::now())?);
        // The license applies before the keys come, so a JWKS that fails to load never keeps what it took away.
        if let Some(licensed) = session.licensed.as_mut() {
            licensed.license = license.clone();
            self.relicense(session).await;
        }
        let jwks_uri = server
            .connection()?
            .discovered
            .as_ref()
            .map(|discovered| discovered.jwks_uri.clone())
            .ok_or_else(|| ServerError::NotTablePro(server.target.origin.clone(), "no jwks_uri".to_owned()))?;
        self.reachable()?;
        session.waited(Call::Keys)?;
        let fetched = self.jwks(&jwks_uri).await;
        let jwks = session.answered(Call::Keys, fetched)?;
        let keys = EntitlementKeys::from_jwks(jwks.as_bytes())
            .map_err(|error| ServerError::NotTablePro(server.target.origin.clone(), error.to_string()))?;
        session.licensed = Some(Licensed { license, keys, jwks });
        Ok(())
    }

    // By hand, not through the generated client, so a server that sends more than a license is cut off.
    async fn license_token(&self, api: &str, access: &SecretString) -> Result<String, AccountError> {
        let response = answer(
            self.inner
                .http
                .get(format!("{api}/license"))
                .header(ACCEPT, "application/json")
                .header(AUTHORIZATION, format!("Bearer {}", access.expose_secret())),
        )
        .await?;
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS {
            return Err(rate_limited(response.headers()).into());
        }
        let body = read_capped(response, LICENSE_LIMIT).await?;
        if !status.is_success() {
            return Err(match refusal(status.as_u16(), &body) {
                ApiError::Refused { code, .. } if code == "license_not_installed" => LicenseError::NotInstalled.into(),
                other => other.into(),
            });
        }
        serde_json::from_slice::<LicenseAnswer>(&body)
            .map(|answer| answer.license)
            .map_err(|error| AccountError::Protocol(schema_mismatch(&error)))
    }

    async fn jwks(&self, uri: &str) -> Result<String, AccountError> {
        let response = answer(self.inner.http.get(uri).header(ACCEPT, "application/json")).await?;
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS {
            return Err(rate_limited(response.headers()).into());
        }
        if status.is_server_error() {
            return Err(AccountError::Refused {
                status: status.as_u16(),
                code: "unavailable".to_owned(),
                detail: format!("{uri} answered HTTP {}", status.as_u16()),
            });
        }
        if !status.is_success() {
            return Err(ServerError::NotTablePro(uri.to_owned(), format!("HTTP {}", status.as_u16())).into());
        }
        let body = read_capped(response, JWKS_LIMIT).await?;
        String::from_utf8(body).map_err(|_| AccountError::Protocol("the JWKS is not UTF-8".to_owned()))
    }

    // The license and keys a company server gave last time, checked again now: a key revoked since admits nothing.
    // The caller has checked the file's tag.
    pub(super) fn licensed_from(&self, file: &AccountFile) -> Result<Option<Licensed>, AccountError> {
        let server = self.current();
        let Trust::Licensed(keys) = &server.trust else {
            return Ok(None);
        };
        let (Some(token), Some(jwks)) = (file.license.as_deref(), file.entitlement_keys.as_deref()) else {
            return Ok(None);
        };
        let license = License::verify(token, keys, &server.target.origin, Utc::now())?;
        let keys = EntitlementKeys::from_jwks(jwks.as_bytes())
            .map_err(|error| ServerError::NotTablePro(server.target.origin.clone(), error.to_string()))?;
        Ok(Some(Licensed {
            license: Arc::new(license),
            keys,
            jwks: jwks.to_owned(),
        }))
    }

    // A license just verified applies at once to the entitlement held, before the next one comes, and is kept.
    pub(super) async fn relicense(&self, session: &mut Session) {
        let held = match &*self.inner.status.borrow() {
            AccountStatus::SignedIn(signed_in) => Some((
                signed_in.entitlement.as_ref().map(|it| it.token().to_owned()),
                signed_in.problem.clone(),
            )),
            AccountStatus::SignedOut | AccountStatus::Offline(_) => None,
        };
        let Some((token, problem)) = held else {
            return;
        };
        let (entitlement, expired) = match token.as_deref() {
            Some(token) => self.kept(session, token),
            None => (None, None),
        };
        self.write_file(session, entitlement.as_ref().map(|it| it.token().to_owned()))
            .await;
        self.publish(session, entitlement, expired.or(problem));
    }

    // A company server's API is read only once its license verified (core ADR 0044): what an unlicensed server
    // answers could be anything, of any size.
    pub(super) async fn vouched(&self, session: &mut Session) -> Result<(), AccountError> {
        let server = self.current();
        let Trust::Licensed(keys) = &server.trust else {
            return Ok(());
        };
        if session.licensed.is_some() {
            return Ok(());
        }
        self.fetch_license(session, keys).await?;
        self.relicense(session).await;
        Ok(())
    }

    // A bearer for the app's own /v2 calls, such as the Team Library's, refreshed first when it is about to end. One
    // asked for while another call found the server out of reach takes that answer when it would call the server too,
    // rather than wait as long again behind it (E2E S14).
    pub async fn access_token(&self) -> Result<AccessToken, AccountError> {
        let asked = Instant::now();
        let mut session = self.inner.session.lock().await;
        let taken = match session.unanswered_since(asked) {
            Some(unanswered) if !self.bearer_at_hand(&session) => Err(unanswered),
            _ => match self.vouched(&mut session).await {
                Ok(()) => self.access(&mut session, false).await,
                Err(error) => Err(error),
            },
        };
        let token = self.ended_by(&mut session, taken).await?;
        let of = self.signed_in_as_in(&session);
        Ok(AccessToken {
            token,
            api: of.api,
            origin: of.origin,
            account_id: of.account_id,
            device_id: of.device_id,
            session_id: of.session_id,
            sign_in: of.sign_in,
        })
    }

    // A bearer this run holds for a server it has vouched for, which needs no call.
    fn bearer_at_hand(&self, session: &Session) -> bool {
        let vouched = !matches!(self.current().trust, Trust::Licensed(_)) || session.licensed.is_some();
        vouched && session.fresh_access().is_some()
    }

    // With no call, and once a published status names the account and the device no wait for a call in flight, so sync
    // opens the sign-in's state file at once while a refresh still waits on an unreachable server. Before that, as while
    // the run restores the sign-in or a refresh registers the device, it reads the session once that call is done. Each
    // call sync then makes takes `access_token`, which vouches for a company server first.
    pub async fn signed_in_as(&self) -> Result<SignedInAs, AccountError> {
        self.reachable()?;
        let held = self.held_sign_in().clone();
        if let Some(held) = held.filter(|held| held.account_id.is_some() && held.device_id.is_some()) {
            return Ok(held);
        }
        let session = self.inner.session.lock().await;
        if session.refresh.is_none() {
            return Err(AccountError::SignedOut);
        }
        Ok(self.signed_in_as_in(&session))
    }

    pub(super) fn signed_in_as_in(&self, session: &Session) -> SignedInAs {
        let server = self.current();
        SignedInAs {
            api: server.api.clone(),
            origin: server.target.origin.clone(),
            account_id: session.account_id.clone(),
            device_id: session.device_id.clone(),
            session_id: session.id.clone(),
            sign_in: SignInKey::of(&server.api, &self.inner.settings.account_file).key,
        }
    }

    // The account's HTTP client, so the app's own /v2 calls share its connections and its User-Agent.
    pub fn http_client(&self) -> reqwest::Client {
        self.inner.http.clone()
    }

    // The API answered 401 to this token, so the next call refreshes it, whatever its expiry says.
    pub async fn access_token_rejected(&self, token: &SecretString) {
        let mut session = self.inner.session.lock().await;
        if session
            .access
            .as_ref()
            .is_some_and(|(held, _)| held.expose_secret() == token.expose_secret())
        {
            session.access = None;
        }
    }

    // TablePro Sync answered `device_removed` to this token: the row was removed, so the sign-in ends as it does when
    // the account's own calls meet `device_revoked`. An answer to an earlier sign-in's token ends nothing.
    pub async fn device_removed(&self, token: &SecretString) {
        let mut session = self.inner.session.lock().await;
        let held = session
            .access
            .as_ref()
            .is_some_and(|(held, _)| held.expose_secret() == token.expose_secret());
        if held && session.refresh.is_some() {
            tracing::info!("the server removed this device's row");
            self.forget(&mut session, SignOutCause::DeviceRevoked).await;
        }
    }

    // A Mac's license key from before accounts, traded for a sign-in on tablepro.app (api.md, Legacy key exchange). A
    // company server never sees one.
    pub async fn use_license_key(&self, key: &SecretString) -> Result<(), AccountError> {
        let attempt = self.inner.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        let (server, install) = {
            let mut session = self.inner.session.lock().await;
            session.waited(Call::LicenseKey)?;
            let server = self.connection(&mut session, false).await?;
            if server.is_company() {
                return Err(ServerError::Unsupported("a license key").into());
            }
            // The exchange registers the device, so it names the row this install's registration will find.
            let install = self.takes_install_ids(&mut session).await?;
            (server, install.then(|| self.inner.settings.install_id.clone()))
        };
        let settings = &self.inner.settings;
        let exchanged = server
            .connection()?
            .oauth
            .exchange_license_key(key, &settings.machine_id, install.as_ref(), &settings.device)
            .await;
        let tokens = self.inner.session.lock().await.answered(Call::LicenseKey, exchanged)?;
        tracing::info!("exchanged a license key for a sign-in");
        self.commit_sign_in(attempt, &server, tokens).await
    }

    // The Mac kept its entitlement in Account/entitlement.jwt and its refresh token in the Keychain. With no
    // account.json yet, they sign this run in as they were, with the device the entitlement names, so nothing
    // registers again. True when signed in.
    pub(super) async fn adopt_legacy(&self, session: &mut Session) -> bool {
        let Some(path) = self.inner.settings.legacy_entitlement_file.clone() else {
            return false;
        };
        if self.current().target.kind == ServerKind::Company {
            return false;
        }
        // The Mac was signed in whenever the Keychain held the token, with or without an entitlement file.
        let token = read_legacy(&path).await;
        let refresh = match self.current().vault.load_refresh_token().await {
            Ok(Some(refresh)) => refresh,
            Ok(None) => {
                return match token {
                    Some(token) => self.adopt_offline_file(session, &path, &token).await,
                    None => false,
                };
            }
            Err(error) => {
                tracing::warn!(
                    code = error.code(),
                    %error,
                    "the keyring gave no account sign-in, so the Mac's entitlement waits for the next run"
                );
                return false;
            }
        };
        *session = Session {
            refresh: Some(refresh),
            remembered: true,
            id: Some(super::new_session_id()),
            ..Session::default()
        };
        let (entitlement, problem) = match token
            .as_deref()
            .map(|token| (token, self.verify(session, token, Utc::now())))
        {
            None => (None, None),
            Some((_, Ok(entitlement))) => (Some(entitlement), None),
            Some((token, Err(AccountError::Entitlement(EntitlementError::Expired(at))))) => {
                (self.lapsed(session, token, at), Some(EntitlementProblem::Expired))
            }
            Some((_, Err(error))) => {
                tracing::info!(
                    code = error.code(),
                    %error,
                    "the Mac's entitlement is not this machine's, so the device registers again"
                );
                (None, None)
            }
        };
        if let Some(entitlement) = &entitlement {
            session.device_id = Some(entitlement.claims().dev.clone());
            session.account_id = Some(entitlement.claims().sub.clone());
        }
        let file = self.file_for(session, entitlement.as_ref().map(|it| it.token().to_owned()));
        // Until account.json holds the sign-in, the old file is the only thing that opens the Keychain next launch.
        match account_file::write(&self.inner.settings.account_file, &file).await {
            Ok(()) => remove_legacy(&path).await,
            Err(error) => tracing::warn!(
                code = error.code(),
                %error,
                "the account file was not written, so the Mac's entitlement stays"
            ),
        }
        tracing::info!(device = session.device_id.is_some(), "adopted the Mac's sign-in");
        self.publish(session, entitlement, problem);
        true
    }

    // With no sign-in, the Mac kept an imported offline file in the same place. One that still verifies for this
    // machine becomes the account file's offline file; anything else is a sign-in that ended.
    async fn adopt_offline_file(&self, session: &mut Session, path: &std::path::Path, token: &str) -> bool {
        let offline = self
            .verify(session, token, Utc::now())
            .ok()
            .filter(|entitlement| entitlement.claims().offline);
        let Some(entitlement) = offline else {
            remove_legacy(path).await;
            return false;
        };
        let file = AccountFile {
            account_id: Some(entitlement.claims().sub.clone()),
            entitlement: Some(token.to_owned()),
            offline_only: true,
            server: Some(self.current().api.clone()),
            ..AccountFile::default()
        };
        match account_file::write(&self.inner.settings.account_file, &file).await {
            Ok(()) => remove_legacy(path).await,
            Err(error) => tracing::warn!(
                code = error.code(),
                %error,
                "the account file was not written, so the Mac's offline file stays"
            ),
        }
        *session = Session::default();
        tracing::info!("adopted the Mac's offline file");
        self.inner
            .status
            .send_replace(AccountStatus::Offline(Box::new(entitlement)));
        true
    }

    // An account file of a server this run does not sign in to, as when the organization named another: its token
    // goes from the keyring and the run starts signed out.
    pub(super) async fn leave_other_server(&self, session: &mut Session, api: &str) {
        let vault = self
            .inner
            .vaults
            .vault(&SignInKey::of(api, &self.inner.settings.account_file));
        if let Err(error) = vault.delete_refresh_token().await {
            tracing::warn!(code = error.code(), %error, "the other server's sign-in was not removed from the keyring");
        }
        if let Err(error) = account_file::remove(&self.inner.settings.account_file).await {
            tracing::warn!(code = error.code(), %error, "the account file was not removed");
        }
        self.signed_out(session);
        let _ = self.inner.sign_outs.send(SignOutCause::ServerChanged);
    }
}

// HMAC-SHA256 keyed with the refresh token, which only the platform's secret store holds, over a company sign-in's
// issuer, license and keys in the account file.
pub(super) fn trust_tag(refresh: &SecretString, api: &str, file: &AccountFile) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, refresh.expose_secret().as_bytes());
    URL_SAFE_NO_PAD.encode(hmac::sign(&key, &tagged(api, file)))
}

pub(super) fn tag_matches(file: &AccountFile, refresh: &SecretString, api: &str) -> bool {
    let Some(Ok(tag)) = file.trust_tag.as_deref().map(|tag| URL_SAFE_NO_PAD.decode(tag)) else {
        tracing::warn!(
            code = crate::account_error::ENTITLEMENT,
            "the account file's issuer and license are not this sign-in's, so a new sign-in or refresh replaces them"
        );
        return false;
    };
    let key = hmac::Key::new(hmac::HMAC_SHA256, refresh.expose_secret().as_bytes());
    let matches = hmac::verify(&key, &tagged(api, file), &tag).is_ok();
    if !matches {
        tracing::warn!(
            code = crate::account_error::ENTITLEMENT,
            "the account file's issuer and license are not this sign-in's, so a new sign-in or refresh replaces them"
        );
    }
    matches
}

fn tagged(api: &str, file: &AccountFile) -> Vec<u8> {
    [
        api,
        file.issuer.as_deref().unwrap_or_default(),
        file.license.as_deref().unwrap_or_default(),
        file.entitlement_keys.as_deref().unwrap_or_default(),
    ]
    .join("\0")
    .into_bytes()
}

// A company server's refresh token goes only to the issuer that gave it: one whose metadata names another since asks
// for a new sign-in.
pub(super) fn same_issuer(session: &Session, server: &Server) -> Result<(), AccountError> {
    if !server.is_company() {
        return Ok(());
    }
    let discovered = server
        .connection()?
        .discovered
        .as_ref()
        .map(|discovered| discovered.issuer.as_str());
    match (session.issuer.as_deref(), discovered) {
        (Some(pinned), Some(found)) if pinned == found => Ok(()),
        _ => Err(ServerError::Mismatch("issuer").into()),
    }
}

// tablepro-cloud's access tokens name the API they are for in `aud` (its api.md, OAuth). A company server whose
// metadata names another install's account server would otherwise be handed that install's tokens.
pub(super) fn audience_check(server: &Server, access: &SecretString) -> Result<(), AccountError> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Audience {
        One(String),
        Many(Vec<String>),
    }
    #[derive(Deserialize)]
    struct Claims {
        aud: Audience,
    }
    if !server.is_company() {
        return Ok(());
    }
    let origin = server.target.origin.as_str();
    match claims::<Claims>(access).map(|claims| claims.aud) {
        Some(Audience::One(aud)) if aud == origin => Ok(()),
        Some(Audience::Many(auds)) if auds.iter().any(|aud| aud == origin) => Ok(()),
        _ => Err(ServerError::Mismatch("access token audience").into()),
    }
}

// A step-up's tokens must be for the account signed in: the browser may hold another account's session. tablepro-cloud
// names the account in `sub` (its api.md, OAuth).
pub(super) fn subject_check(access: &SecretString, account_id: &str) -> Result<(), AccountError> {
    #[derive(Deserialize)]
    struct Claims {
        sub: String,
    }
    match claims::<Claims>(access) {
        Some(claims) if claims.sub == account_id => Ok(()),
        Some(_) => Err(AccountError::StepUpOtherAccount),
        None => Err(AccountError::Protocol(
            "the step-up's access token names no account".to_owned(),
        )),
    }
}

// Read without checking the signature: the token came straight from the token endpoint over TLS, and the API checks it.
fn claims<T: serde::de::DeserializeOwned>(access: &SecretString) -> Option<T> {
    access
        .expose_secret()
        .split('.')
        .nth(1)
        .and_then(|payload| URL_SAFE_NO_PAD.decode(payload).ok())
        .and_then(|json| serde_json::from_slice(&json).ok())
}

async fn read_legacy(path: &std::path::Path) -> Option<String> {
    let path = path.to_owned();
    let read = tokio::task::spawn_blocking(move || {
        use std::io::Read as _;
        let file = std::fs::File::open(&path)?;
        let mut text = String::new();
        file.take(LEGACY_LIMIT).read_to_string(&mut text)?;
        Ok::<_, std::io::Error>(text)
    })
    .await;
    match read {
        Ok(Ok(text)) => Some(text.trim().to_owned()).filter(|token| !token.is_empty()),
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => None,
        Ok(Err(error)) => {
            tracing::warn!(code = crate::account_error::STORAGE, %error, "the Mac's entitlement was not read");
            None
        }
        Err(error) => {
            tracing::warn!(code = crate::account_error::STORAGE, %error, "the Mac's entitlement was not read");
            None
        }
    }
}

// The account file is its one home from here.
async fn remove_legacy(path: &std::path::Path) {
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            tracing::warn!(code = crate::account_error::STORAGE, %error, "the Mac's entitlement was not removed")
        }
    }
}
