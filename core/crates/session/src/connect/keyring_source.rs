use futures::future::BoxFuture;
use secrecy::SecretString;
use tablepro_core::credentials::{CredentialInteraction, SecretError, SecretKind, SecretSave};
use tablepro_core::{FileEndpoint, FileKey};
use tablepro_ssh::SshAuth;
use tablepro_storage::{CredentialDemand, KeyringCredentials, ResolvedSecret};

use super::store_secrets::store_secrets;
use super::{ConnectError, ConnectRequest, CredentialSource, RefreshedRequest, RequestTarget};

/// Every secret the request logs in with is read from the keyring again,
/// so a password fixed in Seahorse is the one the next attempt uses. The
/// key of an encrypted file is read by the driver, when the file needs it.
impl CredentialSource for KeyringCredentials {
    fn refresh(
        &self,
        request: ConnectRequest,
        interaction: CredentialInteraction,
        demand: CredentialDemand,
    ) -> BoxFuture<'static, Result<RefreshedRequest, ConnectError>> {
        let credentials = self.clone();
        Box::pin(async move {
            let mut request = request;
            let mut typed = Typed::default();
            let (login, ssh) = match &mut request.target {
                RequestTarget::File(file) => {
                    if request.driver.capabilities().opens_encrypted_files() {
                        let keyed = file_key(&credentials, file, &interaction, demand, &mut typed).await?;
                        *file = file.clone().with_key(keyed);
                    }
                    return Ok(RefreshedRequest {
                        request,
                        remember: typed.remember,
                        typed: typed.kinds,
                    });
                }
                RequestTarget::Network { credentials, ssh, .. } => (credentials, ssh),
            };
            if let Some(secret) = login.secret_mut() {
                let resolved = credentials
                    .resolve(SecretKind::DatabasePassword, Some(secret), &interaction, demand)
                    .await?;
                fill(secret, SecretKind::DatabasePassword, resolved, &mut typed);
            }
            if let Some(ssh) = ssh {
                match &mut ssh.auth {
                    SshAuth::Password { password } => {
                        let resolved = credentials
                            .resolve(SecretKind::SshPassword, Some(password), &interaction, demand)
                            .await?;
                        fill(password, SecretKind::SshPassword, resolved, &mut typed);
                    }
                    SshAuth::PrivateKey { passphrase, .. } => {
                        let resolved = credentials
                            .resolve(SecretKind::SshPassphrase, passphrase.as_ref(), &interaction, demand)
                            .await?;
                        if let Some(resolved) = resolved {
                            *passphrase = Some(typed.note(SecretKind::SshPassphrase, resolved));
                        }
                    }
                    SshAuth::Agent | SshAuth::KeyboardInteractive => {}
                }
            }
            Ok(RefreshedRequest {
                request,
                remember: typed.remember,
                typed: typed.kinds,
            })
        })
    }

    fn remember(&self, saves: Vec<SecretSave>) -> BoxFuture<'static, Vec<(SecretKind, SecretError)>> {
        let secrets = self.secrets().clone();
        let id = self.connection_id();
        Box::pin(async move { store_secrets(&*secrets, id, &saves).await })
    }
}

/// The key of a file is not read here: until the file is opened nothing
/// says whether it needs one, and reading the keyring may ask the user to
/// unlock it.
async fn file_key(
    credentials: &KeyringCredentials,
    file: &FileEndpoint,
    interaction: &CredentialInteraction,
    demand: CredentialDemand,
    typed: &mut Typed,
) -> Result<FileKey, ConnectError> {
    let kind = SecretKind::DatabasePassword;
    if demand.reenter == Some(kind)
        && let CredentialInteraction::Attended(prompter) = interaction
    {
        let asked = credentials.ask_for_file_key(file.path(), file.key(), prompter).await?;
        return Ok(FileKey::given(typed.note(kind, asked)));
    }
    Ok(match file.key() {
        Some(key) => key.clone(),
        None => FileKey::stored(credentials.secrets().clone(), credentials.connection_id()),
    })
}

/// What the user typed while one request was refreshed.
#[derive(Default)]
struct Typed {
    remember: Vec<SecretSave>,
    kinds: Vec<SecretKind>,
}

impl Typed {
    fn note(&mut self, kind: SecretKind, resolved: ResolvedSecret) -> SecretString {
        self.remember.extend(resolved.remember);
        if resolved.typed {
            self.kinds.push(kind);
        }
        resolved.secret
    }
}

fn fill(slot: &mut SecretString, kind: SecretKind, resolved: Option<ResolvedSecret>, typed: &mut Typed) {
    if let Some(resolved) = resolved {
        *slot = typed.note(kind, resolved);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use secrecy::ExposeSecret;
    use tablepro_core::credentials::{PromptPurpose, PromptReason, PromptReply, SecretVault as _};
    use tablepro_core::{AuthMode, DriverCapabilities, SafeModeLevel, TlsConfig, WorkspaceSettings};
    use tablepro_storage::SavedConnection;
    use tablepro_test_support::{ConnectionScript, FakeDriver, FakePrompter, FakeSecretVault, fake_db_path};
    use uuid::Uuid;

    use super::*;
    use crate::connect::ConnectionMetadata;

    const ID: Uuid = Uuid::from_u128(7);

    fn request(capabilities: &'static DriverCapabilities, key: Option<FileKey>) -> ConnectRequest {
        let file = FileEndpoint::open_existing(fake_db_path()).unwrap();
        ConnectRequest {
            metadata: ConnectionMetadata {
                id: ID,
                name: "app.db".to_owned(),
                driver_id: "fake".to_owned(),
            },
            driver: Arc::new(FakeDriver::connecting(capabilities, ConnectionScript::default())),
            target: RequestTarget::File(match key {
                Some(key) => file.with_key(key),
                None => file,
            }),
            workspace_settings: WorkspaceSettings::workspace(false),
            safe_mode: SafeModeLevel::Silent,
            connect_timeout: None,
            tls_not_used: false,
        }
    }

    fn saved() -> SavedConnection {
        SavedConnection {
            id: ID,
            name: "app.db".to_owned(),
            driver_id: "fake".to_owned(),
            host: String::new(),
            port: 0,
            database: fake_db_path().display().to_string(),
            username: String::new(),
            tls: TlsConfig::verify_full(),
            safe_mode: SafeModeLevel::Silent,
            external_access: tablepro_core::ExternalAccess::ReadOnly,
            ai_policy: tablepro_core::AiPolicy::Ask,
            query_timeout_secs: None,
            auth_mode: AuthMode::Password,
            ssh: None,
            last_opened_at: None,
            color: None,
            group_id: None,
            project_id: None,
            order: 0,
            tags: Vec::new(),
            icon: None,
            options: Default::default(),
            details: Default::default(),
            device: Default::default(),
            unknown: Default::default(),
        }
    }

    fn asking() -> CredentialDemand {
        CredentialDemand::reenter(SecretKind::DatabasePassword)
    }

    fn typing(key: &str) -> Arc<FakePrompter> {
        Arc::new(FakePrompter::new([PromptReply::Submitted {
            values: vec![SecretString::from(key)],
            remember: true,
        }]))
    }

    async fn refreshed(
        vault: &Arc<FakeSecretVault>,
        request: ConnectRequest,
        prompter: Option<&Arc<FakePrompter>>,
        demand: CredentialDemand,
    ) -> (Option<FileKey>, RefreshedRequest) {
        let interaction = match prompter {
            Some(prompter) => CredentialInteraction::Attended(prompter.clone()),
            None => CredentialInteraction::Unattended,
        };
        let refreshed = KeyringCredentials::for_saved(vault.clone(), &saved())
            .refresh(request, interaction, demand)
            .await
            .unwrap();
        let RequestTarget::File(file) = &refreshed.request.target else {
            panic!("expected a file");
        };
        (file.key().cloned(), refreshed)
    }

    #[tokio::test]
    async fn the_keyring_is_not_read_before_the_file_needs_a_key() {
        let vault = Arc::new(FakeSecretVault::new());
        let secret = SecretString::from("s3cret");
        vault
            .store(ID, SecretKind::DatabasePassword, &secret, "app.db")
            .await
            .unwrap();
        let stored = vault.calls().len();

        let (key, _) = refreshed(
            &vault,
            request(&FakeDriver::ENCRYPTED_FILE_CAPABILITIES, None),
            None,
            CredentialDemand::default(),
        )
        .await;

        assert_eq!(vault.calls().len(), stored, "the keyring was read");
        assert_eq!(key.unwrap().read().await.unwrap().expose_secret(), "s3cret");
    }

    #[tokio::test]
    async fn an_engine_without_encryption_is_given_no_key() {
        let vault = Arc::new(FakeSecretVault::new());

        let (key, _) = refreshed(
            &vault,
            request(&FakeDriver::FILE_CAPABILITIES, None),
            None,
            CredentialDemand::default(),
        )
        .await;

        assert_eq!(key, None);
    }

    #[tokio::test]
    async fn a_missing_key_is_asked_for_and_kept_as_the_password() {
        let vault = Arc::new(FakeSecretVault::new());
        let prompter = typing("typed");

        let (key, refreshed) = refreshed(
            &vault,
            request(&FakeDriver::ENCRYPTED_FILE_CAPABILITIES, None),
            Some(&prompter),
            asking(),
        )
        .await;

        assert_eq!(key.unwrap().as_given().unwrap().expose_secret(), "typed");
        assert_eq!(refreshed.typed, [SecretKind::DatabasePassword]);
        assert_eq!(refreshed.remember.len(), 1);
        assert_eq!(refreshed.remember[0].kind, SecretKind::DatabasePassword);
        assert_eq!(
            prompter.requests()[0].purpose,
            PromptPurpose::FileKey {
                path: fake_db_path(),
                reason: PromptReason::NotStored,
            }
        );
    }

    #[tokio::test]
    async fn a_key_that_was_refused_is_asked_for_again_as_wrong() {
        let vault = Arc::new(FakeSecretVault::new());
        let refused = FileKey::given(SecretString::from("wrong"));
        let prompter = typing("right");

        let (key, _) = refreshed(
            &vault,
            request(&FakeDriver::ENCRYPTED_FILE_CAPABILITIES, Some(refused)),
            Some(&prompter),
            asking(),
        )
        .await;

        assert_eq!(key.unwrap().as_given().unwrap().expose_secret(), "right");
        assert!(matches!(
            &prompter.requests()[0].purpose,
            PromptPurpose::FileKey {
                reason: PromptReason::Rejected,
                ..
            }
        ));
    }
}
