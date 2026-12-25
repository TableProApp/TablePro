//! Asking for the key of an encrypted file until one opens it.
//!
//! Only the open says whether a file needs a key, and only another open
//! says whether the one typed is right, so every connect the user waits
//! on goes through here.

use std::sync::Arc;

use secrecy::{ExposeSecret, SecretString};
use tablepro_core::credentials::{
    CredentialInteraction, CredentialPrompt, CredentialPrompter, PromptField, PromptPurpose, PromptReason, PromptReply,
    SecretKind,
};
use tablepro_core::{ConnectionWarning, DriverError, FileEndpoint, FileKey};
use tablepro_session::{
    ConnectError, ConnectRequest, Connector, CredentialSource, PendingSession, RefreshedRequest, RequestTarget,
};
use tablepro_storage::CredentialDemand;
use tokio_util::sync::CancellationToken;

/// Who words the question, and what becomes of the answer.
#[derive(Clone, Copy)]
pub(crate) enum KeyAsker<'a> {
    /// A saved connection, whose prompt offers to remember the key.
    Saved(&'a dyn CredentialSource),
    /// A connect with nothing saved to remember a key under, or whose
    /// dialog already says whether to.
    Prompt,
}

/// A connection that opened, with the last answer to a question about the
/// file's key. `None` when nothing was asked.
#[derive(Debug)]
pub(crate) struct KeyedConnection {
    pub pending: PendingSession,
    pub answer: Option<RefreshedRequest>,
}

/// Connect, asking for the file's key for as long as the file refuses the
/// one it is given. Only another failure, or the user cancelling, ends it
/// without a connection.
pub(crate) async fn establish_asking(
    connector: &dyn Connector,
    mut request: ConnectRequest,
    interaction: CredentialInteraction,
    cancel: &CancellationToken,
    asker: KeyAsker<'_>,
) -> Result<KeyedConnection, ConnectError> {
    let mut answer = None;
    loop {
        let refused = match connector
            .establish(request.clone(), interaction.clone(), cancel.clone())
            .await
        {
            Ok(pending) => return Ok(KeyedConnection { pending, answer }),
            Err(error) => error,
        };
        let (Some(reason), CredentialInteraction::Attended(prompter)) = (key_wanted(&refused), &interaction) else {
            return Err(refused);
        };
        let asking = async {
            match asker {
                KeyAsker::Saved(credentials) => {
                    let demand = CredentialDemand::reenter(SecretKind::DatabasePassword);
                    credentials.refresh(request, interaction.clone(), demand).await
                }
                KeyAsker::Prompt => ask(request, reason, prompter).await,
            }
        };
        // Dropping the question takes its dialog down with a cancelled connect.
        let answered = cancel
            .run_until_cancelled(asking)
            .await
            .ok_or(ConnectError::Cancelled)??;
        request = answered.request.clone();
        answer = Some(answered);
    }
}

/// Why the file's key is asked for, for a failure that a key fixes.
fn key_wanted(error: &ConnectError) -> Option<PromptReason> {
    match error {
        ConnectError::Driver(DriverError::FileKeyRequired { .. }) => Some(PromptReason::NotStored),
        ConnectError::Driver(DriverError::FileKeyRefused { .. }) => Some(PromptReason::Rejected),
        _ => None,
    }
}

async fn ask(
    mut request: ConnectRequest,
    reason: PromptReason,
    prompter: &Arc<dyn CredentialPrompter>,
) -> Result<RefreshedRequest, ConnectError> {
    if let RequestTarget::File(file) = &mut request.target {
        let prompt = CredentialPrompt {
            purpose: PromptPurpose::FileKey {
                path: file.path().to_path_buf(),
                reason,
            },
            target: file.path().display().to_string(),
            // The name core gives the field, which the prompt translates.
            fields: vec![PromptField {
                label: "Encryption key".to_owned(),
                secret: true,
            }],
            offer_remember: false,
        };
        let PromptReply::Submitted { values, .. } = prompter.prompt(prompt).await else {
            return Err(ConnectError::Cancelled);
        };
        let key = values.into_iter().next().ok_or(ConnectError::Cancelled)?;
        *file = file.clone().with_key(FileKey::given(key));
    }
    Ok(RefreshedRequest {
        request,
        remember: Vec::new(),
        typed: Vec::new(),
    })
}

/// The key `file` was given, typed in the form or at a question.
pub(crate) fn given_key(file: &FileEndpoint) -> Option<&SecretString> {
    file.key()
        .and_then(FileKey::as_given)
        .filter(|key| !key.expose_secret().is_empty())
}

/// The given key that opened `pending`'s file, or `None` when it opened
/// without one.
pub(crate) fn opening_key(pending: &PendingSession) -> Option<&SecretString> {
    match &pending.request().target {
        RequestTarget::File(file) if !is_key_unused(pending) => given_key(file),
        _ => None,
    }
}

fn is_key_unused(pending: &PendingSession) -> bool {
    pending
        .established()
        .connection
        .warnings()
        .contains(&ConnectionWarning::EncryptionKeyNotUsed)
}

/// What to tell the user about how a connection opened.
pub(crate) fn warning_text(warning: ConnectionWarning) -> String {
    match warning {
        ConnectionWarning::EncryptionKeyNotUsed => {
            crate::i18n::gettext("This file is not encrypted, so its encryption key was not used.")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tablepro_session::fakes::{FakeConnector, FakeEstablish};
    use tablepro_test_support::{ConnectionScript, FakePrompter, fake_db_path};

    use super::*;
    use crate::ui::credential_prompt::GtkCredentialPrompter;

    fn required() -> FakeEstablish {
        FakeEstablish::Fail(ConnectError::Driver(DriverError::FileKeyRequired {
            path: fake_db_path(),
        }))
    }

    fn refused() -> FakeEstablish {
        FakeEstablish::Fail(ConnectError::Driver(DriverError::FileKeyRefused {
            path: fake_db_path(),
        }))
    }

    fn opens() -> FakeEstablish {
        FakeEstablish::Connect(ConnectionScript::default())
    }

    fn typing(keys: &[&str]) -> Arc<FakePrompter> {
        Arc::new(FakePrompter::new(keys.iter().map(|key| PromptReply::Submitted {
            values: vec![SecretString::from(*key)],
            remember: false,
        })))
    }

    async fn connect(
        connector: &FakeConnector,
        prompter: Option<&Arc<FakePrompter>>,
    ) -> Result<KeyedConnection, ConnectError> {
        let interaction = match prompter {
            Some(prompter) => CredentialInteraction::Attended(prompter.clone()),
            None => CredentialInteraction::Unattended,
        };
        establish_asking(
            connector,
            FakeConnector::request().expect("a request"),
            interaction,
            &CancellationToken::new(),
            KeyAsker::Prompt,
        )
        .await
    }

    /// The key each connect was given, in order.
    fn keys(connector: &FakeConnector) -> Vec<Option<String>> {
        connector
            .calls()
            .iter()
            .map(|call| match &call.request.target {
                RequestTarget::File(file) => given_key(file).map(|key| key.expose_secret().to_owned()),
                RequestTarget::Network { .. } => panic!("expected a file"),
            })
            .collect()
    }

    #[tokio::test]
    async fn the_key_is_asked_for_until_one_opens_the_file() {
        let connector = FakeConnector::new([required(), refused(), refused(), opens()]);
        let prompter = typing(&["one", "two", "right"]);

        let connected = connect(&connector, Some(&prompter)).await.expect("a connection");

        assert_eq!(
            opening_key(&connected.pending).map(ExposeSecret::expose_secret),
            Some("right")
        );
        assert_eq!(
            keys(&connector),
            [
                None,
                Some("one".to_owned()),
                Some("two".to_owned()),
                Some("right".to_owned())
            ]
        );
        let reasons: Vec<PromptReason> = prompter
            .requests()
            .into_iter()
            .map(|asked| {
                assert!(!asked.offer_remember, "there is nothing to remember a key under");
                match asked.purpose {
                    PromptPurpose::FileKey { reason, .. } => reason,
                    other => panic!("asked for {other:?}"),
                }
            })
            .collect();
        assert_eq!(
            reasons,
            [PromptReason::NotStored, PromptReason::Rejected, PromptReason::Rejected]
        );
        let _closed = connected.pending.discard().await;
    }

    #[tokio::test]
    async fn cancelling_the_question_ends_the_connect() {
        let connector = FakeConnector::new([required(), refused(), opens()]);
        let prompter = Arc::new(FakePrompter::new([
            PromptReply::Submitted {
                values: vec![SecretString::from("wrong")],
                remember: false,
            },
            PromptReply::Cancelled,
        ]));

        let outcome = connect(&connector, Some(&prompter)).await;

        assert!(matches!(outcome, Err(ConnectError::Cancelled)), "{outcome:?}");
        assert_eq!(connector.calls().len(), 2);
    }

    #[tokio::test]
    async fn only_a_failure_a_key_fixes_asks_for_one() {
        let missing = || DriverError::FileNotFound { path: fake_db_path() };
        let connector = FakeConnector::new([required(), FakeEstablish::Fail(ConnectError::Driver(missing()))]);
        let prompter = typing(&["typed", "more"]);

        let outcome = connect(&connector, Some(&prompter)).await;

        assert!(
            matches!(outcome, Err(ConnectError::Driver(DriverError::FileNotFound { .. }))),
            "{outcome:?}"
        );
        assert_eq!(prompter.requests().len(), 1);
    }

    #[tokio::test]
    async fn with_nobody_to_ask_the_failure_is_returned() {
        let connector = FakeConnector::new([required()]);

        let outcome = connect(&connector, None).await;

        assert!(
            matches!(outcome, Err(ConnectError::Driver(DriverError::FileKeyRequired { .. }))),
            "{outcome:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_the_connect_takes_its_question_down() {
        let connector = FakeConnector::new([required()]);
        let (prompter, mut queue) = GtkCredentialPrompter::new();
        let cancel = CancellationToken::new();
        let connecting = establish_asking(
            &connector,
            FakeConnector::request().expect("a request"),
            CredentialInteraction::Attended(Arc::new(prompter)),
            &cancel,
            KeyAsker::Prompt,
        );
        let asking = async {
            let shown = queue.next().await.expect("the question");
            cancel.cancel();
            shown
        };

        let (outcome, shown) = tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(connecting, asking) })
            .await
            .expect("the cancel did not end the connect while it asked");

        assert!(matches!(outcome, Err(ConnectError::Cancelled)), "{outcome:?}");
        assert!(shown.reply.is_closed(), "the question is still waited on");
    }

    #[tokio::test]
    async fn a_typed_key_is_in_no_log_and_no_debug_output() {
        let lines = crate::test_support::LogLines::default();
        let _logging = tracing::subscriber::set_default(lines.subscriber(tracing::Level::TRACE));
        let connector = FakeConnector::new([required(), refused(), opens()]);
        let prompter = typing(&["hunter2-wrong", "hunter2"]);

        let connected = connect(&connector, Some(&prompter)).await.expect("a connection");

        let shown = format!("{connected:?} {:?} {:?}", connector.calls(), prompter.requests());
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(!lines.text().contains("hunter2"), "{}", lines.text());
        let _closed = connected.pending.discard().await;
    }
}
