use std::sync::atomic::Ordering;
use std::time::Duration;

use chrono::Utc;
use secrecy::ExposeSecret as _;
use tablepro_cloud_api::StepUpChallenge;

use super::server_state::Server;
use super::session::Session;
use super::{Account, SignOutCause, server_calls};
use crate::account_error::AccountError;
use crate::account_settings::Redirect;
use crate::browser::WebAuthenticationError;
use crate::loopback::{ExpectedIssuer, Loopback, callback};
use crate::oauth::{OAuth, Tokens};

// The server forgets an unanswered sign-in after 10 minutes.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);

// `POST /v2/devices`' refusal of a sign-in bound to another row than the one it would register (core ADR 0097).
pub(super) const SIGN_IN_ELSEWHERE: &str = "sign_in_elsewhere";

// Only a sign-out that comes while one is read is held for the reader.
pub(super) const SIGN_OUT_BACKLOG: usize = 16;

impl Account {
    // An error after the code exchange leaves the account signed in, with the problem in its status. `cancelled`
    // ends only the wait for the browser: once the code is back, the tokens it brings are stored whatever happens.
    pub async fn sign_in(&self, cancelled: impl Future<Output = ()> + Send) -> Result<(), AccountError> {
        let attempt = self.inner.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        let mut cancelled = std::pin::pin!(cancelled);
        // A slow company server's discovery holds the session, so a cancel ends it too, and no page opens.
        let discovering = async {
            let mut session = self.inner.session.lock().await;
            self.connection(&mut session, true).await
        };
        let server = tokio::select! {
            connected = discovering => connected?,
            () = &mut cancelled => return Err(AccountError::SignInCanceled),
        };
        let oauth = &server.connection()?.oauth;
        let issuer = server.expected_issuer()?;
        let tokens = match self.inner.settings.client.redirect {
            Redirect::Loopback => self.browser_sign_in(oauth, &issuer, None, &mut cancelled).await?,
            Redirect::Scheme(scheme) => self.web_sign_in(oauth, &issuer, scheme, None, &mut cancelled).await?,
        };
        self.commit_sign_in(attempt, &server, tokens).await
    }

    pub(super) async fn browser_sign_in(
        &self,
        oauth: &OAuth,
        issuer: &ExpectedIssuer,
        step_up: Option<&StepUpChallenge>,
        cancelled: impl Future<Output = ()> + Send,
    ) -> Result<Tokens, AccountError> {
        let loopback = Loopback::bind()
            .await
            .map_err(|error| AccountError::Protocol(format!("no loopback port: {error}")))?;
        let authorization = oauth.authorization(loopback.redirect_uri(), &self.inner.settings.device, step_up)?;
        self.inner
            .browser
            .open(&authorization.url)
            .await
            .map_err(AccountError::Browser)?;
        let waiting = loopback.wait(authorization.state.secret(), &self.inner.settings.callback_page);
        let callback = tokio::select! {
            waited = tokio::time::timeout(SIGN_IN_TIMEOUT, waiting) => waited,
            () = cancelled => return Err(AccountError::SignInCanceled),
        };
        let code = callback.map_err(|_| AccountError::SignInTimedOut)?.code_for(issuer)?;
        // The browser can come back after the organization's values stopped the account.
        self.reachable()?;
        oauth.exchange_code(code, authorization).await
    }

    // RFC 8252 section 7.1: the platform's session comes back with the URL the server redirected to.
    pub(super) async fn web_sign_in(
        &self,
        oauth: &OAuth,
        issuer: &ExpectedIssuer,
        scheme: &str,
        step_up: Option<&StepUpChallenge>,
        cancelled: impl Future<Output = ()> + Send,
    ) -> Result<Tokens, AccountError> {
        let authenticator = self
            .inner
            .web_authenticator
            .clone()
            .ok_or_else(|| AccountError::Browser("the app gave no web authenticator".to_owned()))?;
        let redirect_uri = format!("{scheme}:{}", Redirect::CALLBACK_PATH);
        let authorization = oauth.authorization(redirect_uri, &self.inner.settings.device, step_up)?;
        let waiting = authenticator.authenticate(&authorization.url, scheme);
        let answered = tokio::select! {
            waited = tokio::time::timeout(SIGN_IN_TIMEOUT, waiting) => waited,
            () = cancelled => return Err(AccountError::SignInCanceled),
        };
        let url = answered
            .map_err(|_| AccountError::SignInTimedOut)?
            .map_err(|error| match error {
                WebAuthenticationError::Canceled => AccountError::SignInCanceled,
                WebAuthenticationError::Failed(detail) => AccountError::Browser(detail),
            })?;
        if url.scheme() != scheme || url.path() != Redirect::CALLBACK_PATH {
            return Err(AccountError::Protocol(
                "the sign-in came back to another address".to_owned(),
            ));
        }
        let answered = callback(url.query().unwrap_or_default(), authorization.state.secret())
            .ok_or_else(|| AccountError::Protocol("the sign-in came back for another request".to_owned()))?;
        let code = answered.code_for(issuer)?;
        // The browser can come back after the organization's values stopped the account.
        self.reachable()?;
        oauth.exchange_code(code, authorization).await
    }

    // Only the latest sign-in, sign-out or server change counts: tokens that come back for an attempt a later one
    // superseded are revoked, never adopted. Nothing replaces a working sign-in until the new one has a refresh token.
    pub(super) async fn commit_sign_in(
        &self,
        attempt: u64,
        server: &Server,
        tokens: Tokens,
    ) -> Result<(), AccountError> {
        self.reachable()?;
        let Some(refresh) = tokens.refresh.clone().filter(|token| !token.expose_secret().is_empty()) else {
            return Err(AccountError::Protocol("the sign-in gave no refresh token".to_owned()));
        };
        let connection = server.connection()?;
        let oauth = &connection.oauth;
        if let Err(error) = server_calls::audience_check(server, &tokens.access) {
            if let Err(revoked) = oauth.revoke(&refresh).await {
                tracing::warn!(code = revoked.code(), error = %revoked, "a sign-in for another API was not revoked");
            }
            return Err(error);
        }
        let mut session = self.inner.session.lock().await;
        // The values may have stopped the server while another call held the session.
        self.reachable()?;
        if self.inner.attempts.load(Ordering::SeqCst) != attempt {
            if let Err(error) = oauth.revoke(&refresh).await {
                tracing::warn!(code = error.code(), %error, "a superseded sign-in was not revoked");
            }
            return Err(AccountError::SignInCanceled);
        }
        // A sign-in over another, such as to switch accounts, ends the first one's token family, at the issuer that
        // gave it.
        if let Some(previous) = session.refresh.take()
            && server_calls::same_issuer(&session, server).is_ok()
            && let Err(error) = oauth.revoke(&previous).await
        {
            tracing::warn!(code = error.code(), %error, "the previous sign-in was not revoked");
        }
        *session = Session {
            issuer: connection
                .discovered
                .as_ref()
                .map(|discovered| discovered.issuer.clone()),
            id: Some(new_session_id()),
            ..Session::default()
        };
        self.adopt(&mut session, tokens).await;
        self.write_file(&session, None).await;
        self.publish(&session, None, None);
        tracing::info!(remembered = session.remembered, "signed in to the TablePro account");
        let fetched = self.fetch_entitlement(&mut session).await;
        self.settle(&mut session, fetched).await
    }

    // Signs out locally even when the revocation fails, which the error then says.
    pub async fn sign_out(&self) -> Result<(), AccountError> {
        let mut session = self.inner.session.lock().await;
        self.inner.attempts.fetch_add(1, Ordering::SeqCst);
        let revoked = self.revoke(&mut session).await;
        self.forget(&mut session, SignOutCause::Requested).await;
        tracing::info!("signed out of the TablePro account");
        revoked
    }

    // At the issuer that gave the sign-in.
    async fn revoke(&self, session: &mut Session) -> Result<(), AccountError> {
        let Some(refresh) = session.refresh.clone() else {
            return Ok(());
        };
        let server = self.connection(session, false).await?;
        server_calls::same_issuer(session, &server)?;
        server.connection()?.oauth.revoke(&refresh).await
    }

    // The sign-in is bound to another row than this install's, as when two OS users of this machine shared one and the
    // other took it, and a sign-in never moves between rows. It ends, keeping the data, and the next sign-in gets a row
    // of its own (core ADR 0097).
    pub(super) async fn sign_in_elsewhere(&self, session: &mut Session) -> AccountError {
        tracing::info!("the sign-in is bound to another device row than this install's, so it ends");
        if let Err(error) = self.revoke(session).await {
            tracing::warn!(code = error.code(), %error, "the sign-in bound to another row was not revoked");
        }
        AccountError::SignedOut
    }
}

// 128 random bits as hex.
pub(super) fn new_session_id() -> String {
    use aws_lc_rs::rand::SecureRandom as _;
    let mut bytes = [0u8; 16];
    if aws_lc_rs::rand::SystemRandom::new().fill(&mut bytes).is_err() {
        // The time and process still tell this sign-in from the last one.
        let nanos = Utc::now().timestamp_nanos_opt().unwrap_or_default();
        bytes = ((i128::from(nanos) << 32) | i128::from(std::process::id())).to_be_bytes();
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
