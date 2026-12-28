//! What a person answers when an SSH server refuses the secret a saved connection came with.
//!
//! The ssh crate asks again by itself and knows nothing of the library, so the refused one would be tried first at
//! every later connect, and kept as the right one when the person chose to keep it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures::future::BoxFuture;
use secrecy::SecretString;
use tablepro_core::credentials::{
    CredentialPrompt, CredentialPrompter, PromptPurpose, PromptReason, PromptReply, SecretKind,
};
use tablepro_storage::{SavedConnection, SavedSshAuth};

/// The secrets a session sends again when it logs in again.
pub(crate) type HeldSecrets = Arc<Mutex<Vec<(SecretKind, SecretString)>>>;

/// Puts each answer in the place of the secret that was refused, for as long as the session lives.
#[derive(Clone)]
pub(crate) struct LoginPrompter {
    app: Arc<dyn CredentialPrompter>,
    saved: Arc<SavedConnection>,
    held: HeldSecrets,
    answers: Arc<Mutex<Answers>>,
}

#[derive(Default)]
struct Answers {
    /// The login is over, so nothing stores an answer any more.
    ended: bool,
    given: Vec<Answer>,
}

/// An answer the login went through with, and whether to store it.
pub(crate) struct Answer {
    pub kind: SecretKind,
    pub secret: SecretString,
    pub remember: bool,
}

impl LoginPrompter {
    pub(crate) fn new(app: Arc<dyn CredentialPrompter>, saved: SavedConnection, held: HeldSecrets) -> Self {
        Self {
            app,
            saved: Arc::new(saved),
            held,
            answers: Arc::default(),
        }
    }

    /// The last answer of each kind. Later questions offer to store nothing.
    pub(crate) fn end(&self) -> Vec<Answer> {
        let mut answers = held(&self.answers);
        answers.ended = true;
        std::mem::take(&mut answers.given)
    }

    /// The connection's own secret this question asks for again. A jump host has none stored, and names its own login.
    fn refused(&self, request: &CredentialPrompt) -> Option<SecretKind> {
        let auth = &self.saved.ssh.as_ref()?.auth;
        match (&request.purpose, auth) {
            (
                PromptPurpose::SshPassword {
                    reason: PromptReason::Rejected,
                },
                SavedSshAuth::Password,
            ) => {
                let own = self.saved.secret_target(SecretKind::SshPassword);
                let asked = request.target.as_str();
                // A connection with no user name logs in with the one of its SSH configuration.
                let is_own = asked == own || asked.rsplit_once('@').is_some_and(|(_, host)| host == own);
                is_own.then_some(SecretKind::SshPassword)
            }
            (
                PromptPurpose::SshPassphrase {
                    path,
                    reason: PromptReason::Rejected,
                },
                SavedSshAuth::PrivateKey {
                    path: Some(own),
                    has_passphrase: true,
                },
            ) => (path == own).then_some(SecretKind::SshPassphrase),
            _ => None,
        }
    }

    fn answered(&self, kind: SecretKind, secret: &SecretString, remember: bool) {
        put(&mut held(&self.held), kind, secret.clone());
        let mut answers = held(&self.answers);
        if !answers.ended {
            answers.given.retain(|answer| answer.kind != kind);
            answers.given.push(Answer {
                kind,
                secret: secret.clone(),
                remember,
            });
        }
    }
}

impl CredentialPrompter for LoginPrompter {
    fn prompt(&self, mut request: CredentialPrompt) -> BoxFuture<'static, PromptReply> {
        let Some(kind) = self.refused(&request) else {
            return self.app.prompt(request);
        };
        request.offer_remember = !held(&self.answers).ended;
        let this = self.clone();
        Box::pin(async move {
            let reply = this.app.prompt(request).await;
            if let PromptReply::Submitted { values, remember } = &reply
                && let Some(secret) = values.first()
            {
                this.answered(kind, secret, *remember);
            }
            reply
        })
    }
}

fn put(secrets: &mut Vec<(SecretKind, SecretString)>, kind: SecretKind, secret: SecretString) {
    secrets.retain(|(existing, _)| *existing != kind);
    secrets.push((kind, secret));
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use secrecy::ExposeSecret as _;
    use tablepro_storage::SavedSshConfig;
    use tablepro_test_support::FakePrompter;

    use super::*;

    fn saved(user: Option<&str>, auth: SavedSshAuth) -> SavedConnection {
        let mut saved = crate::library::blank(uuid::Uuid::new_v4());
        let mut ssh = SavedSshConfig::new("bastion", auth);
        ssh.username = user.map(str::to_owned);
        saved.ssh = Some(ssh);
        saved
    }

    fn password(target: &str, reason: PromptReason) -> CredentialPrompt {
        CredentialPrompt {
            purpose: PromptPurpose::SshPassword { reason },
            target: target.to_owned(),
            fields: Vec::new(),
            offer_remember: false,
        }
    }

    fn submitted(secret: &str, remember: bool) -> PromptReply {
        PromptReply::Submitted {
            values: vec![SecretString::from(secret)],
            remember,
        }
    }

    fn texts(answers: &[Answer]) -> Vec<(SecretKind, &str, bool)> {
        answers
            .iter()
            .map(|answer| (answer.kind, answer.secret.expose_secret(), answer.remember))
            .collect()
    }

    #[tokio::test]
    async fn the_last_answer_stands_for_the_one_refused() {
        let app = Arc::new(FakePrompter::new([
            submitted("wrong", true),
            submitted("right", false),
            submitted("later", true),
        ]));
        let held: HeldSecrets = Arc::new(Mutex::new(vec![(SecretKind::SshPassword, SecretString::from("typo"))]));
        let prompter = LoginPrompter::new(app.clone(), saved(Some("deploy"), SavedSshAuth::Password), held.clone());
        let ask = || prompter.prompt(password("deploy@bastion", PromptReason::Rejected));

        ask().await;
        ask().await;
        assert_eq!(texts(&prompter.end()), [(SecretKind::SshPassword, "right", false)]);
        ask().await;

        assert!(prompter.end().is_empty());
        let offers: Vec<_> = app.requests().iter().map(|request| request.offer_remember).collect();
        assert_eq!(offers, [true, true, false]);
        let held = held.lock().unwrap();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].1.expose_secret(), "later");
    }

    #[tokio::test]
    async fn a_question_about_another_secret_passes_through() {
        let key = |path: &str| PromptPurpose::SshPassphrase {
            path: PathBuf::from(path),
            reason: PromptReason::Rejected,
        };
        let with_key = SavedSshAuth::PrivateKey {
            path: Some(PathBuf::from("/keys/shop")),
            has_passphrase: true,
        };
        let mut other_key = password("deploy@bastion", PromptReason::Rejected);
        other_key.purpose = key("/keys/other");
        let mut own_key = other_key.clone();
        own_key.purpose = key("/keys/shop");
        let cases = [
            (
                SavedSshAuth::Password,
                password("deploy@jump", PromptReason::Rejected),
                None,
            ),
            (
                SavedSshAuth::Password,
                password("deploy@bastion", PromptReason::NotStored),
                None,
            ),
            (
                with_key.clone(),
                password("deploy@bastion", PromptReason::Rejected),
                None,
            ),
            (with_key.clone(), other_key, None),
            (with_key, own_key, Some(SecretKind::SshPassphrase)),
        ];
        for (auth, request, kept) in cases {
            let app = Arc::new(FakePrompter::new([submitted("typed", true)]));
            let prompter = LoginPrompter::new(app.clone(), saved(Some("deploy"), auth), HeldSecrets::default());

            prompter.prompt(request).await;

            assert_eq!(app.requests()[0].offer_remember, kept.is_some());
            assert_eq!(prompter.end().first().map(|answer| answer.kind), kept);
        }
    }

    #[tokio::test]
    async fn a_login_with_the_user_of_the_ssh_configuration_is_the_connections_own() {
        let app = Arc::new(FakePrompter::new([submitted("right", true)]));
        let prompter = LoginPrompter::new(app, saved(None, SavedSshAuth::Password), HeldSecrets::default());

        prompter.prompt(password("me@bastion", PromptReason::Rejected)).await;

        assert_eq!(texts(&prompter.end()), [(SecretKind::SshPassword, "right", true)]);
    }
}
