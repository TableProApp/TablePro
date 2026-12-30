use std::collections::HashMap;

use chrono::{DateTime, TimeDelta, Utc};
use secrecy::SecretString;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::ACCESS_TOKEN_MARGIN;
use super::rotation::{Rotated, same};
use super::server_state::Licensed;
use crate::account_error::AccountError;
use crate::sign_in_method::SignInMethod;

#[derive(Default)]
pub(super) struct Session {
    pub(super) refresh: Option<SecretString>,
    // On the wall clock: Instant stops while the machine sleeps, so a token would outlive its expiry.
    pub(super) access: Option<(SecretString, DateTime<Utc>)>,
    pub(super) device_id: Option<String>,
    // The account the sign-in is of: its last entitlement's, or what /v2/me answered.
    pub(super) account_id: Option<String>,
    // The refresh token this run last saw in the keyring as this sign-in's; None when no keyring took one.
    pub(super) saved: Option<SecretString>,
    // A refresh with no answer yet. It outlives the caller that started it.
    pub(super) rotating: Option<JoinHandle<Result<Rotated, AccountError>>>,
    // Until when each call a 429 answered waits, by its Retry-After, on the wall clock as the access token's expiry is.
    pub(super) held: HashMap<Call, DateTime<Utc>>,
    // A company server's license and keys, once verified.
    pub(super) licensed: Option<Licensed>,
    // The OAuth issuer a company server's sign-in came from.
    pub(super) issuer: Option<String>,
    // Set by each sign-in and each restore, in this process only: a bearer says which one it is of.
    pub(super) id: Option<String>,
    // When a call a bearer needs found the server out of reach, and why, until such a call gets an answer.
    pub(super) unanswered: Option<(Instant, String)>,
    // The install ID the device row was registered with; None for a row registered without one.
    pub(super) registered_install: Option<String>,
    // The last access token's `auth_method`; None until this run has one.
    pub(super) method: Option<SignInMethod>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Call {
    Token,
    Register,
    Entitlement,
    License,
    Keys,
    Discovery,
    LicenseKey,
    Profile,
    Devices,
    RemoveDevice,
    Share,
    // Rate limited apart from the other share calls on the server, so its 429 holds only further creates.
    ShareCreate,
    TeamMembers,
}

impl Session {
    // Whether the next launch finds this sign-in.
    pub(super) fn remembered(&self) -> bool {
        self.saved.is_some() && same(self.saved.as_ref(), self.refresh.as_ref())
    }

    // Until a 429's Retry-After passes, the call answers the 429 again without a request.
    pub(super) fn waited(&self, call: Call) -> Result<(), AccountError> {
        let now = Utc::now();
        match self.held.get(&call) {
            Some(until) if *until > now => Err(AccountError::RateLimited {
                retry_after: Some((*until - now).to_std().unwrap_or_default()),
            }),
            _ => Ok(()),
        }
    }

    pub(super) fn answered<T>(&mut self, call: Call, answer: Result<T, AccountError>) -> Result<T, AccountError> {
        match &answer {
            Err(AccountError::RateLimited {
                retry_after: Some(retry_after),
            }) => {
                let until = TimeDelta::from_std(*retry_after)
                    .ok()
                    .and_then(|wait| Utc::now().checked_add_signed(wait))
                    .unwrap_or(DateTime::<Utc>::MAX_UTC);
                self.held.insert(call, until);
            }
            // The API no longer takes the access token, whatever its expiry says, so the next call refreshes it.
            Err(AccountError::Refused { status: 401, .. }) => self.access = None,
            _ => {}
        }
        // A bearer's calls reach the token endpoint and, for a company server, its discovery, license and keys, which
        // can be another host than the API.
        if matches!(call, Call::Token | Call::Discovery | Call::License | Call::Keys) {
            self.unanswered = match &answer {
                Err(AccountError::Unreachable(detail)) => Some((Instant::now(), detail.clone())),
                _ => None,
            };
        }
        answer
    }

    // A call a bearer needs that found the server out of reach after `asked`, while the caller waited for the session.
    pub(super) fn unanswered_since(&self, asked: Instant) -> Option<AccountError> {
        self.unanswered
            .as_ref()
            .filter(|(at, _)| *at >= asked)
            .map(|(_, detail)| AccountError::Unreachable(detail.clone()))
    }

    pub(super) fn fresh_access(&self) -> Option<&SecretString> {
        self.access
            .as_ref()
            .filter(|(_, until)| *until > Utc::now() + ACCESS_TOKEN_MARGIN)
            .map(|(access, _)| access)
    }
}
