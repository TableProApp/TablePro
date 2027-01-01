use std::path::PathBuf;

use secrecy::SecretString;
use tablepro_core::credentials::CredentialInteraction;
use tablepro_core::{
    AuthMode, ConfigError, Credentials, DriverError, DriverRegistry, FileEndpoint, NetworkOptions, QueryTimeout,
    WorkspaceSettings,
};
use tablepro_ssh::{SshAuth, SshConfig, SshDestination};
use tablepro_storage::{CredentialDemand, SavedConnection, SavedSshAuth, SavedSshConfig, SshJumpAuth, SshJumpHost};

use super::{ConnectError, ConnectRequest, ConnectionMetadata, CredentialSource, RefreshedRequest, RequestTarget};

/// The request a saved connection makes, with its secrets read through
/// `credentials`.
///
/// The request is built with empty secrets and refreshed before it is
/// returned, so a saved login without its password can never reach a
/// driver: the credential source either fills it or fails.
pub async fn resolve_saved(
    saved: &SavedConnection,
    drivers: &DriverRegistry,
    credentials: &dyn CredentialSource,
    interaction: CredentialInteraction,
    demand: CredentialDemand,
) -> Result<RefreshedRequest, ConnectError> {
    let request = saved_request(saved, drivers)?;
    credentials.refresh(request, interaction, demand).await
}

fn saved_request(saved: &SavedConnection, drivers: &DriverRegistry) -> Result<ConnectRequest, ConnectError> {
    let driver = drivers
        .get(&saved.driver_id)
        .ok_or_else(|| ConnectError::UnknownDriver(saved.driver_id.clone()))?;
    // The file is on the SSH host, so opening the local path of the same name would open another database.
    if saved.ssh.as_ref().is_some_and(SavedSshConfig::opens_remote_file) {
        return Err(DriverError::from(ConfigError::RemoteFileOverSsh).into());
    }
    if saved.opens_elsewhere() {
        return Err(DriverError::from(ConfigError::DuckDbNotAFile).into());
    }
    if let Some(refused) = saved.refused_sign_in() {
        return Err(DriverError::from(refused).into());
    }
    let target = if driver.capabilities().is_file_based() {
        let endpoint = FileEndpoint::open_existing(PathBuf::from(&saved.database))
            .map_err(DriverError::from)?
            .allowing_file_access(saved.allows_file_access());
        RequestTarget::File(endpoint)
    } else {
        let endpoint = driver
            .capabilities()
            .network_endpoint(&saved.host, saved.port)
            .map_err(DriverError::from)?;
        let ssh = saved
            .ssh
            .as_ref()
            .filter(|ssh| ssh.enabled)
            .map(ssh_config)
            .transpose()
            .map_err(|problem| DriverError::from(tablepro_core::TransportError::Ssh(problem.into())))?;
        let credentials = match saved.login_mode() {
            AuthMode::Password => Credentials::Password {
                username: saved.username.clone(),
                password: SecretString::from(String::new()),
            },
            AuthMode::Kerberos => Credentials::Integrated,
            AuthMode::EntraToken => Credentials::AccessToken(SecretString::from(String::new())),
        };
        RequestTarget::Network {
            endpoint,
            ssh,
            credentials,
            database: Some(saved.database_to_open().to_owned())
                .filter(|name| !name.trim().is_empty() && !saved.opens_a_cluster_node()),
            tls: saved.tls.clone(),
            options: NetworkOptions {
                oracle: saved.oracle_login(),
                ..saved.options.clone()
            },
        }
    };
    // No app on the core asks before a read or for proof yet, so a level that does runs as Read-Only.
    let safe_mode = saved.safe_mode.enforced();
    Ok(ConnectRequest {
        metadata: ConnectionMetadata {
            id: saved.id,
            name: saved.name.clone(),
            driver_id: saved.driver_id.clone(),
        },
        driver,
        target,
        workspace_settings: WorkspaceSettings::workspace(safe_mode.blocks_writes())
            .with_editor_timeout(QueryTimeout::from_seconds(saved.query_timeout_secs)),
        safe_mode,
        connect_timeout: saved.connect_timeout(),
        tls_not_used: saved.goes_without_preferred_tls(),
    })
}

/// The OpenSSH configuration a saved SSH section describes, with no
/// secrets yet.
pub fn ssh_config(saved: &SavedSshConfig) -> Result<SshConfig, tablepro_core::SshDestinationProblem> {
    let destination = SshDestination::new(&saved.host, saved.port, saved.username.clone())?;
    let jump_hosts = saved
        .jump_hosts
        .iter()
        .map(jump_destination)
        .collect::<Result<_, _>>()?;
    let auth = match &saved.auth {
        // Both transports try the none method first, so a server that asks for nothing lets the tunnel in.
        SavedSshAuth::Agent | SavedSshAuth::None => SshAuth::Agent,
        SavedSshAuth::PrivateKey { path, .. } => SshAuth::PrivateKey {
            path: path.clone(),
            passphrase: None,
        },
        SavedSshAuth::Password => SshAuth::Password {
            password: SecretString::from(String::new()),
        },
        SavedSshAuth::KeyboardInteractive => SshAuth::KeyboardInteractive,
    };
    Ok(SshConfig {
        destination,
        jump_hosts,
        auth,
    })
}

// A hop with a key of its own is refused rather than signed in to with another key: -J takes only where a hop goes.
fn jump_destination(hop: &SshJumpHost) -> Result<SshDestination, tablepro_core::SshDestinationProblem> {
    if hop.auth == Some(SshJumpAuth::PrivateKey) {
        return Err(tablepro_core::SshDestinationProblem::JumpHostKey { host: hop.host.clone() });
    }
    SshDestination::new(&hop.host, hop.port, hop.username.clone())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use secrecy::ExposeSecret;
    use tablepro_core::credentials::{SecretKind, SecretVault};
    use tablepro_core::{
        ConnectionWarning, SafeModeLevel, SshDestinationPart, SshDestinationProblem, SshFailure, TlsConfig, TlsMode,
        TransportError,
    };
    use tablepro_storage::{KeyringCredentials, KeyringError};
    use tablepro_test_support::{ConnectionScript, FakeDriver, FakeSecretVault};
    use uuid::Uuid;

    use super::*;
    use crate::connect::NoStoredCredentials;
    use crate::fakes::FakeConnector;

    fn drivers() -> DriverRegistry {
        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(FakeDriver::connecting(
            &FakeDriver::NETWORK_CAPABILITIES,
            ConnectionScript::default(),
        )));
        drivers
    }

    fn saved(ssh: Option<SavedSshConfig>) -> SavedConnection {
        SavedConnection {
            id: Uuid::new_v4(),
            name: "Prod".to_owned(),
            driver_id: "fake".to_owned(),
            host: "db.example.com".to_owned(),
            port: 5432,
            database: "shop".to_owned(),
            username: "app".to_owned(),
            tls: TlsConfig::verify_full(),
            safe_mode: tablepro_core::SafeModeLevel::ReadOnly,
            external_access: tablepro_core::ExternalAccess::ReadOnly,
            ai_policy: tablepro_core::AiPolicy::Ask,
            query_timeout_secs: None,
            auth_mode: AuthMode::Password,
            ssh,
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

    fn bastion(auth: SavedSshAuth) -> SavedSshConfig {
        SavedSshConfig {
            port: Some(2222),
            username: Some("deploy".to_owned()),
            jump_hosts: SshJumpHost::parse_list("ops@jump1:2200,jump2"),
            ..SavedSshConfig::new("bastion.example.com", auth)
        }
    }

    async fn resolve_unattended(saved: &SavedConnection) -> Result<RefreshedRequest, ConnectError> {
        resolve_saved(
            saved,
            &drivers(),
            &NoStoredCredentials,
            CredentialInteraction::Unattended,
            CredentialDemand::default(),
        )
        .await
    }

    #[tokio::test]
    async fn the_saved_connect_timeout_bounds_the_connect_and_none_leaves_the_policy_alone() {
        let mut timed = saved(None);
        timed.set_connect_timeout_secs(Some(45));

        let request = resolve_unattended(&timed).await.unwrap().request;
        let plain = resolve_unattended(&saved(None)).await.unwrap().request;

        assert_eq!(request.connect_timeout, Some(std::time::Duration::from_secs(45)));
        assert_eq!(plain.connect_timeout, None);
    }

    #[tokio::test]
    async fn a_tunnel_switched_off_is_not_dialed_and_none_auth_tries_the_agent() {
        let mut off = saved(Some(bastion(SavedSshAuth::Agent)));
        if let Some(ssh) = off.ssh.as_mut() {
            ssh.enabled = false;
        }
        let none = saved(Some(bastion(SavedSshAuth::None)));

        let request = resolve_unattended(&off).await.unwrap().request;
        let RequestTarget::Network { ssh, .. } = request.target else {
            panic!("expected a network target");
        };
        assert!(ssh.is_none(), "a tunnel switched off was dialed");
        let request = resolve_unattended(&none).await.unwrap().request;
        let RequestTarget::Network { ssh: Some(ssh), .. } = request.target else {
            panic!("expected a network target over ssh");
        };
        assert!(matches!(ssh.auth, SshAuth::Agent));
    }

    #[tokio::test]
    async fn a_hop_with_its_own_key_and_a_remote_file_are_refused() {
        let mut keyed = saved(Some(bastion(SavedSshAuth::Agent)));
        let mut remote = saved(Some(bastion(SavedSshAuth::Agent)));
        if let Some(ssh) = keyed.ssh.as_mut() {
            ssh.jump_hosts[0].auth = Some(SshJumpAuth::PrivateKey);
        }
        if let Some(ssh) = remote.ssh.as_mut() {
            ssh.remote_file.path = Some("~/app.db".to_owned());
        }

        assert_eq!(
            resolve_unattended(&keyed).await.unwrap_err(),
            ConnectError::Driver(DriverError::Transport(TransportError::Ssh(
                SshFailure::InvalidDestination {
                    problem: SshDestinationProblem::JumpHostKey {
                        host: "jump1".to_owned()
                    }
                }
            )))
        );
        assert_eq!(
            resolve_unattended(&remote).await.unwrap_err(),
            ConnectError::Driver(DriverError::Config(ConfigError::RemoteFileOverSsh))
        );
    }

    #[tokio::test]
    async fn a_level_that_asks_for_more_than_this_app_can_runs_read_only() {
        for (level, runs) in [
            (SafeModeLevel::Silent, SafeModeLevel::Silent),
            (SafeModeLevel::Alert, SafeModeLevel::Alert),
            (SafeModeLevel::AlertFull, SafeModeLevel::ReadOnly),
            (SafeModeLevel::SafeMode, SafeModeLevel::ReadOnly),
            (SafeModeLevel::SafeModeFull, SafeModeLevel::ReadOnly),
        ] {
            let mut connection = saved(None);
            connection.safe_mode = level;

            let request = resolve_unattended(&connection).await.unwrap().request;

            assert_eq!(request.safe_mode, runs, "{level:?}");
            assert_eq!(
                request.workspace_settings.read_only,
                runs == SafeModeLevel::ReadOnly,
                "{level:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_saved_connection_resolves_with_its_stored_secrets() {
        let saved = saved(Some(bastion(SavedSshAuth::Password)));
        let vault = Arc::new(FakeSecretVault::new());
        vault
            .store(
                saved.id,
                SecretKind::DatabasePassword,
                &SecretString::from("db"),
                "label",
            )
            .await
            .unwrap();
        vault
            .store(saved.id, SecretKind::SshPassword, &SecretString::from("ssh"), "label")
            .await
            .unwrap();
        let credentials = KeyringCredentials::for_saved(vault, &saved);

        let refreshed = resolve_saved(
            &saved,
            &drivers(),
            &credentials,
            CredentialInteraction::Unattended,
            CredentialDemand::default(),
        )
        .await
        .unwrap();

        assert!(refreshed.typed.is_empty(), "{:?}", refreshed.typed);
        let request = refreshed.request;
        assert_eq!(request.metadata.id, saved.id);
        assert!(request.workspace_settings.read_only);
        let RequestTarget::Network {
            endpoint,
            ssh: Some(ssh),
            credentials: Credentials::Password { username, password },
            database,
            tls,
            options: _,
        } = request.target
        else {
            panic!("expected a network target over ssh with a password");
        };
        assert_eq!(endpoint.to_string(), "db.example.com:5432");
        assert_eq!(username, "app");
        assert_eq!(password.expose_secret(), "db");
        assert_eq!(database.as_deref(), Some("shop"));
        assert_eq!(tls, TlsConfig::verify_full());
        assert_eq!(ssh.destination.to_string(), "deploy@bastion.example.com:2222");
        let jumps: Vec<String> = ssh.jump_hosts.iter().map(ToString::to_string).collect();
        assert_eq!(jumps, ["ops@jump1:2200", "jump2"]);
        let SshAuth::Password { password } = ssh.auth else {
            panic!("expected ssh password auth");
        };
        assert_eq!(password.expose_secret(), "ssh");
    }

    #[tokio::test]
    async fn the_kinds_typed_into_a_prompt_are_reported() {
        use tablepro_core::credentials::PromptReply;
        use tablepro_test_support::FakePrompter;

        let saved = saved(Some(bastion(SavedSshAuth::Password)));
        let vault = Arc::new(FakeSecretVault::new());
        vault
            .store(
                saved.id,
                SecretKind::DatabasePassword,
                &SecretString::from("db"),
                "label",
            )
            .await
            .unwrap();
        let credentials = KeyringCredentials::for_saved(vault, &saved);
        let prompter = Arc::new(FakePrompter::new([PromptReply::Submitted {
            values: vec![SecretString::from("ssh")],
            remember: false,
        }]));

        let refreshed = resolve_saved(
            &saved,
            &drivers(),
            &credentials,
            CredentialInteraction::Attended(prompter),
            CredentialDemand::default(),
        )
        .await
        .unwrap();

        assert_eq!(refreshed.typed, [SecretKind::SshPassword]);
        assert!(refreshed.remember.is_empty());
    }

    #[tokio::test]
    async fn a_saved_password_that_is_not_stored_never_becomes_an_empty_login() {
        let saved = saved(None);
        let credentials = KeyringCredentials::for_saved(Arc::new(FakeSecretVault::new()), &saved);

        let refused = resolve_saved(
            &saved,
            &drivers(),
            &credentials,
            CredentialInteraction::Unattended,
            CredentialDemand::default(),
        )
        .await;

        assert_eq!(
            refused.unwrap_err(),
            ConnectError::Keyring(KeyringError::SecretNotStored {
                kind: SecretKind::DatabasePassword
            })
        );
    }

    #[tokio::test]
    async fn the_connection_query_timeout_reaches_the_session_settings() {
        let resolve = |seconds: Option<u32>| async move {
            let mut saved = saved(None);
            saved.query_timeout_secs = seconds;
            let vault = Arc::new(FakeSecretVault::new());
            vault
                .store(
                    saved.id,
                    SecretKind::DatabasePassword,
                    &SecretString::from("db"),
                    "label",
                )
                .await
                .unwrap();
            let credentials = KeyringCredentials::for_saved(vault, &saved);
            resolve_saved(
                &saved,
                &drivers(),
                &credentials,
                CredentialInteraction::Unattended,
                CredentialDemand::default(),
            )
            .await
            .unwrap()
            .request
            .workspace_settings
            .editor_timeout
        };

        assert_eq!(resolve(None).await, QueryTimeout::Preference);
        assert_eq!(resolve(Some(0)).await, QueryTimeout::Off);
        assert_eq!(
            resolve(Some(300)).await,
            QueryTimeout::After(std::time::Duration::from_secs(300))
        );
    }

    #[tokio::test]
    async fn an_unknown_driver_and_a_bad_host_are_reported() {
        let mut unknown = saved(None);
        unknown.driver_id = "oracle".to_owned();
        let mut blank = saved(None);
        blank.host = "  ".to_owned();
        let mut bad_ssh = saved(Some(bastion(SavedSshAuth::Agent)));
        if let Some(ssh) = bad_ssh.ssh.as_mut() {
            ssh.host = "-oProxyCommand=evil".to_owned();
        }
        let resolve = |saved: SavedConnection| async move {
            resolve_saved(
                &saved,
                &drivers(),
                &NoStoredCredentials,
                CredentialInteraction::Unattended,
                CredentialDemand::default(),
            )
            .await
        };

        assert_eq!(
            resolve(unknown).await.unwrap_err(),
            ConnectError::UnknownDriver("oracle".to_owned())
        );
        assert_eq!(
            resolve(blank).await.unwrap_err(),
            ConnectError::Driver(DriverError::Config(ConfigError::EmptyHost))
        );
        assert_eq!(
            resolve(bad_ssh).await.unwrap_err(),
            ConnectError::Driver(DriverError::Transport(TransportError::Ssh(
                SshFailure::InvalidDestination {
                    problem: SshDestinationProblem::LeadingDash {
                        part: SshDestinationPart::Host
                    }
                }
            )))
        );
    }

    #[tokio::test]
    async fn a_file_driver_opens_the_saved_path() {
        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(FakeDriver::connecting(
            &FakeDriver::FILE_CAPABILITIES,
            ConnectionScript::default(),
        )));
        let mut file = saved(None);
        file.database = "/srv/app.db".to_owned();

        let refreshed = resolve_saved(
            &file,
            &drivers,
            &NoStoredCredentials,
            CredentialInteraction::Unattended,
            CredentialDemand::default(),
        )
        .await
        .unwrap();

        let RequestTarget::File(endpoint) = refreshed.request.target else {
            panic!("a file driver resolved to a network target");
        };
        assert_eq!(endpoint.path(), std::path::Path::new("/srv/app.db"));
    }

    #[tokio::test]
    async fn a_file_reaches_other_files_only_when_the_connection_allows_it() {
        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(FakeDriver::connecting(
            &FakeDriver::FILE_CAPABILITIES,
            ConnectionScript::default(),
        )));
        let mut file = saved(None);
        file.database = "/srv/app.db".to_owned();
        let mut reaches = Vec::new();
        for allowed in [None, Some(false), Some(true)] {
            if let Some(allowed) = allowed {
                file.set_allows_file_access(allowed);
            }
            let refreshed = resolve_saved(
                &file,
                &drivers,
                &NoStoredCredentials,
                CredentialInteraction::Unattended,
                CredentialDemand::default(),
            )
            .await
            .unwrap();
            let RequestTarget::File(endpoint) = refreshed.request.target else {
                panic!("a file driver resolved to a network target");
            };
            reaches.push(endpoint.allows_file_access());
        }

        assert_eq!(reaches, [false, false, true]);
    }

    #[tokio::test]
    async fn a_file_on_the_ssh_host_is_refused_rather_than_opened_here() {
        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(FakeDriver::connecting(
            &FakeDriver::FILE_CAPABILITIES,
            ConnectionScript::default(),
        )));
        let mut remote = saved(Some(bastion(SavedSshAuth::Agent)));
        remote.database = "/srv/app.db".to_owned();
        if let Some(ssh) = remote.ssh.as_mut() {
            ssh.remote_file.path = Some("/srv/app.db".to_owned());
        }

        let refused = resolve_saved(
            &remote,
            &drivers,
            &NoStoredCredentials,
            CredentialInteraction::Unattended,
            CredentialDemand::default(),
        )
        .await
        .unwrap_err();

        assert_eq!(
            refused,
            ConnectError::Driver(DriverError::Config(ConfigError::RemoteFileOverSsh))
        );
    }

    #[test]
    fn duckdb_on_a_server_or_in_motherduck_is_refused_rather_than_opening_its_old_file() {
        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(
            FakeDriver::connecting(&FakeDriver::FILE_CAPABILITIES, ConnectionScript::default()).with_id("duckdb"),
        ));
        let requested = |mode: Option<&str>| {
            let mut duckdb = saved(None);
            duckdb.driver_id = "duckdb".to_owned();
            duckdb.database = tablepro_test_support::fake_db_path().display().to_string();
            if let Some(mode) = mode {
                let fields = &mut duckdb.details.additional_fields;
                fields.insert("duckdbMode".to_owned(), mode.to_owned());
            }
            saved_request(&duckdb, &drivers)
        };

        for mode in ["remote", "motherduck", "a mode to come"] {
            assert_eq!(
                requested(Some(mode)).err(),
                Some(ConnectError::Driver(DriverError::Config(ConfigError::DuckDbNotAFile))),
                "{mode}"
            );
        }
        for mode in [None, Some(""), Some("local")] {
            assert!(requested(mode).is_ok(), "{mode:?}");
        }
    }

    // Read through the store, as an app reads it: the record's own `database` stays beside the Mac's file it opens.
    #[test]
    fn a_local_duckdb_connection_from_the_mac_opens_the_mac_s_file() {
        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(
            FakeDriver::connecting(&FakeDriver::FILE_CAPABILITIES, ConnectionScript::default()).with_id("duckdb"),
        ));
        let root = tempfile::tempdir().unwrap();
        let store = tablepro_storage::ConnectionStore::new(&tablepro_storage::StoragePaths::under(
            root.path(),
            "tablepro-test",
            "app.tablepro.Test",
        ));
        let recorded = root.path().join("old.duckdb").display().to_string();
        let mac_file = root.path().join("sales.duckdb").display().to_string();

        for (database, mode) in [
            ("", None),
            (recorded.as_str(), Some("")),
            (recorded.as_str(), Some("local")),
        ] {
            let mut duckdb = saved(None);
            duckdb.driver_id = "duckdb".to_owned();
            duckdb.database = database.to_owned();
            let fields = &mut duckdb.details.additional_fields;
            fields.insert("duckdbFilePath".to_owned(), mac_file.clone());
            if let Some(mode) = mode {
                fields.insert("duckdbMode".to_owned(), mode.to_owned());
            }
            store.upsert_blocking(duckdb.clone()).unwrap();
            let loaded = store
                .load_blocking()
                .unwrap()
                .iter()
                .find(|held| held.id == duckdb.id)
                .cloned()
                .unwrap();

            let request = saved_request(&loaded, &drivers).unwrap();

            let RequestTarget::File(endpoint) = request.target else {
                panic!("a file driver resolved to a network target");
            };
            assert_eq!(
                endpoint.path().to_str(),
                Some(mac_file.as_str()),
                "{database:?} {mode:?}"
            );
            assert_eq!(loaded.recorded_database(), database, "{mode:?}");
        }
    }

    #[tokio::test]
    async fn a_token_connection_logs_in_with_the_stored_secret_as_its_token() {
        let mut token = saved(None);
        token.driver_id = "mssql".to_owned();
        token.set_login_mode(AuthMode::EntraToken);
        let vault = Arc::new(FakeSecretVault::new());
        vault
            .store(
                token.id,
                SecretKind::DatabasePassword,
                &SecretString::from("eyJ0.eyJh.c2ln"),
                "Sales",
            )
            .await
            .unwrap();
        let mut registry = DriverRegistry::new();
        registry.register(Arc::new(
            FakeDriver::connecting(&FakeDriver::NETWORK_CAPABILITIES, ConnectionScript::default()).with_id("mssql"),
        ));

        let resolved = resolve_saved(
            &token,
            &registry,
            &KeyringCredentials::for_saved(vault, &token),
            CredentialInteraction::Unattended,
            CredentialDemand::default(),
        )
        .await
        .unwrap();

        let RequestTarget::Network { credentials, .. } = resolved.request.target else {
            panic!("expected a server");
        };
        assert!(matches!(&credentials, Credentials::AccessToken(token) if token.expose_secret() == "eyJ0.eyJh.c2ln"));
    }

    fn named(driver: &'static str, field: (&str, &str)) -> (SavedConnection, DriverRegistry) {
        let mut connection = saved(None);
        driver.clone_into(&mut connection.driver_id);
        connection
            .details
            .additional_fields
            .insert(field.0.to_owned(), field.1.to_owned());
        connection.open_recorded_server(tablepro_storage::EngineNames::Core);
        let mut registry = DriverRegistry::new();
        registry.register(Arc::new(
            FakeDriver::connecting(&FakeDriver::NETWORK_CAPABILITIES, ConnectionScript::default()).with_id(driver),
        ));
        (connection, registry)
    }

    #[test]
    fn a_cluster_s_node_behind_a_tunnel_is_opened_on_its_only_database() {
        let (mut cluster, registry) = named("redis", ("redisMode", "cluster"));
        cluster.database = "3".to_owned();
        cluster.ssh = Some(bastion(SavedSshAuth::Agent));
        let mut alone = cluster.clone();
        alone.details.additional_fields.clear();
        let database = |saved: &SavedConnection| match saved_request(saved, &registry).unwrap().target {
            RequestTarget::Network { database, .. } => database,
            RequestTarget::File(_) => panic!("expected a server"),
        };

        assert_eq!(database(&cluster), None);
        assert_eq!(database(&alone).as_deref(), Some("3"));
    }

    #[test]
    fn oracle_warns_that_a_record_on_preferred_opened_without_tls_and_not_one_on_disabled() {
        let warnings = |mode| {
            let (mut oracle, registry) = named("oracle", ("note", ""));
            oracle.tls = TlsConfig::disabled();
            oracle.tls.mode = mode;
            oracle.open_recorded_server(tablepro_storage::EngineNames::Core);
            let request = saved_request(&oracle, &registry).unwrap();
            let RequestTarget::Network { tls, .. } = &request.target else {
                panic!("expected a server");
            };
            assert_eq!(tls.mode, TlsMode::Disable);
            let (pending, _) = FakeConnector::pending_session(request, ConnectionScript::default());
            pending.warnings()
        };

        assert_eq!(warnings(TlsMode::Prefer), [ConnectionWarning::TlsNotUsed]);
        assert_eq!(warnings(TlsMode::Disable), []);
    }

    #[tokio::test]
    async fn an_iam_sign_in_is_refused_without_a_password_and_uses_one_that_is_stored() {
        let (iam, registry) = named("postgres", ("awsAuth", "profile"));
        let vault = Arc::new(FakeSecretVault::new());
        let connect = || async {
            resolve_saved(
                &iam,
                &registry,
                &KeyringCredentials::for_saved(vault.clone(), &iam),
                CredentialInteraction::Unattended,
                CredentialDemand::default(),
            )
            .await
        };

        let refused = connect().await.unwrap_err();
        vault
            .store(
                iam.id,
                SecretKind::DatabasePassword,
                &SecretString::from("s3cret"),
                "Prod",
            )
            .await
            .unwrap();
        let stored = connect().await.unwrap();

        assert_eq!(
            refused,
            ConnectError::Driver(DriverError::Config(ConfigError::IamSignInUnsupported))
        );
        let RequestTarget::Network { credentials, .. } = stored.request.target else {
            panic!("expected a server");
        };
        assert!(matches!(&credentials, Credentials::Password { password, .. } if password.expose_secret() == "s3cret"));
    }

    #[tokio::test]
    async fn a_record_that_takes_no_login_asks_the_keyring_for_nothing() {
        let (open, registry) = named("kafka", ("kafkaSecurityProtocol", "PLAINTEXT"));

        let resolved = resolve_saved(
            &open,
            &registry,
            &KeyringCredentials::for_saved(Arc::new(FakeSecretVault::new()), &open),
            CredentialInteraction::Unattended,
            CredentialDemand::default(),
        )
        .await
        .unwrap();

        let RequestTarget::Network { credentials, .. } = resolved.request.target else {
            panic!("expected a server");
        };
        assert!(
            matches!(&credentials, Credentials::Password { username, password } if username.is_empty() && password.expose_secret().is_empty())
        );
    }

    #[test]
    fn a_mongodb_connection_that_signs_in_with_aws_is_refused_before_it_is_dialed() {
        let (aws, registry) = named("mongodb", ("mongoAuthMechanism", "MONGODB-AWS"));

        assert_eq!(
            saved_request(&aws, &registry).unwrap_err(),
            ConnectError::Driver(DriverError::Config(ConfigError::MongoSignInUnsupported))
        );
    }

    #[test]
    fn kerberos_logs_in_as_the_desktop_user() {
        let mut kerberos = saved(None);
        kerberos.auth_mode = AuthMode::Kerberos;

        let request = saved_request(&kerberos, &drivers()).unwrap();

        assert!(matches!(
            request.target,
            RequestTarget::Network {
                credentials: Credentials::Integrated,
                ..
            }
        ));
    }

    #[test]
    fn a_tls_only_engine_opens_on_its_default_port_when_the_record_carries_none_even_through_a_tunnel() {
        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(
            FakeDriver::connecting(&FakeDriver::TLS_ONLY_CAPABILITIES, ConnectionScript::default()).with_id("cloud"),
        ));
        let endpoint_of = |saved: &SavedConnection| match saved_request(saved, &drivers).unwrap().target {
            RequestTarget::Network { endpoint, .. } => endpoint,
            RequestTarget::File(_) => panic!("expected a server"),
        };

        let mut direct = saved(None);
        direct.driver_id = "cloud".to_owned();
        direct.port = 0;
        let mut tunnelled = direct.clone();
        tunnelled.ssh = Some(bastion(SavedSshAuth::Agent));

        assert_eq!(endpoint_of(&direct).to_string(), "db.example.com:443");
        assert_eq!(endpoint_of(&tunnelled).to_string(), "db.example.com:443");
    }

    #[test]
    fn an_engine_whose_port_the_user_chooses_still_refuses_a_record_with_no_port() {
        let mut zero = saved(None);
        zero.port = 0;

        assert_eq!(
            saved_request(&zero, &drivers()).unwrap_err(),
            ConnectError::Driver(DriverError::Config(ConfigError::InvalidPort))
        );
    }
}
