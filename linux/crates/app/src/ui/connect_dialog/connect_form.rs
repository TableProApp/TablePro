use std::path::{Path, PathBuf};

use secrecy::{ExposeSecret, SecretString};
use tablepro_core::connection_url::ConnectionUrl;
use tablepro_core::credentials::{SecretKind, SecretSave};
use tablepro_core::{
    AiPolicy, AuthMode, ClientIdentity, ConfigError, Credentials, DriverCapabilities, ExternalAccess, FileEndpoint,
    FileKey, NetworkEndpoint, NetworkOption, NetworkOptions, OracleLogin, SafeModeLevel, ServerNameOverride,
    TlsCapabilities, TlsConfig, TlsMode, TransportClass, is_local_socket_host,
};
use tablepro_session::RequestTarget;
use tablepro_storage::{
    ConnectionColor, ConnectionIcon, FileEdit, LibraryIcon, SavedConnection, SavedSshAuth, SavedSshConfig,
    offers_file_access,
};
use uuid::Uuid;

use super::form_errors::FormErrors;
use super::form_field::FormField;
use super::login_secret::LoginSecret;
use crate::services::secret_change::SecretChange;
use crate::services::secret_changes::SecretChanges;
use crate::services::secret_labels;
use crate::ui::error_text::{config_message, path_not_text_message};
use crate::ui::ssh_inputs::{SshFormState, SshInputError, SshSecretToStore};

/// The Security rows as chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsFormState {
    pub mode: TlsMode,
    /// Set once the user picks a mode, and for a saved connection, whose
    /// mode was picked when it was saved. Until then the mode follows the
    /// driver's default.
    pub mode_chosen: bool,
    pub ca_file: Option<PathBuf>,
    pub client_certificate: Option<PathBuf>,
    pub client_key: Option<PathBuf>,
    pub server_name: String,
}

impl TlsFormState {
    pub fn new(mode: TlsMode) -> Self {
        Self {
            mode,
            mode_chosen: false,
            ca_file: None,
            client_certificate: None,
            client_key: None,
            server_name: String::new(),
        }
    }

    pub fn from_config(config: &TlsConfig) -> Self {
        Self {
            mode: config.mode,
            mode_chosen: true,
            ca_file: config.ca_file.clone(),
            client_certificate: config
                .client_identity
                .as_ref()
                .map(|identity| identity.certificate.clone()),
            client_key: config.client_identity.as_ref().map(|identity| identity.key.clone()),
            server_name: config.server_name.clone().unwrap_or_default(),
        }
    }

    /// The settings a request carries. A row the driver or the mode does
    /// not show is left out rather than cleared, so looking at another
    /// driver or mode and coming back keeps what was chosen.
    pub fn config(&self, caps: &TlsCapabilities, route: TransportClass) -> TlsConfig {
        if !self.mode.encrypts() {
            return TlsConfig::disabled();
        }
        let client_identity = (caps.client_identity
            && (self.client_certificate.is_some() || self.client_key.is_some()))
        .then(|| ClientIdentity {
            certificate: self.client_certificate.clone().unwrap_or_default(),
            key: self.client_key.clone().unwrap_or_default(),
        });
        TlsConfig {
            mode: self.mode,
            ca_file: self
                .ca_file
                .clone()
                .filter(|_| caps.ca_file && self.mode.verifies_certificate()),
            client_identity,
            server_name: Some(self.server_name.trim().to_owned())
                .filter(|name| !name.is_empty() && shows_server_name(caps, route)),
            unknown: Default::default(),
        }
    }
}

/// Whether the driver can check the certificate against another name
/// on this route. MySQL only can over an SSH forward, where the name it
/// dials is the forward's and never the certificate's.
pub fn shows_server_name(caps: &TlsCapabilities, route: TransportClass) -> bool {
    match caps.server_name_override {
        ServerNameOverride::AnyRoute => true,
        ServerNameOverride::SshForwardOnly => matches!(route, TransportClass::SshForward | TransportClass::LocalSocket),
        ServerNameOverride::Unsupported => false,
    }
}

/// Whether the dialog, opened on a connection to `driver` over `route`,
/// shows the server name row. A driver without TLS shows none.
pub fn driver_shows_server_name(driver: Option<&DriverCapabilities>, route: TransportClass) -> bool {
    driver
        .and_then(|caps| caps.tls.as_ref())
        .is_some_and(|tls| shows_server_name(tls, route))
}

/// What the connect dialog holds, read from its rows in one go so a
/// connect works from a snapshot.
#[derive(Debug, Clone)]
pub struct ConnectForm {
    /// What the list calls the connection. Empty takes the name from
    /// where it connects, which then follows an edit of the host.
    pub name: String,
    pub driver_id: String,
    pub host: String,
    pub port: u16,
    /// Set once the user types a port. A driver switch only moves the
    /// port while this is false, so a deliberate 6543 survives a look
    /// at another driver.
    pub port_edited: bool,
    pub database: String,
    pub auth: AuthMode,
    pub username: String,
    /// The form's `LoginSecret`: a server's password or access token, or a file's key.
    pub password: SecretString,
    pub remember_password: bool,
    pub tls: TlsFormState,
    pub safe_mode: SafeModeLevel,
    pub external_access: ExternalAccess,
    pub ai_policy: AiPolicy,
    /// `None` follows the timeout in Preferences.
    pub query_timeout_secs: Option<u32>,
    pub ssh: Option<SshFormState>,
    pub file: Option<FileEndpoint>,
    // Off for every new connection: a file's views and triggers are SQL its author wrote.
    pub allows_file_access: bool,
    pub color: Option<ConnectionColor>,
    pub group: Option<Uuid>,
    /// The ids of the tags ticked in the Appearance group.
    pub tags: Vec<Uuid>,
    pub icon: Option<ConnectionIcon>,
    /// The engine's own options, kept across a look at another driver
    /// and sent only where the driver offers them.
    pub options: NetworkOptions,
}

/// A form that passed every check, ready to connect and to save.
#[derive(Clone)]
pub struct ValidatedForm {
    pub target: RequestTarget,
    /// What the password row holds, for a target that takes one.
    pub secret: Option<LoginSecret>,
    pub ssh: Option<(SavedSshConfig, SshSecretToStore)>,
}

impl ConnectForm {
    pub fn new(driver_id: &str, caps: &DriverCapabilities) -> Self {
        let port = caps.default_port().unwrap_or(1);
        Self {
            name: String::new(),
            driver_id: driver_id.to_owned(),
            host: String::new(),
            port,
            port_edited: false,
            database: String::new(),
            auth: caps.auth_modes.first().copied().unwrap_or_default(),
            username: String::new(),
            password: SecretString::from(String::new()),
            remember_password: true,
            tls: TlsFormState::new(caps.new_connection_tls(port, &NetworkOptions::default())),
            safe_mode: SafeModeLevel::Silent,
            external_access: ExternalAccess::default(),
            ai_policy: AiPolicy::default(),
            query_timeout_secs: None,
            ssh: None,
            file: None,
            allows_file_access: false,
            color: None,
            group: None,
            tags: Vec::new(),
            icon: None,
            options: NetworkOptions::default(),
        }
    }

    /// The form a saved connection fills, to edit it. Secrets are not
    /// read: they live in the keyring and never enter a widget. A name
    /// that is only where the connection goes is left empty, so it keeps
    /// following the host and user.
    pub fn from_saved(saved: &SavedConnection, caps: &DriverCapabilities) -> Self {
        let mut form = Self::new(&saved.driver_id, caps);
        // The form offers the levels a session runs and no App Default; a save of what it shows keeps the stored ones.
        form.safe_mode = saved.safe_mode.enforced();
        form.external_access = saved.external_access;
        form.ai_policy = saved.ai_policy.or_app_default(AiPolicy::Ask);
        form.query_timeout_secs = saved.query_timeout_secs;
        form.color = saved.color;
        form.group = saved.group_id;
        form.tags.clone_from(&saved.tags);
        form.icon = saved.icon.as_ref().and_then(LibraryIcon::named);
        if caps.is_file_based() {
            form.file = FileEndpoint::open_existing(PathBuf::from(&saved.database)).ok();
            form.allows_file_access = saved.allows_file_access();
        } else {
            form.host = saved.host.clone();
            form.port_edited = caps.default_port() != Some(saved.port);
            form.port = saved.port;
            saved.database_to_open().clone_into(&mut form.database);
            form.username = saved.username.clone();
            if caps.supports(saved.login_mode()) {
                form.auth = saved.login_mode();
            }
            form.tls = TlsFormState::from_config(&saved.tls);
            form.ssh = saved
                .ssh
                .as_ref()
                .filter(|ssh| ssh.enabled)
                .map(SshFormState::from_saved);
            form.options = NetworkOptions {
                oracle: saved.oracle_login(),
                ..saved.options.clone()
            };
        }
        if saved.name != form.label(caps) {
            saved.name.clone_into(&mut form.name);
        }
        form
    }

    /// Look at another driver. Host, database and username stay: a look
    /// at another driver must not wipe what the user filled in.
    pub fn switch_driver(&mut self, driver_id: &str, caps: &DriverCapabilities) {
        driver_id.clone_into(&mut self.driver_id);
        if !self.port_edited
            && let Some(port) = caps.default_port()
        {
            self.port = port;
        }
        if !caps.auth_modes.is_empty() && !caps.supports(self.auth) {
            self.auth = caps.auth_modes.first().copied().unwrap_or_default();
        }
        self.follow_tls_default(caps);
    }

    /// Start the mode where a new connection with these options starts,
    /// unless the user picked one this driver offers.
    pub fn follow_tls_default(&mut self, caps: &DriverCapabilities) {
        let Some(tls) = caps.tls.as_ref() else {
            return;
        };
        let default = caps.new_connection_tls(self.port, &self.options);
        if !self.tls.mode_chosen {
            self.tls.mode = default;
        } else if !tls.modes.contains(&self.tls.mode) {
            // Verify CA from a Mac, say: never weaker, and still chosen so a port change cannot weaken it.
            self.tls.mode = match default.strictness() >= self.tls.mode.strictness() {
                true => default,
                false => self.tls.mode.at_least_in(tls.modes),
            };
        }
    }

    /// Check every row the driver shows and build where the connect
    /// goes, or say what is wrong with each row that is.
    pub fn validate(&self, caps: &DriverCapabilities) -> Result<ValidatedForm, FormErrors> {
        if caps.is_file_based() {
            return self.validate_file(caps);
        }
        let mut errors = FormErrors::default();

        let endpoint = self.checked_endpoint(caps, &mut errors);

        if !caps.supports(self.auth) {
            errors.push(
                FormField::AuthMode,
                config_message(&ConfigError::AuthModeUnsupported),
                false,
            );
        }
        let username = self.username.trim();
        let credentials = match self.auth {
            AuthMode::Password => {
                if username.is_empty() && caps.username_required {
                    errors.push(
                        FormField::Username,
                        crate::i18n::gettext("Enter the username to log in with."),
                        true,
                    );
                }
                Credentials::Password {
                    username: username.to_owned(),
                    password: self.password.clone(),
                }
            }
            AuthMode::Kerberos => Credentials::Integrated,
            AuthMode::EntraToken => Credentials::AccessToken(self.password.clone()),
        };

        let database = self.database.trim();
        self.check_database(caps, database, &mut errors);

        let ssh = match self.ssh.as_ref().map(SshFormState::inputs).transpose() {
            Ok(ssh) => ssh,
            Err(error) => {
                errors.push(ssh_field(&error), error.message(), error.is_missing());
                None
            }
        };
        let route = match (self.ssh.is_some(), is_local_socket_host(self.host.trim())) {
            (true, _) => TransportClass::SshForward,
            (false, true) => TransportClass::LocalSocket,
            (false, false) => TransportClass::DirectTcp,
        };
        let tls = self.checked_tls(caps, route, &mut errors);
        match credentials.check(tls.mode) {
            // An edit keeps the saved token when the row is empty.
            Ok(()) | Err(ConfigError::AccessTokenMissing) => {}
            Err(error @ ConfigError::AccessTokenNeedsTls) => {
                errors.push(FormField::Encryption, config_message(&error), false);
            }
            Err(error) => errors.push(FormField::AccessToken, config_message(&error), false),
        }
        if let Err(error) = caps.check_socket_host(&self.host, self.ssh.is_some(), tls.mode) {
            errors.push(FormField::Host, config_message(&error), false);
        }

        let instance = endpoint.as_ref().and_then(NetworkEndpoint::instance_to_find);
        if self.ssh.is_some() && instance.is_some() {
            errors.push(
                FormField::Port,
                config_message(&ConfigError::NamedInstanceOverSsh),
                false,
            );
        }

        let options = self.offered_options(caps);
        if let Err(error) = options.validate(caps, route) {
            let field = match error {
                ConfigError::SeedListOverSsh | ConfigError::NetworkOptionUnsupported => FormField::DnsSeedList,
                _ => FormField::MoreHosts,
            };
            errors.push(field, config_message(&error), false);
        }

        let Some(endpoint) = endpoint.filter(|_| errors.is_empty()) else {
            return Err(errors);
        };
        let (cfg, saved_ssh) = match ssh {
            Some(inputs) => (Some(inputs.cfg), Some((inputs.saved, inputs.secret_to_store))),
            None => (None, None),
        };
        Ok(ValidatedForm {
            secret: LoginSecret::of(caps, self.auth).filter(|_| credentials.secret().is_some()),
            target: RequestTarget::Network {
                endpoint,
                ssh: cfg,
                credentials,
                database: Some(database.to_owned()).filter(|name| !name.is_empty()),
                tls,
                options,
            },
            ssh: saved_ssh,
        })
    }

    fn validate_file(&self, caps: &DriverCapabilities) -> Result<ValidatedForm, FormErrors> {
        let mut errors = FormErrors::default();
        let Some(endpoint) = &self.file else {
            errors.push(
                FormField::File,
                crate::i18n::gettext("Choose a database file, or create a new one."),
                true,
            );
            return Err(errors);
        };
        if endpoint.path().to_str().is_none() {
            errors.push(FormField::File, path_not_text_message(endpoint.path()), false);
            return Err(errors);
        }
        let endpoint = endpoint
            .clone()
            .allowing_file_access(self.allows_file_access && offers_file_access(&self.driver_id));
        let secret = LoginSecret::of(caps, self.auth);
        Ok(ValidatedForm {
            target: RequestTarget::File(match secret {
                Some(_) if self.has_password() => endpoint.with_key(FileKey::given(self.password.clone())),
                _ => endpoint,
            }),
            secret,
            ssh: None,
        })
    }

    fn checked_endpoint(&self, caps: &DriverCapabilities, errors: &mut FormErrors) -> Option<NetworkEndpoint> {
        match caps.network_endpoint(&self.host, self.port) {
            Ok(endpoint) => Some(endpoint),
            Err(error) => {
                let (field, missing) = match error {
                    ConfigError::InvalidPort => (FormField::Port, false),
                    ConfigError::EmptyHost => (FormField::Host, true),
                    _ => (FormField::Host, false),
                };
                errors.push(field, config_message(&error), missing);
                None
            }
        }
    }

    fn check_database(&self, caps: &DriverCapabilities, database: &str, errors: &mut FormErrors) {
        if caps.database_required && database.is_empty() {
            let message = match (caps.offers(NetworkOption::OracleLogin), self.options.oracle.names_sid) {
                (true, true) => crate::i18n::gettext("Enter the SID of the database to open."),
                (true, false) => crate::i18n::gettext("Enter the service name of the database to open."),
                (false, _) => config_message(&ConfigError::DatabaseRequired),
            };
            errors.push(FormField::Database, message, true);
        }
        if caps.is_key_value()
            && let Err(error) = tablepro_core::keyspace::database_number(Some(database))
        {
            errors.push(FormField::Database, config_message(&error), false);
        }
    }

    fn checked_tls(&self, caps: &DriverCapabilities, route: TransportClass, errors: &mut FormErrors) -> TlsConfig {
        match caps.tls.as_ref() {
            // The Security rows are hidden for a socket that takes no TLS.
            Some(_)
                if route == TransportClass::LocalSocket
                    && !caps.local_socket().is_some_and(|socket| socket.takes_tls()) =>
            {
                TlsConfig::disabled()
            }
            Some(tls_caps) => {
                let config = self.tls.config(tls_caps, route);
                if let Err(error) = config.validate(tls_caps, route) {
                    errors.push(tls_field(&error, &config), config_message(&error), false);
                }
                config
            }
            None => TlsConfig::disabled(),
        }
    }

    /// The options this driver reads, with the rest left at their
    /// defaults so a look at another engine sends nothing it would refuse.
    pub fn offered_options(&self, caps: &DriverCapabilities) -> NetworkOptions {
        let dns_seed_list = self.options.dns_seed_list && caps.offers(NetworkOption::DnsSeedList);
        let host_list = caps.offers(NetworkOption::HostList);
        NetworkOptions {
            dns_seed_list,
            auth_database: caps
                .offers(NetworkOption::AuthDatabase)
                .then(|| self.options.auth_database().map(str::to_owned))
                .flatten(),
            replica_set: host_list
                .then(|| self.options.replica_set().map(str::to_owned))
                .flatten(),
            // A seed list names the servers itself, and its row hides this one.
            more_hosts: match host_list && !dns_seed_list {
                true => self.options.more_hosts.clone(),
                false => Vec::new(),
            },
            channel_binding: self.options.channel_binding
                && self.auth == AuthMode::Password
                && caps.offers(NetworkOption::ChannelBinding),
            oracle: match caps.offers(NetworkOption::OracleLogin) {
                true => self.options.oracle,
                false => OracleLogin::default(),
            },
        }
    }

    /// The form a pasted URL fills. What a URL does not say, such as the
    /// name, Safe Mode, the group and the tunnel, stays as `current` has it.
    pub fn from_url(url: ConnectionUrl, caps: &DriverCapabilities, current: &Self) -> Result<Self, ConfigError> {
        let mut form = Self::new(url.driver_id, caps);
        form.name.clone_from(&current.name);
        form.safe_mode = current.safe_mode;
        form.external_access = current.external_access;
        form.ai_policy = current.ai_policy;
        form.query_timeout_secs = current.query_timeout_secs;
        form.color = current.color;
        form.group = current.group;
        form.tags.clone_from(&current.tags);
        form.icon = current.icon;
        form.remember_password = current.remember_password;
        // A file the URL opens read-only is held to it by Safe Mode, which the engine enforces for a file.
        if url.read_only {
            form.safe_mode = SafeModeLevel::ReadOnly;
        }
        if caps.is_file_based() {
            form.file = Some(FileEndpoint::open_existing(PathBuf::from(&url.database))?);
            return Ok(form);
        }
        // No host is the client's default socket, as libpq and the mysql client read one.
        form.host = match url.host.as_str() {
            "" => caps
                .local_socket()
                .and_then(|socket| socket.defaults().first())
                .map(|path| (*path).to_owned())
                .unwrap_or_default(),
            host => host.to_owned(),
        };
        if !is_local_socket_host(&form.host) {
            form.ssh.clone_from(&current.ssh);
        }
        if let Some(port) = url.port {
            form.port = port;
            form.port_edited = caps.default_port() != Some(port);
        }
        form.database = url.database;
        form.username = url.username;
        form.password = url.password.unwrap_or_else(|| SecretString::from(String::new()));
        if let Some(tls_caps) = caps.tls.as_ref() {
            // A socket starts with TLS off, as a network connection starts on the default, unless the
            // URL gives a client certificate, which only TLS carries.
            if is_local_socket_host(&form.host) {
                form.tls.mode = match url.tls.client_certificate.is_some() || url.tls.client_key.is_some() {
                    true => TlsMode::Require,
                    false => TlsMode::Disable,
                };
            }
            if let Some(mode) = url.tls.mode.filter(|mode| tls_caps.modes.contains(mode)) {
                form.tls.mode = mode;
                form.tls.mode_chosen = true;
            }
            form.tls.ca_file = url.tls.ca_file;
            form.tls.client_certificate = url.tls.client_certificate;
            form.tls.client_key = url.tls.client_key;
            // A name the engine cannot check on this route would be dropped, and the host checked instead.
            if url.tls.server_name.is_some() {
                let route = match (form.ssh.is_some(), is_local_socket_host(&form.host)) {
                    (true, _) => TransportClass::SshForward,
                    (false, true) => TransportClass::LocalSocket,
                    (false, false) => TransportClass::DirectTcp,
                };
                if !shows_server_name(tls_caps, route) {
                    return Err(ConfigError::ServerNameOverrideUnsupported { route });
                }
            }
            form.tls.server_name = url.tls.server_name.unwrap_or_default();
        }
        form.options = url.options;
        // A mode the engine lacks leaves the strict start of a new form.
        if url.tls.mode.is_none() && !is_local_socket_host(&form.host) {
            form.follow_tls_default(caps);
        }
        Ok(form)
    }

    // The name typed, as the list shows it so one that looks like a saved name is that name, or where it connects.
    pub fn display_name(&self, caps: &DriverCapabilities) -> String {
        match tablepro_storage::shown_name(&self.name).as_str() {
            "" => self.label(caps),
            name => name.to_owned(),
        }
    }

    /// Where the entry connects, as a name.
    pub fn label(&self, caps: &DriverCapabilities) -> String {
        if caps.is_file_based() {
            return self
                .file
                .as_ref()
                .map(|file| file.path().display().to_string())
                .unwrap_or_default();
        }
        let host = self.host.trim();
        match (self.auth, self.username.trim()) {
            (AuthMode::Kerberos | AuthMode::EntraToken, _) | (AuthMode::Password, "") => host.to_owned(),
            (AuthMode::Password, username) => format!("{username}@{host}"),
        }
    }

    /// The entry a successful connect writes. Its project, its place in
    /// the list and the last-opened time come from the entry it replaces,
    /// because this form does not show them.
    pub fn saved_connection(
        &self,
        caps: &DriverCapabilities,
        valid: &ValidatedForm,
        id: Uuid,
        existing: Option<&SavedConnection>,
    ) -> SavedConnection {
        let (host, port, database, username, tls, login, options) = match &valid.target {
            RequestTarget::File(endpoint) => (
                String::new(),
                0,
                file_text(endpoint),
                String::new(),
                TlsConfig::disabled(),
                AuthMode::Password,
                NetworkOptions::default(),
            ),
            RequestTarget::Network {
                endpoint,
                credentials,
                database,
                tls,
                options,
                ..
            } => (
                endpoint.named_host().into_owned(),
                endpoint.port(),
                database.clone().unwrap_or_default(),
                match credentials {
                    Credentials::Password { username, .. } => username.clone(),
                    Credentials::Integrated | Credentials::AccessToken(_) => String::new(),
                },
                tls.clone(),
                credentials.mode(),
                options.clone(),
            ),
        };
        let oracle = options.oracle;
        let mut connection = SavedConnection {
            id,
            name: self.display_name(caps),
            driver_id: self.driver_id.clone(),
            host,
            port,
            database,
            username,
            tls: TlsConfig {
                mode: existing
                    .filter(|saved| saved.driver_id == self.driver_id)
                    .map_or(tls.mode, |saved| {
                        TlsMode::edited(saved.tls.mode, tls.mode, caps.tls.as_ref().map_or(&[], |tls| tls.modes))
                    }),
                unknown: existing.map(|saved| saved.tls.unknown.clone()).unwrap_or_default(),
                ..tls
            },
            safe_mode: existing.map_or(self.safe_mode, |saved| {
                SafeModeLevel::edited(saved.safe_mode, self.safe_mode)
            }),
            external_access: self.external_access,
            ai_policy: existing.map_or(self.ai_policy, |saved| {
                AiPolicy::edited(saved.ai_policy, self.ai_policy, AiPolicy::Ask)
            }),
            query_timeout_secs: self.query_timeout_secs,
            auth_mode: existing.map(|saved| saved.auth_mode).unwrap_or_default(),
            ssh: edited_tunnel(valid, existing.and_then(|saved| saved.ssh.as_ref())),
            last_opened_at: existing.and_then(|saved| saved.last_opened_at),
            color: self.color,
            group_id: self.group,
            project_id: existing.and_then(|saved| saved.project_id),
            order: existing.map_or(0, |saved| saved.order),
            tags: self.tags.clone(),
            // A symbol only the Apple apps draw shows here as no icon, and stays until one of them changes it.
            icon: match (self.icon, existing.and_then(|saved| saved.icon.as_ref())) {
                (Some(named), _) => Some(LibraryIcon::Named(named)),
                (None, Some(LibraryIcon::Symbol(symbol))) => Some(LibraryIcon::Symbol(symbol.clone())),
                (None, _) => None,
            },
            // The store keeps an Oracle login among the details.
            options: NetworkOptions {
                oracle: OracleLogin::default(),
                ..options
            },
            // The form shows none of these but file access, so an edit keeps what another device or app set.
            details: existing.map(|saved| saved.details.clone()).unwrap_or_default(),
            device: existing.map(|saved| saved.device.clone()).unwrap_or_default(),
            unknown: existing.map(|saved| saved.unknown.clone()).unwrap_or_default(),
        };
        let stored_file = existing.map(|saved| saved.database.clone()).unwrap_or_default();
        let database = std::mem::replace(&mut connection.database, stored_file);
        match self.file_edit(valid, existing) {
            None => connection.set_database_file(database),
            Some(edit) => {
                // Refused only for one the Mac opens elsewhere, which neither a connect nor the store's write takes.
                if let Err(error) = connection.apply_file_edit(edit) {
                    tracing::debug!(%error, "the form's file access was left out");
                }
            }
        }
        connection.set_oracle_login(oracle);
        connection.set_login_mode(login);
        connection
    }

    // What the person did to the database file since the form was filled from `existing`.
    pub fn file_edit(&self, valid: &ValidatedForm, existing: Option<&SavedConnection>) -> Option<FileEdit> {
        let RequestTarget::File(endpoint) = &valid.target else {
            return None;
        };
        let opened = existing.filter(|saved| saved.driver_id == self.driver_id);
        let file = file_text(endpoint);
        let allowed = endpoint.allows_file_access();
        let is_left_alone = opened.is_some_and(|saved| saved.database == file && saved.allows_file_access() == allowed);
        Some(FileEdit {
            from: opened.map(|saved| saved.database.clone()),
            file,
            access: (!is_left_alone).then_some(allowed),
        })
    }

    /// The entry a connect writes over `existing`, the entry the dialog
    /// was reopened on. An empty Name row there means no name was typed,
    /// so a name the user gave the entry stays; one that was only where
    /// it connects follows the form.
    pub fn submitted_connection(
        &self,
        caps: &DriverCapabilities,
        valid: &ValidatedForm,
        id: Uuid,
        existing: Option<&SavedConnection>,
    ) -> SavedConnection {
        let mut connection = self.saved_connection(caps, valid, id, existing);
        if let Some(existing) = existing
            && self.name.trim().is_empty()
            && existing.name != Self::from_saved(existing, caps).label(caps)
        {
            existing.name.clone_into(&mut connection.name);
        }
        connection
    }

    pub(super) fn has_password(&self) -> bool {
        !self.password.expose_secret().is_empty()
    }

    /// The secrets the entry is saved with. A server's password goes in
    /// even when empty: a login with no password is still a login the
    /// keyring answers for. A file with no key is only not encrypted.
    pub fn secrets_to_store(&self, valid: &ValidatedForm, saved: &SavedConnection) -> Vec<SecretSave> {
        let save = |kind, secret: &SecretString| SecretSave {
            kind,
            secret: secret.clone(),
            label: secret_labels::secret_label(kind, saved),
        };
        let mut secrets = Vec::new();
        let has_login = match valid.secret {
            Some(LoginSecret::Password) => true,
            Some(LoginSecret::AccessToken | LoginSecret::FileKey) => self.has_password(),
            None => false,
        };
        if has_login && self.remember_password {
            secrets.push(save(SecretKind::DatabasePassword, &self.password));
        }
        match valid.ssh.as_ref().map(|(_, secret)| secret) {
            Some(SshSecretToStore::Password(secret)) => secrets.push(save(SecretKind::SshPassword, secret)),
            Some(SshSecretToStore::Passphrase(secret)) => secrets.push(save(SecretKind::SshPassphrase, secret)),
            Some(SshSecretToStore::None) | None => {}
        }
        secrets
    }

    /// Secrets an earlier save of this entry may hold that the user now
    /// asked not to keep, so the next connect asks instead of using them.
    pub fn secrets_to_forget(&self, valid: &ValidatedForm) -> Vec<SecretKind> {
        if valid.secret.is_some() && !self.remember_password {
            vec![SecretKind::DatabasePassword]
        } else {
            Vec::new()
        }
    }

    /// What saving this form over `original` does to each secret. A
    /// typed secret replaces the stored one and an empty row keeps it; a
    /// secret the edited connection no longer logs in with is removed,
    /// as is the password when Remember is off. A server's password and a
    /// file's key never become each other. `original_caps` are the
    /// capabilities of the driver `original` was saved with.
    pub fn secret_changes(
        &self,
        original: &SavedConnection,
        original_caps: &DriverCapabilities,
        valid: &ValidatedForm,
    ) -> SecretChanges {
        let typed = |secret: &SecretString| !secret.expose_secret().is_empty();
        let stored = stored_secret(original, original_caps);
        // Also for a login that keeps none, since an older entry may hold one all the same.
        let changed_kind = original_caps.is_file_based() != matches!(valid.target, RequestTarget::File(_));
        let database_password = match valid.secret {
            Some(_) if self.remember_password && self.has_password() => SecretChange::Replace(self.password.clone()),
            Some(secret) if self.remember_password && !changed_kind && secret.keeps(stored) => SecretChange::Keep,
            Some(LoginSecret::AccessToken) => SecretChange::Remove,
            _ if stored.is_some() || changed_kind => SecretChange::Remove,
            _ => SecretChange::Keep,
        };
        let original_ssh = original.ssh.as_ref().map(|ssh| &ssh.auth);
        let (ssh_password, ssh_passphrase) = match valid.ssh.as_ref() {
            Some((saved, SshSecretToStore::Password(secret))) => (
                if typed(secret) {
                    SecretChange::Replace(secret.clone())
                } else {
                    SecretChange::Keep
                },
                passphrase_left_unused(original, &saved.auth),
            ),
            Some((saved, SshSecretToStore::Passphrase(secret))) => (
                password_left_unused(original_ssh),
                if typed(secret) {
                    SecretChange::Replace(secret.clone())
                } else {
                    passphrase_left_unused(original, &saved.auth)
                },
            ),
            Some((saved, SshSecretToStore::None)) => (
                password_left_unused(original_ssh),
                passphrase_left_unused(original, &saved.auth),
            ),
            // A tunnel the form leaves as stored keeps its secrets.
            None if original
                .ssh
                .as_ref()
                .is_some_and(|ssh| !ssh.enabled || ssh.opens_remote_file()) =>
            {
                (SecretChange::Keep, SecretChange::Keep)
            }
            None => (
                password_left_unused(original_ssh),
                if original.has_stored_passphrase() {
                    SecretChange::Remove
                } else {
                    SecretChange::Keep
                },
            ),
        };
        SecretChanges {
            database_password,
            ssh_password,
            ssh_passphrase,
        }
    }

    /// The secrets whose rows hold a typed value. A Test logs in with
    /// these over the keyring's whatever Remember says, since the
    /// keyring may still hold the one they replace.
    pub fn typed_secrets(&self, valid: &ValidatedForm) -> Vec<SecretKind> {
        let typed = |secret: &SecretString| !secret.expose_secret().is_empty();
        let mut kinds = Vec::new();
        if valid.secret.is_some() && self.has_password() {
            kinds.push(SecretKind::DatabasePassword);
        }
        match valid.ssh.as_ref().map(|(_, secret)| secret) {
            Some(SshSecretToStore::Password(secret)) if typed(secret) => kinds.push(SecretKind::SshPassword),
            Some(SshSecretToStore::Passphrase(secret)) if typed(secret) => kinds.push(SecretKind::SshPassphrase),
            _ => {}
        }
        kinds
    }
}

/// What the keyring's password of `saved` is, for a connection that may
/// have one.
pub(super) fn stored_secret(saved: &SavedConnection, caps: &DriverCapabilities) -> Option<LoginSecret> {
    let mode = saved.login_mode();
    LoginSecret::of(caps, mode).filter(|secret| *secret == LoginSecret::FileKey || mode != AuthMode::Kerberos)
}

// Empty for a path that is not text, which `validate` has refused.
fn file_text(endpoint: &FileEndpoint) -> String {
    endpoint.path().to_str().unwrap_or_default().to_owned()
}

// A tunnel switched off keeps its settings, as macOS keeps them, and an edit keeps what the SSH rows do not show.
fn edited_tunnel(valid: &ValidatedForm, stored: Option<&SavedSshConfig>) -> Option<SavedSshConfig> {
    match (valid.ssh.as_ref(), stored) {
        (Some((saved, _)), stored) => Some(saved.clone().kept_over(stored)),
        // The form shows no tunnel to a file on the SSH host, nor one already off.
        (None, Some(stored)) if !stored.enabled || stored.opens_remote_file() => Some(stored.clone()),
        // The switch takes the passphrase out of the keyring, so the settings no longer say one is kept.
        (None, Some(stored)) => Some(SavedSshConfig {
            enabled: false,
            auth: match &stored.auth {
                SavedSshAuth::PrivateKey { path, .. } => SavedSshAuth::PrivateKey {
                    path: path.clone(),
                    has_passphrase: false,
                },
                auth => auth.clone(),
            },
            ..stored.clone()
        }),
        (None, None) => None,
    }
}

/// An SSH password the edited connection no longer logs in with.
fn password_left_unused(original: Option<&SavedSshAuth>) -> SecretChange {
    match original {
        Some(SavedSshAuth::Password) => SecretChange::Remove,
        _ => SecretChange::Keep,
    }
}

/// A stored passphrase unlocks one key file, so it goes once the edited
/// connection logs in another way or with another key.
fn passphrase_left_unused(original: &SavedConnection, edited: &SavedSshAuth) -> SecretChange {
    let same_key =
        matches!(edited, SavedSshAuth::PrivateKey { path, .. } if path.as_deref() == original.ssh_key_path());
    if original.has_stored_passphrase() && !same_key {
        SecretChange::Remove
    } else {
        SecretChange::Keep
    }
}

fn ssh_field(error: &SshInputError) -> FormField {
    match error {
        SshInputError::HostRequired | SshInputError::HostInvalid(_) => FormField::SshHost,
        SshInputError::PortOutOfRange => FormField::SshPort,
        SshInputError::UserInvalid(_) => FormField::SshUser,
        SshInputError::JumpHostsInvalid(_) => FormField::SshJumpHosts,
        SshInputError::KeyPathRequired => FormField::SshKeyPath,
    }
}

/// The Security row a TLS problem belongs to.
pub fn tls_field(error: &ConfigError, config: &TlsConfig) -> FormField {
    let identity = config.client_identity.as_ref();
    let is_certificate = |path: &Path| identity.is_some_and(|identity| identity.certificate == path);
    match error {
        ConfigError::UnsupportedTlsMode => FormField::Encryption,
        ConfigError::CaFileUnsupported | ConfigError::CaFile { .. } => FormField::CaFile,
        ConfigError::ClientIdentityFile { path, .. } if !is_certificate(path) => FormField::ClientKey,
        ConfigError::ClientIdentityIncomplete
            if identity.is_some_and(|identity| !identity.certificate.as_os_str().is_empty()) =>
        {
            FormField::ClientKey
        }
        ConfigError::RelativePath if config.ca_file.as_deref().is_some_and(Path::is_relative) => FormField::CaFile,
        ConfigError::RelativePath if identity.is_some_and(|identity| identity.key.is_relative()) => {
            FormField::ClientKey
        }
        ConfigError::InvalidServerName | ConfigError::ServerNameOverrideUnsupported { .. } => FormField::ServerName,
        _ => FormField::ClientCertificate,
    }
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret;
    use tablepro_core::{DatabaseDriver, OracleEncryption, OracleRole};
    use tablepro_storage::SavedSshAuth;

    use super::*;
    use crate::ui::ssh_inputs::{SshAuthChoice, SshEnvironment};

    fn caps(driver: &dyn DatabaseDriver) -> &'static DriverCapabilities {
        driver.capabilities()
    }

    fn postgres() -> &'static DriverCapabilities {
        caps(&tablepro_driver_postgres::PgDriver)
    }

    fn mysql() -> &'static DriverCapabilities {
        caps(&tablepro_driver_mysql::MysqlDriver)
    }

    fn mssql() -> &'static DriverCapabilities {
        caps(&tablepro_driver_mssql::MssqlDriver)
    }

    // A build with -Dkerberos=false links a driver that offers a password alone.
    fn mssql_with_kerberos() -> DriverCapabilities {
        DriverCapabilities {
            auth_modes: &[AuthMode::Password, AuthMode::Kerberos],
            ..mssql().clone()
        }
    }

    fn sqlite() -> &'static DriverCapabilities {
        caps(&tablepro_driver_sqlite::SqliteDriver)
    }

    fn duckdb() -> &'static DriverCapabilities {
        caps(&tablepro_driver_duckdb::DuckDbDriver)
    }

    fn redis() -> &'static DriverCapabilities {
        caps(&tablepro_driver_redis::RedisDriver)
    }

    fn mongodb() -> &'static DriverCapabilities {
        caps(&tablepro_driver_mongodb::MongoDriver)
    }

    fn oracle() -> &'static DriverCapabilities {
        caps(&tablepro_driver_oracle::OracleDriver)
    }

    fn clickhouse() -> &'static DriverCapabilities {
        caps(&tablepro_driver_clickhouse::ClickhouseDriver)
    }

    fn filled(driver_id: &str, caps: &DriverCapabilities) -> ConnectForm {
        ConnectForm {
            host: "db.example.com".to_owned(),
            database: "sales".to_owned(),
            username: "app".to_owned(),
            password: SecretString::from("s3cret"),
            ..ConnectForm::new(driver_id, caps)
        }
    }

    fn network(target: &RequestTarget) -> (&NetworkEndpoint, &Credentials, Option<&str>, &TlsConfig) {
        match target {
            RequestTarget::Network {
                endpoint,
                credentials,
                database,
                tls,
                ..
            } => (endpoint, credentials, database.as_deref(), tls),
            RequestTarget::File(_) => panic!("expected a network target"),
        }
    }

    #[test]
    fn a_new_connection_starts_on_the_mode_the_engines_own_client_starts_on() {
        let cases = [
            (postgres(), TlsMode::Prefer),
            (mysql(), TlsMode::Prefer),
            (mssql(), TlsMode::VerifyFull),
            (redis(), TlsMode::Disable),
            (mongodb(), TlsMode::Disable),
        ];
        for (caps, mode) in cases {
            assert_eq!(ConnectForm::new("x", caps).tls.mode, mode);
        }
        let form = filled("postgres", postgres());
        let valid = form.validate(postgres()).expect("a valid form");
        assert_eq!(
            network(&valid.target).3,
            &TlsConfig {
                mode: TlsMode::Prefer,
                ..TlsConfig::disabled()
            }
        );
    }

    #[test]
    fn the_mode_follows_the_driver_until_the_user_picks_one() {
        let mut form = ConnectForm::new("redis", redis());
        form.switch_driver("postgres", postgres());
        assert_eq!(form.tls.mode, TlsMode::Prefer, "the default stayed on Redis's");

        form.switch_driver("mssql", mssql());
        assert_eq!(form.tls.mode, TlsMode::VerifyFull);

        form.tls.mode = TlsMode::Disable;
        form.tls.mode_chosen = true;
        form.switch_driver("mysql", mysql());
        assert_eq!(form.tls.mode, TlsMode::Disable, "a picked mode was replaced");

        form.tls.mode = TlsMode::Prefer;
        form.switch_driver("mssql", mssql());
        assert_eq!(form.tls.mode, TlsMode::VerifyFull, "a mode SQL Server lacks was kept");
        assert!(
            form.tls.mode_chosen,
            "the default taken for a chosen mode can be weakened by a port change"
        );
    }

    #[test]
    fn a_mode_the_engine_does_not_offer_rounds_up_rather_than_to_a_weaker_default() {
        let mut form = ConnectForm::new("postgres", postgres());
        form.tls.mode = TlsMode::VerifyCa;
        form.tls.mode_chosen = true;

        form.follow_tls_default(postgres());

        assert_eq!(form.tls.mode, TlsMode::VerifyFull);
        assert!(form.tls.mode_chosen);
    }

    #[test]
    fn a_seed_list_starts_tls_on_until_the_user_picks_a_mode() {
        let mut form = ConnectForm::new("mongodb", mongodb());
        form.options.dns_seed_list = true;
        form.follow_tls_default(mongodb());
        assert_eq!(form.tls.mode, TlsMode::VerifyFull);

        form.options.dns_seed_list = false;
        form.follow_tls_default(mongodb());
        assert_eq!(form.tls.mode, TlsMode::Disable);

        form.tls.mode = TlsMode::Require;
        form.tls.mode_chosen = true;
        form.options.dns_seed_list = true;
        form.follow_tls_default(mongodb());
        assert_eq!(form.tls.mode, TlsMode::Require);
    }

    #[test]
    fn a_port_that_serves_only_tls_starts_tls_on() {
        let mut form = ConnectForm::new("clickhouse", clickhouse());
        assert_eq!(form.tls.mode, TlsMode::Disable);

        form.port = 8443;
        form.follow_tls_default(clickhouse());
        assert_eq!(form.tls.mode, TlsMode::VerifyFull);

        form.port = 8123;
        form.follow_tls_default(clickhouse());
        assert_eq!(form.tls.mode, TlsMode::Disable);
    }

    #[test]
    fn a_saved_mode_stays_when_the_port_moves() {
        let mut typed = ConnectForm {
            port: 8443,
            port_edited: true,
            ..filled("clickhouse", clickhouse())
        };
        typed.follow_tls_default(clickhouse());
        let saved = saved_from(&typed, clickhouse());
        assert_eq!(saved.tls.mode, TlsMode::VerifyFull);

        let mut reopened = ConnectForm::from_saved(&saved, clickhouse());
        reopened.port = 8444;
        reopened.follow_tls_default(clickhouse());

        assert_eq!(reopened.tls.mode, TlsMode::VerifyFull, "a saved mode was weakened");
    }

    #[test]
    fn kerberos_rejected_when_driver_lacks_it() {
        let form = ConnectForm {
            auth: AuthMode::Kerberos,
            ..filled("postgres", postgres())
        };

        let errors = form.validate(postgres()).err().expect("an unsupported login");

        assert!(errors.has(FormField::AuthMode), "{errors:?}");
        #[cfg(feature = "kerberos")]
        assert!(mssql().supports(AuthMode::Kerberos));
        let sql_server = &mssql_with_kerberos();
        let kerberos = ConnectForm {
            auth: AuthMode::Kerberos,
            ..filled("mssql", sql_server)
        };
        let valid = kerberos.validate(sql_server).expect("SQL Server takes Kerberos");
        assert!(matches!(network(&valid.target).1, Credentials::Integrated));
    }

    #[test]
    fn a_named_instance_keeps_its_name_and_needs_a_port_over_ssh() {
        let mut form = ConnectForm {
            host: "sql01\\SALES".to_owned(),
            ..filled("mssql", mssql())
        };
        let valid = form.validate(mssql()).expect("a named instance");
        assert_eq!(network(&valid.target).0.instance_to_find(), Some("SALES"));
        let entry = form.saved_connection(mssql(), &valid, Uuid::new_v4(), None);
        assert_eq!((entry.host.as_str(), entry.port), ("sql01\\SALES", 1433));

        form.ssh = Some(SshFormState {
            host: "bastion".to_owned(),
            auth: SshAuthChoice::Agent,
            ..SshFormState::new(&SshEnvironment::default())
        });
        let errors = form.validate(mssql()).err().expect("no port to forward to");
        assert!(errors.has(FormField::Port), "{errors:?}");

        form.port = 51433;
        assert!(form.validate(mssql()).is_ok());
    }

    fn options_of(target: &RequestTarget) -> &NetworkOptions {
        match target {
            RequestTarget::Network { options, .. } => options,
            RequestTarget::File(_) => panic!("expected a network target"),
        }
    }

    #[test]
    fn mongodb_options_are_sent_and_saved_and_another_engine_sends_none() {
        let form = ConnectForm {
            options: NetworkOptions {
                dns_seed_list: true,
                auth_database: Some(" admin ".to_owned()),
                ..NetworkOptions::default()
            },
            ..filled("mongodb", mongodb())
        };

        let valid = form.validate(mongodb()).expect("a seed list with a login database");
        let saved = form.saved_connection(mongodb(), &valid, Uuid::new_v4(), None);
        let restored = ConnectForm::from_saved(&saved, mongodb());

        let sent = options_of(&valid.target);
        assert!(sent.dns_seed_list);
        assert_eq!(sent.auth_database.as_deref(), Some("admin"));
        assert_eq!(&saved.options, sent);
        assert_eq!(&restored.options, sent);
        let elsewhere = form.validate(postgres()).expect("PostgreSQL ignores them");
        assert!(options_of(&elsewhere.target).is_default());
    }

    #[test]
    fn an_oracle_login_is_sent_and_kept_with_the_fields_the_form_does_not_show() {
        let login = OracleLogin {
            names_sid: true,
            role: OracleRole::SysDba,
            encryption: OracleEncryption::Required,
        };
        let form = ConnectForm {
            options: NetworkOptions {
                oracle: login,
                ..NetworkOptions::default()
            },
            ..filled("oracle", oracle())
        };
        let other = ("oraclePDB".to_owned(), "SALES".to_owned());
        let mut from_mac = saved_from(&form, oracle());
        from_mac.details.additional_fields.extend([other.clone()]);

        let valid = form.validate(oracle()).expect("a SID and a role");
        let saved = form.saved_connection(oracle(), &valid, from_mac.id, Some(&from_mac));
        let restored = ConnectForm::from_saved(&saved, oracle());

        assert_eq!(options_of(&valid.target).oracle, login);
        assert_eq!(saved.oracle_login(), login);
        assert_eq!(saved.database_to_open(), "sales");
        assert_eq!(saved.details.additional_fields.get(&other.0), Some(&other.1));
        assert_eq!((restored.options.oracle, restored.database.as_str()), (login, "sales"));
        let elsewhere = form.validate(postgres()).expect("PostgreSQL has no such login");
        assert!(options_of(&elsewhere.target).is_default());
    }

    #[test]
    fn an_oracle_url_on_the_tls_port_turns_tls_on() {
        let blank = ConnectForm::new("oracle", oracle());
        let mode = |url: &str| from_url(url, oracle(), &blank).expect("a form").tls.mode;

        assert_eq!(mode("oracle://app@db.example.com:1521/ORDERS"), TlsMode::Disable);
        assert_eq!(mode("oracle://app@db.example.com:2484/ORDERS"), TlsMode::VerifyFull);
    }

    #[test]
    fn a_url_whose_mode_the_engine_lacks_never_weakens_tls() {
        let libsql = caps(&tablepro_driver_libsql::LibsqlDriver);
        let blank = ConnectForm::new("libsql", libsql);

        let form = from_url("libsql://db.example.com:8443?sslmode=prefer", libsql, &blank).expect("a form");

        assert_eq!(form.tls.mode, blank.tls.mode);
        assert_ne!(form.tls.mode, TlsMode::Disable);
    }

    #[test]
    fn an_oracle_form_without_a_name_says_which_one_is_missing() {
        for (names_sid, message) in [
            (false, "Enter the service name of the database to open."),
            (true, "Enter the SID of the database to open."),
        ] {
            let mut form = ConnectForm {
                database: " ".to_owned(),
                ..filled("oracle", oracle())
            };
            form.options.oracle.names_sid = names_sid;

            let errors = form.validate(oracle()).err().expect("no database");

            assert!(errors.has(FormField::Database), "{errors:?}");
            assert_eq!(errors.message(), Some(message));
        }
    }

    #[test]
    fn a_seed_list_through_ssh_is_refused_on_its_row() {
        let form = ConnectForm {
            driver_id: "mongodb".to_owned(),
            options: NetworkOptions {
                dns_seed_list: true,
                ..NetworkOptions::default()
            },
            ..tunnelled(SshAuthChoice::Agent, "", "")
        };

        let errors = form.validate(mongodb()).err().expect("a seed list over SSH");

        assert!(errors.has(FormField::DnsSeedList), "{errors:?}");
    }

    #[test]
    fn redis_logs_in_with_a_password_alone_on_a_numbered_database() {
        let form = ConnectForm {
            username: String::new(),
            database: " 3 ".to_owned(),
            ..filled("redis", redis())
        };

        let valid = form.validate(redis()).expect("a password alone and a number");

        assert_eq!(network(&valid.target).2, Some("3"));
        assert_eq!(
            form.label(redis()),
            "db.example.com",
            "an empty username named the entry"
        );
        let named = ConnectForm {
            database: "sales".to_owned(),
            ..form.clone()
        };
        let errors = named.validate(redis()).err().expect("a name is not a database number");
        assert!(errors.has(FormField::Database), "{errors:?}");
        let anonymous = ConnectForm {
            username: String::new(),
            ..filled("postgres", postgres())
        };
        let errors = anonymous
            .validate(postgres())
            .err()
            .expect("PostgreSQL needs a username");
        assert!(errors.has(FormField::Username), "{errors:?}");
    }

    #[test]
    fn mysql_requires_database() {
        let empty = ConnectForm {
            database: "  ".to_owned(),
            ..filled("mysql", mysql())
        };
        let errors = empty.validate(mysql()).err().expect("MySQL needs a database");
        assert!(errors.has(FormField::Database), "{errors:?}");

        let postgres_empty = ConnectForm {
            database: String::new(),
            ..filled("postgres", postgres())
        };
        let valid = postgres_empty
            .validate(postgres())
            .expect("PostgreSQL opens the user's own database");
        assert_eq!(network(&valid.target).2, None, "an empty database was sent as a name");
    }

    #[test]
    fn client_identity_never_reaches_mssql() {
        let mut form = filled("mssql", mssql());
        form.tls.client_certificate = Some(PathBuf::from("/etc/tls/client.pem"));
        form.tls.client_key = Some(PathBuf::from("/etc/tls/client.key"));

        let valid = form.validate(mssql()).expect("the hidden rows are left out");
        assert_eq!(network(&valid.target).3.client_identity, None);

        let tls = form
            .tls
            .config(postgres().tls.as_ref().expect("tls"), TransportClass::DirectTcp);
        assert!(tls.client_identity.is_some(), "PostgreSQL lost the client certificate");
        let refused = TlsConfig {
            client_identity: tls.client_identity.clone(),
            ..TlsConfig::verify_full()
        }
        .validate(mssql().tls.as_ref().expect("tls"), TransportClass::DirectTcp)
        .expect_err("SQL Server takes no client certificate");
        assert_eq!(tls_field(&refused, &tls), FormField::ClientCertificate);
    }

    #[test]
    fn strict_keeps_the_ca_file_as_verify_full_does() {
        let mut form = filled("mssql", mssql());
        form.tls.mode = TlsMode::Strict;
        form.tls.ca_file = Some(PathBuf::from("/etc/tls/ca.pem"));

        let valid = form.validate(mssql()).expect("SQL Server offers strict");
        let tls = network(&valid.target).3;

        assert_eq!(tls.mode, TlsMode::Strict);
        assert_eq!(tls.ca_file.as_deref(), Some(Path::new("/etc/tls/ca.pem")));

        form.tls.mode = TlsMode::Require;
        let require = form.validate(mssql()).expect("valid");
        assert_eq!(network(&require.target).3.ca_file, None, "Require sent a CA file");
    }

    #[test]
    fn a_half_chosen_client_identity_points_at_the_missing_file() {
        let mut form = filled("postgres", postgres());
        form.tls.client_certificate = Some(PathBuf::from("/etc/tls/client.pem"));

        let errors = form.validate(postgres()).err().expect("an incomplete identity");

        assert!(errors.has(FormField::ClientKey), "{errors:?}");
    }

    #[test]
    fn file_driver_requires_file() {
        let form = ConnectForm::new("sqlite", sqlite());
        let errors = form.validate(sqlite()).err().expect("no file chosen");
        assert!(errors.has(FormField::File));
        assert!(
            errors.shown_on(FormField::File).is_none(),
            "an untouched row is painted red"
        );

        let path = PathBuf::from("/srv/app.db");
        let chosen = ConnectForm {
            file: Some(FileEndpoint::create_new(path.clone()).expect("absolute")),
            ..form
        };
        let valid = chosen.validate(sqlite()).expect("a file was chosen");
        let RequestTarget::File(endpoint) = valid.target else {
            panic!("expected a file target");
        };
        assert_eq!(endpoint.path(), path);
        assert_eq!(endpoint.mode(), tablepro_core::FileOpenMode::CreateNew);
    }

    #[test]
    fn ssh_key_auth_requires_path() {
        let mut form = filled("postgres", postgres());
        form.ssh = Some(SshFormState {
            host: "bastion".to_owned(),
            key_path: String::new(),
            auth: SshAuthChoice::PrivateKey,
            ..SshFormState::new(&SshEnvironment::default())
        });

        let errors = form.validate(postgres()).err().expect("a key login with no key");

        assert!(errors.has(FormField::SshKeyPath), "{errors:?}");
    }

    #[test]
    fn port_follows_endpoint_default_until_edited() {
        let mut form = ConnectForm::new("postgres", postgres());
        assert_eq!(form.port, 5432);

        form.switch_driver("mysql", mysql());
        assert_eq!(form.port, 3306);

        form.port = 6543;
        form.port_edited = true;
        form.switch_driver("mssql", mssql());
        assert_eq!(form.port, 6543, "a typed port was replaced");
    }

    #[test]
    fn driver_switch_keeps_host_database_username() {
        let mut form = filled("postgres", postgres());

        form.switch_driver("mysql", mysql());
        form.switch_driver("sqlite", sqlite());
        form.switch_driver("mssql", mssql());

        assert_eq!(form.host, "db.example.com");
        assert_eq!(form.database, "sales");
        assert_eq!(form.username, "app");
    }

    #[test]
    fn the_server_name_row_shows_where_the_driver_can_check_another_name() {
        assert!(!driver_shows_server_name(Some(mysql()), TransportClass::DirectTcp));
        assert!(driver_shows_server_name(Some(mysql()), TransportClass::SshForward));
        assert!(driver_shows_server_name(Some(mysql()), TransportClass::LocalSocket));
        assert!(driver_shows_server_name(Some(postgres()), TransportClass::DirectTcp));
        assert!(!driver_shows_server_name(Some(sqlite()), TransportClass::DirectTcp));
        assert!(!driver_shows_server_name(None, TransportClass::SshForward));
    }

    #[test]
    fn hidden_fields_are_omitted_from_request() {
        let sql_server = &mssql_with_kerberos();
        let mut form = filled("mssql", sql_server);
        form.auth = AuthMode::Kerberos;
        form.tls.mode = TlsMode::Disable;
        form.tls.ca_file = Some(PathBuf::from("/etc/tls/ca.pem"));
        form.tls.server_name = "db.internal".to_owned();

        let valid = form.validate(sql_server).expect("valid");
        let (_, credentials, _, tls) = network(&valid.target);
        assert!(matches!(credentials, Credentials::Integrated), "a password was sent");
        assert_eq!(tls, &TlsConfig::disabled(), "Disable still carried TLS files");

        let mut mysql_form = filled("mysql", mysql());
        mysql_form.tls.server_name = "db.internal".to_owned();
        let direct = mysql_form.validate(mysql()).expect("valid");
        assert_eq!(
            network(&direct.target).3.server_name,
            None,
            "MySQL cannot override the name over direct TCP"
        );

        let mut file_form = ConnectForm::new("sqlite", sqlite());
        file_form.host = "db.example.com".to_owned();
        file_form.ssh = Some(SshFormState::new(&SshEnvironment::default()));
        file_form.file = Some(FileEndpoint::open_existing(PathBuf::from("/srv/app.db")).expect("absolute"));
        let file = file_form.validate(sqlite()).expect("valid");
        assert!(matches!(file.target, RequestTarget::File(_)));
        assert!(file.ssh.is_none());
    }

    #[test]
    fn a_kerberos_form_saves_no_username_and_keeps_no_password() {
        let sql_server = &mssql_with_kerberos();
        let form = ConnectForm {
            auth: AuthMode::Kerberos,
            ..filled("mssql", sql_server)
        };
        let valid = form.validate(sql_server).expect("valid");

        let entry = form.saved_connection(sql_server, &valid, Uuid::new_v4(), None);

        assert_eq!(entry.username, "");
        assert_eq!(entry.login_mode(), AuthMode::Kerberos);
        assert!(form.secrets_to_store(&valid, &entry).is_empty());
    }

    fn token_form(token: &str) -> ConnectForm {
        ConnectForm {
            auth: AuthMode::EntraToken,
            password: SecretString::from(token),
            ..filled("mssql", mssql())
        }
    }

    #[test]
    fn a_token_form_signs_in_with_the_token_and_keeps_it_as_the_password() {
        let form = token_form("eyJ0.eyJh.c2ln");
        let valid = form.validate(mssql()).expect("valid");

        let entry = form.saved_connection(mssql(), &valid, Uuid::new_v4(), None);

        assert!(matches!(
            network(&valid.target).1,
            Credentials::AccessToken(token) if token.expose_secret() == "eyJ0.eyJh.c2ln"
        ));
        assert_eq!(entry.login_mode(), AuthMode::EntraToken);
        assert_eq!(entry.username, "");
        assert_eq!(entry.name, "db.example.com");
        let stored = form.secrets_to_store(&valid, &entry);
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].kind, SecretKind::DatabasePassword);
        assert_eq!(stored[0].secret.expose_secret(), "eyJ0.eyJh.c2ln");
        assert_eq!(ConnectForm::from_saved(&entry, mssql()).auth, AuthMode::EntraToken);
    }

    #[test]
    fn a_token_that_cannot_be_sent_is_marked_on_its_row() {
        let broken = token_form("eyJ0 eyJh").validate(mssql()).err().expect("a broken token");
        let mut clear = token_form("eyJ0");
        clear.tls.mode = TlsMode::Disable;
        let clear = clear.validate(mssql()).err().expect("no encryption");

        assert_eq!(broken.fields().collect::<Vec<_>>(), [FormField::AccessToken]);
        assert_eq!(clear.fields().collect::<Vec<_>>(), [FormField::Encryption]);
    }

    #[test]
    fn a_saved_password_never_becomes_the_token_nor_the_token_a_password() {
        let password = filled("mssql", mssql());
        let valid = password.validate(mssql()).expect("valid");
        let with_password = password.saved_connection(mssql(), &valid, Uuid::new_v4(), None);
        let token = token_form("eyJ0");
        let valid = token.validate(mssql()).expect("valid");
        let with_token = token.saved_connection(mssql(), &valid, Uuid::new_v4(), None);
        let mut kerberos = with_password.clone();
        kerberos.set_login_mode(AuthMode::Kerberos);
        let change = |form: ConnectForm, original: &SavedConnection| {
            let form = ConnectForm {
                password: SecretString::from(String::new()),
                ..form
            };
            let valid = form.validate(mssql()).expect("valid");
            form.secret_changes(original, mssql(), &valid).database_password
        };

        assert!(matches!(change(token_form(""), &with_password), SecretChange::Remove));
        assert!(matches!(change(token_form(""), &kerberos), SecretChange::Remove));
        assert!(matches!(
            change(filled("mssql", mssql()), &with_token),
            SecretChange::Remove
        ));
        assert!(matches!(change(token_form(""), &with_token), SecretChange::Keep));
    }

    #[test]
    fn an_edit_of_a_browser_sign_in_from_the_mac_leaves_its_method_alone() {
        let form = filled("mssql", mssql());
        let valid = form.validate(mssql()).expect("valid");
        let mut mac = form.saved_connection(mssql(), &valid, Uuid::new_v4(), None);
        mac.details
            .additional_fields
            .insert("mssqlAuthMethod".to_owned(), "entra".to_owned());

        let edited = form.saved_connection(mssql(), &valid, mac.id, Some(&mac));

        assert_eq!(edited.details, mac.details);
    }

    #[test]
    fn remember_off_keeps_no_password_and_forgets_the_old_one() {
        let remembering = filled("postgres", postgres());
        let valid = remembering.validate(postgres()).expect("valid");
        let entry = remembering.saved_connection(postgres(), &valid, Uuid::new_v4(), None);
        let stored = remembering.secrets_to_store(&valid, &entry);
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].kind, SecretKind::DatabasePassword);
        assert_eq!(stored[0].secret.expose_secret(), "s3cret");
        assert!(remembering.secrets_to_forget(&valid).is_empty());

        let forgetting = ConnectForm {
            remember_password: false,
            ..remembering
        };
        assert!(forgetting.secrets_to_store(&valid, &entry).is_empty());
        assert_eq!(forgetting.secrets_to_forget(&valid), vec![SecretKind::DatabasePassword]);
    }

    #[test]
    fn a_saved_entry_fills_the_form_it_was_saved_from() {
        let mut form = filled("postgres", postgres());
        form.port = 6543;
        form.port_edited = true;
        form.tls.mode = TlsMode::VerifyFull;
        form.tls.mode_chosen = true;
        form.tls.ca_file = Some(PathBuf::from("/etc/tls/ca.pem"));
        form.ssh = Some(SshFormState {
            host: "bastion".to_owned(),
            auth: SshAuthChoice::Agent,
            ..SshFormState::new(&SshEnvironment::default())
        });
        let valid = form.validate(postgres()).expect("valid");
        let entry = form.saved_connection(postgres(), &valid, Uuid::new_v4(), None);

        let refilled = ConnectForm::from_saved(&entry, postgres());

        assert_eq!(refilled.host, "db.example.com");
        assert_eq!(refilled.port, 6543);
        assert!(refilled.port_edited);
        assert_eq!(refilled.tls, form.tls);
        let ssh = refilled.ssh.expect("the SSH section came back");
        assert_eq!(ssh.host, "bastion");
        assert_eq!(entry.ssh.as_ref().map(|ssh| &ssh.auth), Some(&SavedSshAuth::Agent));
    }

    fn saved_from(form: &ConnectForm, caps: &DriverCapabilities) -> SavedConnection {
        let valid = form.validate(caps).expect("valid");
        form.saved_connection(caps, &valid, Uuid::new_v4(), None)
    }

    fn changes(form: &ConnectForm, original: &SavedConnection, caps: &DriverCapabilities) -> SecretChanges {
        let valid = form.validate(caps).expect("valid");
        form.secret_changes(original, postgres(), &valid)
    }

    fn is_keep(change: &SecretChange) -> bool {
        matches!(change, SecretChange::Keep)
    }

    fn is_remove(change: &SecretChange) -> bool {
        matches!(change, SecretChange::Remove)
    }

    fn replaced_with(change: &SecretChange) -> Option<&str> {
        match change {
            SecretChange::Replace(secret) => Some(secret.expose_secret()),
            SecretChange::Keep | SecretChange::Remove => None,
        }
    }

    #[test]
    fn connect_form_from_saved_prefills_without_secrets() {
        let mut typed = filled("postgres", postgres());
        typed.name = "Shop".to_owned();
        typed.safe_mode = SafeModeLevel::Alert;
        let saved = saved_from(&typed, postgres());

        let form = ConnectForm::from_saved(&saved, postgres());

        assert_eq!(form.name, "Shop");
        assert_eq!(form.host, "db.example.com");
        assert_eq!(form.database, "sales");
        assert_eq!(form.username, "app");
        assert_eq!(form.safe_mode, SafeModeLevel::Alert);
        assert_eq!(form.password.expose_secret(), "", "a secret reached the form");
    }

    #[test]
    fn a_name_that_is_where_it_connects_follows_the_host() {
        let saved = saved_from(&filled("postgres", postgres()), postgres());
        assert_eq!(saved.name, "app@db.example.com");

        let mut form = ConnectForm::from_saved(&saved, postgres());
        assert_eq!(form.name, "", "the derived name was copied into the Name row");
        form.host = "db2.example.com".to_owned();

        assert_eq!(saved_from(&form, postgres()).name, "app@db2.example.com");
        form.name = "  Shop ".to_owned();
        assert_eq!(saved_from(&form, postgres()).name, "Shop");
    }

    #[test]
    fn the_tags_and_icon_go_through_the_form_and_back() {
        let tag = Uuid::new_v4();
        let saved = SavedConnection {
            tags: vec![tag],
            icon: Some(LibraryIcon::Named(ConnectionIcon::Shield)),
            ..saved_from(&filled("postgres", postgres()), postgres())
        };

        let form = ConnectForm::from_saved(&saved, postgres());
        assert_eq!(form.tags, [tag]);
        assert_eq!(form.icon, Some(ConnectionIcon::Shield));

        let untagged = ConnectForm {
            tags: Vec::new(),
            icon: None,
            ..form
        };
        let valid = untagged.validate(postgres()).expect("valid");
        let written = untagged.saved_connection(postgres(), &valid, saved.id, Some(&saved));
        assert!(written.tags.is_empty(), "the entry's tags came back over the form's");
        assert_eq!(written.icon, None);
    }

    #[test]
    fn an_edit_keeps_what_it_shows_rounded_up() {
        let stored = SavedConnection {
            safe_mode: SafeModeLevel::SafeModeFull,
            ai_policy: AiPolicy::AppDefault,
            tls: TlsConfig {
                mode: TlsMode::VerifyCa,
                ..TlsConfig::verify_full()
            },
            ..saved_from(&filled("postgres", postgres()), postgres())
        };
        let mut form = ConnectForm::from_saved(&stored, postgres());
        assert_eq!(form.safe_mode, SafeModeLevel::ReadOnly);
        form.tls.mode = TlsMode::VerifyFull;

        let valid = form.validate(postgres()).expect("valid");
        let written = form.saved_connection(postgres(), &valid, stored.id, Some(&stored));

        assert_eq!(written.tls.mode, TlsMode::VerifyCa);
        assert_eq!(written.safe_mode, SafeModeLevel::SafeModeFull);
        assert_eq!(written.ai_policy, AiPolicy::AppDefault);
    }

    #[test]
    fn a_reopened_entry_keeps_the_name_the_user_gave_it() {
        let form = filled("postgres", postgres());
        let valid = form.validate(postgres()).expect("valid");
        let renamed = SavedConnection {
            name: "Shop".to_owned(),
            ..saved_from(&form, postgres())
        };

        let submitted = form.submitted_connection(postgres(), &valid, renamed.id, Some(&renamed));
        assert_eq!(submitted.name, "Shop", "the connect undid the rename");

        let named = ConnectForm {
            name: "Shop (EU)".to_owned(),
            ..form.clone()
        };
        let valid = named.validate(postgres()).expect("valid");
        assert_eq!(
            named
                .submitted_connection(postgres(), &valid, renamed.id, Some(&renamed))
                .name,
            "Shop (EU)"
        );
    }

    #[test]
    fn a_derived_name_follows_the_form_on_a_connect() {
        let derived = saved_from(&filled("postgres", postgres()), postgres());
        let moved = ConnectForm {
            host: "db2.example.com".to_owned(),
            ..filled("postgres", postgres())
        };
        let valid = moved.validate(postgres()).expect("valid");

        let submitted = moved.submitted_connection(postgres(), &valid, derived.id, Some(&derived));

        assert_eq!(submitted.name, "app@db2.example.com");
    }

    #[test]
    fn typed_secrets_ignore_remember() {
        let mut form = filled("postgres", postgres());
        form.remember_password = false;
        let valid = form.validate(postgres()).expect("valid");
        assert_eq!(form.typed_secrets(&valid), [SecretKind::DatabasePassword]);

        form.password = SecretString::from(String::new());
        let valid = form.validate(postgres()).expect("valid");
        assert!(form.typed_secrets(&valid).is_empty());

        let tunnelled = tunnelled(SshAuthChoice::PrivateKey, "/home/u/.ssh/id_ed25519", "phrase");
        let valid = tunnelled.validate(postgres()).expect("valid");
        assert_eq!(
            tunnelled.typed_secrets(&valid),
            [SecretKind::DatabasePassword, SecretKind::SshPassphrase]
        );
    }

    #[test]
    fn secret_changes_from_form() {
        let original = saved_from(&filled("postgres", postgres()), postgres());
        let mut form = ConnectForm::from_saved(&original, postgres());

        let untouched = changes(&form, &original, postgres());
        assert!(is_keep(&untouched.database_password));
        assert!(is_keep(&untouched.ssh_password));
        assert!(is_keep(&untouched.ssh_passphrase));

        form.password = SecretString::from("n3w");
        assert_eq!(
            replaced_with(&changes(&form, &original, postgres()).database_password),
            Some("n3w")
        );

        form.remember_password = false;
        assert!(is_remove(&changes(&form, &original, postgres()).database_password));

        let sql_server = &mssql_with_kerberos();
        let kerberos_original = saved_from(&filled("mssql", sql_server), sql_server);
        let kerberos = ConnectForm {
            auth: AuthMode::Kerberos,
            ..ConnectForm::from_saved(&kerberos_original, sql_server)
        };
        let valid = kerberos.validate(sql_server).expect("valid");
        let moved = kerberos.secret_changes(&kerberos_original, sql_server, &valid);
        assert!(
            is_remove(&moved.database_password),
            "Password to Kerberos left the password stored"
        );
    }

    #[test]
    fn a_file_connection_has_no_password_to_remove() {
        let form = ConnectForm {
            file: Some(FileEndpoint::open_existing(PathBuf::from("/srv/app.db")).expect("absolute")),
            ..ConnectForm::new("sqlite", sqlite())
        };
        let original = saved_from(&form, sqlite());
        let valid = form.validate(sqlite()).expect("valid");

        let changes = form.secret_changes(&original, sqlite(), &valid);

        assert!(
            is_keep(&changes.database_password),
            "a file connection's edit asks the keyring"
        );
    }

    fn encrypted(key: &str) -> ConnectForm {
        ConnectForm {
            file: Some(FileEndpoint::open_existing(PathBuf::from("/srv/notes.db")).expect("absolute")),
            password: SecretString::from(key),
            ..ConnectForm::new("sqlite", sqlite())
        }
    }

    fn key_of(valid: &ValidatedForm) -> Option<String> {
        let RequestTarget::File(file) = &valid.target else {
            panic!("expected a file");
        };
        file.key()
            .and_then(FileKey::as_given)
            .map(|key| key.expose_secret().to_owned())
    }

    #[test]
    fn a_files_key_is_sent_with_it_and_kept_as_its_password() {
        let form = encrypted("the key");
        let valid = form.validate(sqlite()).expect("valid");
        let entry = form.saved_connection(sqlite(), &valid, Uuid::new_v4(), None);

        assert_eq!(key_of(&valid).as_deref(), Some("the key"));
        let stored = form.secrets_to_store(&valid, &entry);
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].kind, SecretKind::DatabasePassword);
        assert_eq!(stored[0].secret.expose_secret(), "the key");
        assert_eq!(form.typed_secrets(&valid), [SecretKind::DatabasePassword]);

        let forgetting = ConnectForm {
            remember_password: false,
            ..form
        };
        assert!(forgetting.secrets_to_store(&valid, &entry).is_empty());
        assert_eq!(forgetting.secrets_to_forget(&valid), [SecretKind::DatabasePassword]);
    }

    #[test]
    fn a_file_without_a_key_asks_nothing_of_the_keyring() {
        let form = encrypted("");
        let valid = form.validate(sqlite()).expect("valid");
        let entry = form.saved_connection(sqlite(), &valid, Uuid::new_v4(), None);

        assert_eq!(key_of(&valid), None);
        assert!(form.secrets_to_store(&valid, &entry).is_empty());
        assert!(form.secrets_to_forget(&valid).is_empty());
        assert!(form.typed_secrets(&valid).is_empty());
    }

    #[test]
    fn a_key_is_never_sent_to_an_engine_without_encryption() {
        let form = ConnectForm {
            driver_id: "duckdb".to_owned(),
            ..encrypted("the key")
        };

        let valid = form.validate(duckdb()).expect("valid");

        assert_eq!(key_of(&valid), None);
        assert!(form.typed_secrets(&valid).is_empty());
    }

    #[test]
    fn an_edit_never_turns_a_password_into_a_key_or_a_key_into_a_password() {
        let server = saved_from(&filled("postgres", postgres()), postgres());
        let file = saved_from(&encrypted("the key"), sqlite());
        let to_file = |form: &ConnectForm| {
            let valid = form.validate(sqlite()).expect("valid");
            form.secret_changes(&server, postgres(), &valid).database_password
        };
        let to_server = |form: &ConnectForm| {
            let valid = form.validate(postgres()).expect("valid");
            form.secret_changes(&file, sqlite(), &valid).database_password
        };
        let no_password = ConnectForm {
            password: SecretString::default(),
            ..filled("postgres", postgres())
        };

        assert!(
            is_remove(&to_file(&encrypted(""))),
            "the password became the file's key"
        );
        assert_eq!(replaced_with(&to_file(&encrypted("new"))), Some("new"));
        assert!(
            is_remove(&to_server(&no_password)),
            "the key became the server's password"
        );
        assert_eq!(
            replaced_with(&to_server(&filled("postgres", postgres()))),
            Some("s3cret")
        );
    }

    #[test]
    fn an_edit_of_a_file_keeps_replaces_or_drops_its_key() {
        let original = saved_from(&encrypted("the key"), sqlite());
        let change = |form: &ConnectForm| {
            let valid = form.validate(sqlite()).expect("valid");
            form.secret_changes(&original, sqlite(), &valid).database_password
        };

        assert!(is_keep(&change(&encrypted(""))));
        assert_eq!(replaced_with(&change(&encrypted("new"))), Some("new"));
        assert!(is_remove(&change(&ConnectForm {
            remember_password: false,
            ..encrypted("")
        })));
    }

    fn tunnelled(auth: SshAuthChoice, key_path: &str, passphrase: &str) -> ConnectForm {
        ConnectForm {
            ssh: Some(SshFormState {
                host: "bastion".to_owned(),
                auth,
                key_path: key_path.to_owned(),
                password: SecretString::from(String::new()),
                passphrase: SecretString::from(passphrase),
                ..SshFormState::new(&SshEnvironment::default())
            }),
            ..filled("postgres", postgres())
        }
    }

    #[test]
    fn an_ssh_secret_the_edit_no_longer_uses_is_removed() {
        let mut by_password = tunnelled(SshAuthChoice::Password, "", "");
        if let Some(ssh) = by_password.ssh.as_mut() {
            ssh.password = SecretString::from("tunnel");
        }
        let original = saved_from(&by_password, postgres());

        let agent = tunnelled(SshAuthChoice::Agent, "", "");
        assert!(is_remove(&changes(&agent, &original, postgres()).ssh_password));
        let kept = tunnelled(SshAuthChoice::Password, "", "");
        assert!(is_keep(&changes(&kept, &original, postgres()).ssh_password));
    }

    #[test]
    fn a_passphrase_goes_with_its_key_file() {
        let original = saved_from(
            &tunnelled(SshAuthChoice::PrivateKey, "/home/u/.ssh/id_ed25519", "phrase"),
            postgres(),
        );
        assert!(original.has_stored_passphrase());

        let same_key = tunnelled(SshAuthChoice::PrivateKey, "/home/u/.ssh/id_ed25519", "");
        assert!(is_keep(&changes(&same_key, &original, postgres()).ssh_passphrase));
        let other_key = tunnelled(SshAuthChoice::PrivateKey, "/home/u/.ssh/id_rsa", "");
        assert!(is_remove(&changes(&other_key, &original, postgres()).ssh_passphrase));
        let typed = tunnelled(SshAuthChoice::PrivateKey, "/home/u/.ssh/id_rsa", "other");
        assert_eq!(
            replaced_with(&changes(&typed, &original, postgres()).ssh_passphrase),
            Some("other")
        );
        let untunnelled = filled("postgres", postgres());
        assert!(is_remove(&changes(&untunnelled, &original, postgres()).ssh_passphrase));
    }

    fn from_url(url: &str, caps: &DriverCapabilities, current: &ConnectForm) -> Result<ConnectForm, ConfigError> {
        let parsed = tablepro_core::connection_url::parse(url).expect("a URL");
        ConnectForm::from_url(parsed, caps, current)
    }

    #[test]
    fn a_url_fills_where_and_how_to_log_in_and_keeps_the_rest() {
        let current = ConnectForm {
            name: "Billing".to_owned(),
            safe_mode: SafeModeLevel::ReadOnly,
            tags: vec![Uuid::new_v4()],
            ..filled("mysql", mysql())
        };

        let form = from_url(
            "postgresql://ada:p%40ss@db.neon.tech:6543/shop?sslmode=require",
            postgres(),
            &current,
        )
        .expect("a form");

        assert_eq!(form.driver_id, "postgres");
        assert_eq!(
            (form.host.as_str(), form.port, form.port_edited),
            ("db.neon.tech", 6543, true)
        );
        assert_eq!((form.database.as_str(), form.username.as_str()), ("shop", "ada"));
        assert_eq!(form.password.expose_secret(), "p@ss");
        assert_eq!(form.tls.mode, TlsMode::Require);
        assert_eq!(form.name, "Billing");
        assert_eq!(form.safe_mode, SafeModeLevel::ReadOnly);
        assert_eq!(form.tags, current.tags);

        let defaulted = from_url(
            "postgres://ada@db.example.com/shop?sslmode=prefer",
            postgres(),
            &current,
        )
        .expect("a form");
        assert_eq!((defaulted.port, defaulted.port_edited), (5432, false));
        assert_eq!(defaulted.tls.mode, ConnectForm::new("postgres", postgres()).tls.mode);
        assert!(defaulted.password.expose_secret().is_empty());
    }

    #[test]
    fn a_mysql_socket_url_with_a_ca_file_keeps_the_certificate_check() {
        let form = from_url(
            "mysql://app:secret@localhost/db?socket=%2Ftmp%2Fmysql.sock&ssl-ca=%2Fetc%2Fdb-ca.pem",
            mysql(),
            &ConnectForm::new("mysql", mysql()),
        )
        .expect("a form");

        let valid = form
            .validate(mysql())
            .expect("a socket connection that checks its certificate");
        let (endpoint, _, _, tls) = network(&valid.target);
        assert_eq!(endpoint.host(), "/tmp/mysql.sock");
        assert_eq!(tls.mode, TlsMode::VerifyFull);
        assert_eq!(tls.ca_file.as_deref(), Some(Path::new("/etc/db-ca.pem")));
    }

    #[test]
    fn a_url_that_requires_channel_binding_keeps_it_for_postgresql_only() {
        let form = from_url(
            "postgresql://alex:pw@ep-cool.neon.tech/db?sslmode=require&channel_binding=require",
            postgres(),
            &ConnectForm::new("postgres", postgres()),
        )
        .expect("a form");

        let valid = form.validate(postgres()).expect("a valid form");
        assert!(options_of(&valid.target).channel_binding);
        let saved = form.saved_connection(postgres(), &valid, Uuid::new_v4(), None);
        assert!(ConnectForm::from_saved(&saved, postgres()).options.channel_binding);
        let elsewhere = form.validate(mysql()).expect("MySQL has no channel binding");
        assert!(!options_of(&elsewhere.target).channel_binding);
    }

    #[test]
    fn a_url_password_goes_to_the_keyring_and_never_into_the_saved_entry() {
        let form = from_url(
            "postgresql://ada:Url-Secret-42@db.example.com/shop",
            postgres(),
            &ConnectForm::new("postgres", postgres()),
        )
        .expect("a form");

        let valid = form.validate(postgres()).expect("a valid form");
        let saved = form.saved_connection(postgres(), &valid, Uuid::new_v4(), None);
        let secrets = form.secrets_to_store(&valid, &saved);

        let written = serde_json::to_string(&saved).expect("the entry");
        assert!(!written.contains("Url-Secret-42"), "{written}");
        assert_eq!(secrets.len(), 1);
        assert_eq!(secrets[0].kind, SecretKind::DatabasePassword);
        assert_eq!(secrets[0].secret.expose_secret(), "Url-Secret-42");
    }

    #[test]
    fn a_read_only_file_url_opens_read_only_and_a_name_mysql_cannot_check_is_refused() {
        let blank = ConnectForm::new("sqlite", sqlite());
        let form = from_url("sqlite:///home/ada/app.db?mode=ro", sqlite(), &blank).expect("a form");
        assert_eq!(form.safe_mode, SafeModeLevel::ReadOnly);

        let refused = from_url(
            "mysql://u:p@db.example.com/app?ssl-mode=VERIFY_IDENTITY&hostNameInCertificate=db.internal",
            mysql(),
            &ConnectForm::new("mysql", mysql()),
        );
        assert_eq!(
            refused.err(),
            Some(ConfigError::ServerNameOverrideUnsupported {
                route: TransportClass::DirectTcp
            })
        );
        let named = from_url(
            "postgresql://u:p@db.example.com/app?sslmode=verify-full&hostNameInCertificate=db.internal",
            postgres(),
            &ConnectForm::new("postgres", postgres()),
        )
        .expect("PostgreSQL checks any name");
        assert_eq!(named.tls.server_name, "db.internal");
    }

    #[test]
    fn a_file_url_opens_the_file_and_a_relative_one_is_refused() {
        let blank = ConnectForm::new("sqlite", sqlite());
        let form = from_url("sqlite:///home/ada/app.db", sqlite(), &blank).expect("a form");
        assert_eq!(
            form.file.as_ref().map(FileEndpoint::path),
            Some(Path::new("/home/ada/app.db"))
        );
        assert_eq!(
            from_url("sqlite://app.db", sqlite(), &blank).err(),
            Some(ConfigError::RelativePath)
        );
    }

    #[test]
    fn a_url_with_no_host_is_the_default_socket() {
        let blank = ConnectForm::new("postgres", postgres());
        let form = from_url("postgresql:///shop", postgres(), &blank).expect("a form");

        assert_eq!(form.host, "/run/postgresql");
        let mysql_form = from_url("mysql://root@/shop", mysql(), &blank).expect("a form");
        assert_eq!(mysql_form.host, "/run/mysqld/mysqld.sock");
    }

    #[test]
    fn a_socket_host_connects_without_tls_or_a_tunnel() {
        let form = ConnectForm {
            host: "/run/postgresql".to_owned(),
            ..filled("postgres", postgres())
        };

        let valid = form.validate(postgres()).expect("a socket connection");
        let (endpoint, _, _, tls) = network(&valid.target);
        assert_eq!(endpoint.host(), "/run/postgresql");
        assert_eq!(tls, &TlsConfig::disabled());
        assert_eq!(valid.target.transport_class(), Some(TransportClass::LocalSocket));

        let tunnelled_socket = ConnectForm {
            host: "/run/postgresql".to_owned(),
            ..tunnelled(SshAuthChoice::Agent, "", "")
        };
        let errors = tunnelled_socket
            .validate(postgres())
            .err()
            .expect("no tunnel to a socket");
        assert_eq!(
            errors.shown_on(FormField::Host).map(|problem| problem.message.clone()),
            Some(config_message(&ConfigError::LocalSocketOverSsh))
        );
        let mongo_socket = ConnectForm {
            host: "/run/mongodb".to_owned(),
            ..filled("mongodb", mongodb())
        };
        let errors = mongo_socket.validate(mongodb()).err().expect("no socket for MongoDB");
        assert!(errors.has(FormField::Host), "{errors:?}");
    }

    #[test]
    fn a_replica_set_is_sent_saved_and_refused_through_a_tunnel() {
        let form = from_url(
            "mongodb://ada:pw@mongo1.example.com,mongo2.example.com:27018/shop?replicaSet=rs0",
            mongodb(),
            &ConnectForm::new("mongodb", mongodb()),
        )
        .expect("a form");

        let valid = form.validate(mongodb()).expect("a replica set");
        let saved = form.saved_connection(mongodb(), &valid, Uuid::new_v4(), None);
        let restored = ConnectForm::from_saved(&saved, mongodb());
        let sent = options_of(&valid.target);
        assert_eq!(sent.replica_set.as_deref(), Some("rs0"));
        assert_eq!(sent.more_hosts, ["mongo2.example.com:27018"]);
        assert_eq!(&restored.options, sent);
        assert!(options_of(&form.validate(postgres()).expect("PostgreSQL ignores it").target).is_default());

        let through_ssh = ConnectForm {
            ssh: tunnelled(SshAuthChoice::Agent, "", "").ssh,
            ..form
        };
        let errors = through_ssh
            .validate(mongodb())
            .err()
            .expect("no host list through a tunnel");
        assert!(errors.has(FormField::MoreHosts), "{errors:?}");
    }

    #[test]
    fn a_duckdb_file_reaches_other_files_only_when_the_switch_is_on() {
        let file = FileEndpoint::open_existing(PathBuf::from("/home/me/sales.duckdb")).unwrap();
        let reach = |form: &ConnectForm| match form.validate(duckdb()).expect("a file").target {
            RequestTarget::File(endpoint) => endpoint.allows_file_access(),
            RequestTarget::Network { .. } => panic!("a network target"),
        };
        let new = ConnectForm {
            file: Some(file.clone()),
            ..ConnectForm::new("duckdb", duckdb())
        };
        let allowed = ConnectForm {
            allows_file_access: true,
            ..new.clone()
        };

        let saved_off = new.saved_connection(duckdb(), &new.validate(duckdb()).unwrap(), Uuid::new_v4(), None);
        let saved_on = allowed.saved_connection(duckdb(), &allowed.validate(duckdb()).unwrap(), Uuid::new_v4(), None);

        assert!(!reach(&new));
        assert!(reach(&allowed));
        assert!(!saved_off.allows_file_access());
        assert_eq!(
            saved_off
                .details
                .additional_fields
                .get(tablepro_storage::ALLOW_FILE_ACCESS_FIELD)
                .map(String::as_str),
            Some("false"),
            "a new connection writes its choice down"
        );
        assert!(saved_on.allows_file_access());
        assert!(ConnectForm::from_saved(&saved_on, duckdb()).allows_file_access);
    }

    #[test]
    fn an_edit_moves_the_mac_s_file_with_this_one_and_a_rename_touches_neither() {
        let path = |saved: &SavedConnection, field: &str| saved.details.additional_fields.get(field).cloned();
        let edited = |form: &ConnectForm, saved: &SavedConnection| {
            form.saved_connection(
                duckdb(),
                &form.validate(duckdb()).expect("a file"),
                saved.id,
                Some(saved),
            )
        };
        let new = ConnectForm {
            file: Some(FileEndpoint::open_existing(PathBuf::from("/var/mobile/sales.duckdb")).unwrap()),
            allows_file_access: true,
            ..ConnectForm::new("duckdb", duckdb())
        };
        let mut from_the_mac = new.saved_connection(duckdb(), &new.validate(duckdb()).unwrap(), Uuid::new_v4(), None);
        from_the_mac
            .details
            .additional_fields
            .insert("duckdbFilePath".to_owned(), "/srv/sales.duckdb".to_owned());
        from_the_mac.open_mac_file();

        let form = ConnectForm::from_saved(&from_the_mac, duckdb());
        assert_eq!(
            form.file.as_ref().map(FileEndpoint::path),
            Some(Path::new("/srv/sales.duckdb"))
        );
        assert!(!form.allows_file_access, "it was given for another device's file");

        let renamed = edited(
            &ConnectForm {
                name: "Store".to_owned(),
                ..form.clone()
            },
            &from_the_mac,
        );
        assert_eq!(renamed.recorded_database(), "/var/mobile/sales.duckdb");
        assert_eq!(path(&renamed, "duckdbFilePath").as_deref(), Some("/srv/sales.duckdb"));
        assert_eq!(
            path(&renamed, tablepro_storage::FILE_ACCESS_PATH_FIELD).as_deref(),
            Some("/var/mobile/sales.duckdb")
        );

        let moved = edited(
            &ConnectForm {
                file: Some(FileEndpoint::open_existing(PathBuf::from("/srv/other.duckdb")).unwrap()),
                ..form
            },
            &from_the_mac,
        );
        assert_eq!(
            (moved.database.as_str(), moved.recorded_database()),
            ("/srv/other.duckdb", "/srv/other.duckdb")
        );
        assert_eq!(path(&moved, "duckdbFilePath").as_deref(), Some("/srv/other.duckdb"));
        assert_eq!(path(&moved, tablepro_storage::FILE_ACCESS_PATH_FIELD), None);
    }

    #[test]
    fn a_file_edit_names_the_file_the_form_was_filled_with_and_only_a_changed_choice() {
        let new = ConnectForm {
            file: Some(FileEndpoint::open_existing(PathBuf::from("/srv/sales.duckdb")).unwrap()),
            ..ConnectForm::new("duckdb", duckdb())
        };
        let saved = new.saved_connection(duckdb(), &new.validate(duckdb()).unwrap(), Uuid::new_v4(), None);
        let form = ConnectForm::from_saved(&saved, duckdb());
        let edit = |form: &ConnectForm, existing| {
            form.file_edit(&form.validate(duckdb()).expect("a file"), existing)
                .expect("a file's edit")
        };
        let with = |file: &str, access| FileEdit {
            from: Some("/srv/sales.duckdb".to_owned()),
            file: file.to_owned(),
            access,
        };
        let allowing = ConnectForm {
            allows_file_access: true,
            ..form.clone()
        };
        let moving = ConnectForm {
            file: Some(FileEndpoint::open_existing(PathBuf::from("/srv/other.duckdb")).unwrap()),
            ..form.clone()
        };

        assert_eq!(edit(&form, Some(&saved)), with("/srv/sales.duckdb", None));
        assert_eq!(edit(&allowing, Some(&saved)), with("/srv/sales.duckdb", Some(true)));
        assert_eq!(edit(&moving, Some(&saved)), with("/srv/other.duckdb", Some(false)));
        assert_eq!(
            edit(&form, None),
            FileEdit {
                from: None,
                ..with("/srv/sales.duckdb", Some(false))
            }
        );
        let server = filled("postgres", postgres());
        assert_eq!(
            server.file_edit(&server.validate(postgres()).expect("valid"), None),
            None
        );
    }

    #[test]
    fn a_file_whose_path_is_not_text_is_refused_before_it_names_another_file() {
        use std::os::unix::ffi::OsStrExt as _;

        let path = Path::new(std::ffi::OsStr::from_bytes(b"/home/me/a\xff.duckdb"));
        let form = ConnectForm {
            file: Some(FileEndpoint::open_existing(path.to_owned()).unwrap()),
            allows_file_access: true,
            ..ConnectForm::new("duckdb", duckdb())
        };

        let errors = form.validate(duckdb()).err().expect("a path a connection cannot name");

        assert_eq!(
            errors.shown_on(FormField::File).map(|problem| problem.message.as_str()),
            Some(
                "/home/me/a\u{fffd}.duckdb is not valid UTF-8, so a connection cannot name it. Rename the file or its \
                 folder, then choose it again."
            )
        );
    }

    #[test]
    fn a_sqlite_file_carries_no_file_access_field() {
        let form = ConnectForm {
            file: Some(FileEndpoint::open_existing(PathBuf::from("/home/me/app.db")).unwrap()),
            allows_file_access: true,
            ..ConnectForm::new("sqlite", sqlite())
        };
        let valid = form.validate(sqlite()).expect("a file");
        let saved = form.saved_connection(sqlite(), &valid, Uuid::new_v4(), None);

        assert!(
            !saved
                .details
                .additional_fields
                .contains_key(tablepro_storage::ALLOW_FILE_ACCESS_FIELD)
        );
        assert!(matches!(valid.target, RequestTarget::File(endpoint) if !endpoint.allows_file_access()));
    }
}
