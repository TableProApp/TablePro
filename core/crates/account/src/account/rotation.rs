use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use tokio::sync::{MutexGuard, watch};

use super::session::{Call, Session};
use super::{Account, Server, SignOutCause, server_calls};
use crate::account_error::AccountError;
use crate::account_file::{self, AccountFile};
use crate::oauth::Tokens;
use crate::token_vault::RefreshTokenVault;

// How long a quit waits for a refresh in flight, on top of what it already waits for: one takes well under a second,
// and a server that has not answered by then is not worth holding the quit for.
pub const CLOSE_LIMIT: Duration = Duration::from_secs(2);

// How many of the keyring's tokens one refresh follows while other copies of the app keep replacing them.
const TURNS: usize = 4;

// What a refresh left, once the keyring had its turn.
pub(super) enum Rotated {
    Kept {
        tokens: Tokens,
        // What the keyring holds of this sign-in now.
        saved: Option<SecretString>,
        // The refresh spent another copy's token, so only the access token says whose sign-in it is.
        taken: bool,
    },
    // Another copy put a newer token in the keyring while the server answered. The answer is dropped unused.
    Superseded,
    // Another copy signed out meanwhile.
    Ended,
}

// What the keyring holds, against the token this run last saw there.
enum Found {
    // Nothing newer than this run's own token.
    Unchanged,
    Other(SecretString),
    SignedOut,
}

// Counts the refreshes that have no answer or have not kept it yet, for `close`.
struct InFlight(watch::Sender<usize>);

impl InFlight {
    fn new(count: &watch::Sender<usize>) -> Self {
        count.send_modify(|running| *running += 1);
        Self(count.clone())
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.send_modify(|running| *running -= 1);
    }
}

impl Account {
    // Every hold of the session starts here. A caller dropped during its refresh left it running, and what it brought
    // is taken first, so no one presents the token it spent.
    pub(super) async fn session(&self) -> MutexGuard<'_, Session> {
        let mut session = self.inner.session.lock().await;
        if session.rotating.is_some()
            && let Err(error) = self.rotated(&mut session).await
        {
            tracing::debug!(code = error.code(), %error, "a refresh its caller left failed");
        }
        session
    }

    // For a quit: no refresh starts from now on, and the one in flight gets `within` to end. False when it did not.
    pub async fn close(&self, within: Duration) -> bool {
        self.inner.closing.store(true, Ordering::SeqCst);
        let mut running = self.inner.refreshing.subscribe();
        let ended = tokio::time::timeout(within, running.wait_for(|running| *running == 0)).await;
        if ended.is_err() {
            tracing::warn!("the app quits with an account refresh unanswered");
        }
        ended.is_ok()
    }

    // Resolves once a token refresh runs, or once none does, for an app whose system would suspend it halfway.
    pub async fn refresh_running(&self, running: bool) {
        let mut refreshes = self.inner.refreshing.subscribe();
        // The sender is this account's own, so the wait ends only as asked.
        let _ = refreshes.wait_for(|count| (*count > 0) == running).await;
    }

    pub(super) async fn refresh_tokens(&self, session: &mut Session) -> Result<SecretString, AccountError> {
        let mut refused: Option<SecretString> = None;
        for _ in 0..TURNS {
            let held = session.refresh.clone().ok_or(AccountError::SignedOut)?;
            let (refresh, taken) = match self.found(session).await {
                Found::Unchanged => (held, false),
                Found::Other(other) => (other, true),
                Found::SignedOut => return Err(self.ended_elsewhere(session)),
            };
            // No other copy has a newer one than the token the server refused.
            if same(refused.as_ref(), Some(&refresh)) {
                return Err(AccountError::SignedOut);
            }
            match self.rotate(session, refresh.clone(), taken).await {
                Err(AccountError::SignedOut) if refused.is_none() && session.refresh.is_some() => {
                    refused = Some(refresh);
                }
                Ok(None) => {}
                Ok(Some(access)) => return Ok(access),
                Err(error) => return Err(error),
            }
        }
        Err(AccountError::Unreachable(
            "other copies of the app kept replacing the sign-in".to_owned(),
        ))
    }

    // Before a step-up's tokens replace the sign-in: a token another copy put in the keyring is taken first, which
    // tells whose it is. One the server refuses can be replaced.
    pub(super) async fn follow_keyring(&self, session: &mut Session) -> Result<(), AccountError> {
        match self.found(session).await {
            Found::Unchanged => Ok(()),
            Found::SignedOut => Err(self.ended_elsewhere(session)),
            Found::Other(_) => match self.access(session, true).await {
                Err(AccountError::SignedOut) if session.refresh.is_some() => Ok(()),
                answered => answered.map(drop),
            },
        }
    }

    // The keyring holds another copy's sign-in: this run's was never saved, or that copy switched accounts since.
    pub(super) async fn kept_is_anothers(&self, session: &Session) -> bool {
        if session.refresh.is_none() || (session.saved.is_some() && !self.file_is_anothers(session).await) {
            return false;
        }
        match self.current().vault.load_refresh_token().await {
            Ok(kept) => kept.is_some() && !same(kept.as_ref(), session.saved.as_ref()),
            Err(_) => false,
        }
    }

    pub(super) async fn file_is_anothers(&self, session: &Session) -> bool {
        match account_file::read(&self.inner.settings.account_file).await {
            Ok(Some(file)) => of_another_account(&file, session.account_id.as_deref()),
            _ => false,
        }
    }

    // A sign-in no keyring took is this run's alone, whatever the keyring holds. One that does not answer leaves this
    // run its own token too.
    async fn found(&self, session: &Session) -> Found {
        if session.saved.is_none() {
            return Found::Unchanged;
        }
        let path = &self.inner.settings.account_file;
        match self.current().vault.load_refresh_token().await {
            Ok(kept) if same(kept.as_ref(), session.saved.as_ref()) => Found::Unchanged,
            Ok(Some(other)) => Found::Other(other),
            Ok(None) if signed_out_elsewhere(path, session.account_id.as_deref()).await => Found::SignedOut,
            Ok(None) => Found::Unchanged,
            Err(error) => {
                tracing::warn!(code = error.code(), %error, "the keyring was not read before a refresh");
                Found::Unchanged
            }
        }
    }

    // The keyring and the account file are the other copy's now, so only this run forgets the sign-in.
    fn ended_elsewhere(&self, session: &mut Session) -> AccountError {
        tracing::info!("another copy of the app ended this sign-in or replaced it");
        self.signed_out(session);
        let _ = self.inner.sign_outs.send(SignOutCause::OtherCopy);
        AccountError::SignedOut
    }

    // The server spends the refresh token as it answers, so from the request until the keyring holds the next one the
    // work is a task of its own: a caller dropped meanwhile, as a pass is at a quit, loses none of it.
    async fn rotate(
        &self,
        session: &mut Session,
        refresh: SecretString,
        taken: bool,
    ) -> Result<Option<SecretString>, AccountError> {
        // Counted before `closing` is read, or `close` could see none while this one starts.
        let in_flight = InFlight::new(&self.inner.refreshing);
        if self.inner.closing.load(Ordering::SeqCst) {
            return Err(AccountError::Unreachable("the app is quitting".to_owned()));
        }
        let server = self.current();
        let path = self.inner.settings.account_file.clone();
        let account_id = session.account_id.clone();
        let saved = match taken {
            true => Some(refresh.clone()),
            false => session.saved.clone(),
        };
        session.rotating = Some(tokio::spawn(async move {
            let _in_flight = in_flight;
            let mut tokens = server.connection()?.oauth.refresh(&refresh).await?;
            let Some(next) = tokens.refresh.clone() else {
                // Not rotated, so the token sent is still the one to hold.
                tokens.refresh = Some(refresh);
                return Ok(Rotated::Kept { tokens, saved, taken });
            };
            let vault = server.vault.as_ref();
            let saved = match vault.load_refresh_token().await {
                Ok(None) if saved.is_some() && signed_out_elsewhere(&path, account_id.as_deref()).await => {
                    return Ok(Rotated::Ended);
                }
                Ok(kept) if kept.is_none() || same(kept.as_ref(), saved.as_ref()) => {
                    let saved = keep(vault, &next, saved).await;
                    if same(saved.as_ref(), Some(&next)) {
                        retag(&server, &path, &refresh, &next).await;
                    }
                    saved
                }
                // The server gives one replacement to every copy that asks in time.
                Ok(kept) if same(kept.as_ref(), Some(&next)) => kept,
                Ok(_) if saved.is_none() => None,
                Ok(_) => return Ok(Rotated::Superseded),
                // Written unread, it could replace a newer token. The next refresh saves the sign-in.
                Err(error) => {
                    tracing::warn!(code = error.code(), %error, "the keyring was not read after a refresh");
                    saved
                }
            };
            Ok(Rotated::Kept { tokens, saved, taken })
        }));
        self.rotated(session).await
    }

    // The answer of the session's refresh, None when the keyring's token is to be used instead. Dropped while it
    // waits, it leaves the refresh for the next hold.
    async fn rotated(&self, session: &mut Session) -> Result<Option<SecretString>, AccountError> {
        let Some(rotating) = session.rotating.as_mut() else {
            return Err(AccountError::SignedOut);
        };
        let answered = rotating
            .await
            .unwrap_or_else(|error| Err(AccountError::Unreachable(format!("the refresh ended early: {error}"))));
        session.rotating = None;
        let (tokens, saved, taken) = match session.answered(Call::Token, answered)? {
            Rotated::Kept { tokens, saved, taken } => (tokens, saved, taken),
            Rotated::Superseded => return Ok(None),
            Rotated::Ended => return Err(self.ended_elsewhere(session)),
        };
        if taken
            && let Some(account_id) = &session.account_id
            && server_calls::subject_check(&tokens.access, account_id).is_err()
        {
            return Err(self.ended_elsewhere(session));
        }
        // A rotated refresh token is kept whatever the access token turns out to be, or the sign-in would be lost.
        session.saved = saved;
        let access = tokens.access.clone();
        self.hold_tokens(session, tokens);
        if let Err(error) = server_calls::audience_check(&self.current(), &access) {
            session.access = None;
            return Err(error);
        }
        Ok(Some(access))
    }
}

pub(super) fn same(one: Option<&SecretString>, other: Option<&SecretString>) -> bool {
    one.map(ExposeSecret::expose_secret) == other.map(ExposeSecret::expose_secret)
}

// An empty keyring alone does not say it: a store that failed, or something that is not TablePro, empties it too. A
// sign-out takes the account file first.
async fn signed_out_elsewhere(path: &Path, account_id: Option<&str>) -> bool {
    match account_file::read(path).await {
        Ok(None) => true,
        Ok(Some(file)) => file.offline_only || of_another_account(&file, account_id),
        Err(_) => false,
    }
}

fn of_another_account(file: &AccountFile, account_id: Option<&str>) -> bool {
    matches!((account_id, &file.account_id), (Some(ours), Some(theirs)) if ours != theirs)
}

// Gives back what the keyring then holds: the token, or nothing when it refused it, so the sign-in lasts until the app
// quits or a later refresh saves it.
pub(super) async fn keep(
    vault: &dyn RefreshTokenVault,
    refresh: &SecretString,
    saved: Option<SecretString>,
) -> Option<SecretString> {
    let Err(error) = vault.store_refresh_token(refresh).await else {
        return Some(refresh.clone());
    };
    tracing::warn!(
        code = error.code(),
        %error,
        "no keyring took the account's sign-in; it lasts until the app quits"
    );
    // A rotated token presented again revokes the whole family.
    match vault.delete_refresh_token().await {
        Ok(()) => None,
        Err(_) => saved,
    }
}

// The kept issuer's and license's tag is keyed with the refresh token, so it follows each rotation. A file the spent
// token did not tag is another process's, and stays untrusted.
async fn retag(server: &Arc<Server>, path: &Path, spent: &SecretString, next: &SecretString) {
    if !server.is_company() {
        return;
    }
    let file = match account_file::read(path).await {
        Ok(Some(file)) if server_calls::tag_matches(&file, spent, &server.api) => file,
        _ => return,
    };
    let tagged = AccountFile {
        trust_tag: Some(server_calls::trust_tag(next, &server.api, &file)),
        ..file
    };
    if let Err(error) = account_file::write(path, &tagged).await {
        tracing::warn!(code = error.code(), %error, "the account file was not written");
    }
}
