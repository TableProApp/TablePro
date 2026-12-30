use std::collections::BTreeMap;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tablepro_core::credentials::SecretKind;
use tablepro_core::{AiPolicy, AuthMode, ExternalAccess, NetworkOptions, SafeModeLevel, TlsConfig};
use uuid::Uuid;

use super::details::{ConnectionDetails, DeviceOnly};
use super::field_trust;
use super::ssh::{SavedSshAuth, SavedSshConfig};
use crate::lenient::Identified;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedConnection {
    pub id: Uuid,
    // As stored: an edit, a form and a file import write it as `name_rules::shown` gives it.
    pub name: String,
    pub driver_id: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub username: String,
    /// Required, with no default: guessing a mode for a file that lost it
    /// could silently connect in the clear.
    pub tls: TlsConfig,
    /// Required, with no default: guessing Off for a file that lost it
    /// would drop a guard the user set.
    pub safe_mode: SafeModeLevel,
    /// What MCP clients may do here.
    pub external_access: ExternalAccess,
    /// What the AI assistant may send from here.
    pub ai_policy: AiPolicy,
    /// The editor's query timeout here, in seconds, zero for none. A
    /// connection that never set one leaves it out and follows the one in
    /// Preferences.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_timeout_secs: Option<u32>,
    #[serde(default)]
    pub auth_mode: AuthMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SavedSshConfig>,
    // The picker's Recent section reads it; `None` for one never opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_opened_at: Option<DateTime<Utc>>,
    /// A colour the user put on this connection to tell production
    /// apart from staging at a glance. `None` until they pick one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<crate::ConnectionColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<Uuid>,
    /// Counts only while the connection has no group, whose top-level group decides otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    /// Every write numbers each group's connections from 0 again.
    #[serde(default)]
    pub order: u32,
    /// Ids from the list's tags. Every picker shows them in the list's
    /// order, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Uuid>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::library_icon::connection_field"
    )]
    pub icon: Option<crate::LibraryIcon>,
    /// What the engine reads beyond host, port and database, such as a
    /// MongoDB DNS seed list. Only the engines that offer an option set
    /// it.
    #[serde(default, skip_serializing_if = "NetworkOptions::is_default")]
    pub options: NetworkOptions,
    #[serde(flatten)]
    pub details: ConnectionDetails,
    #[serde(flatten)]
    pub device: DeviceOnly,
    /// Keys a newer build wrote, kept as they were and written back.
    #[serde(flatten)]
    pub unknown: BTreeMap<String, Value>,
}

impl Identified for SavedConnection {
    fn id(&self) -> Uuid {
        self.id
    }
}

impl SavedConnection {
    /// What a secret of this connection belongs to, in the user's own
    /// terms. Seahorse and the credential prompt both show it, so it
    /// has to identify the connection without TablePro open.
    pub fn secret_target(&self, kind: SecretKind) -> String {
        match kind {
            SecretKind::DatabasePassword => self.database_target(),
            SecretKind::SshPassword => self.ssh_target(),
            SecretKind::SshPassphrase => self.passphrase_target(),
        }
    }

    /// Whether the keyring is meant to hold a passphrase for the SSH
    /// key. Without one the key is unencrypted, or ssh asks for it.
    pub fn has_stored_passphrase(&self) -> bool {
        matches!(
            self.ssh.as_ref().map(|ssh| &ssh.auth),
            Some(SavedSshAuth::PrivateKey {
                has_passphrase: true,
                ..
            })
        )
    }

    /// The SSH key file, when the connection names one.
    pub fn ssh_key_path(&self) -> Option<&Path> {
        match self.ssh.as_ref().map(|ssh| &ssh.auth) {
            Some(SavedSshAuth::PrivateKey { path, .. }) => path.as_deref(),
            _ => None,
        }
    }

    /// Whether the two differ at most in how the list shows them and in what a file never carries.
    /// A field added later counts as part of the connection until it is listed here.
    pub fn connects_like(&self, other: &Self) -> bool {
        // With the database the record names, which a file carries beside the Mac's file and `portable` would drop.
        let shown_alike = |saved: &Self| {
            let mut recorded = saved.clone();
            recorded.name_recorded_database();
            recorded.name_recorded_server();
            Self {
                name: String::new(),
                last_opened_at: None,
                color: None,
                group_id: None,
                project_id: None,
                order: 0,
                tags: Vec::new(),
                icon: None,
                ..recorded.portable(false)
            }
        };
        shown_alike(self) == shown_alike(other)
    }

    /// The connection as a file carries it. What this device alone holds stays out, and so does
    /// anything that would run, send or sign in on the reader's device without the import showing
    /// it: startup SQL, AI rules and tools, credential sources, profile links and plugin fields that
    /// are not portable. A key this build does not know may be either, so it stays out too.
    pub fn portable(&self, keep_local_credentials: bool) -> Self {
        let mut tls = self.tls.clone();
        tls.unknown.clear();
        let ssh = self.ssh.clone().map(|mut ssh| {
            ssh.unknown.clear();
            ssh
        });
        let mut carried = Self {
            tls,
            ssh,
            details: ConnectionDetails {
                redis_database: self.details.redis_database,
                additional_fields: field_trust::portable_fields(
                    &self.details.additional_fields,
                    keep_local_credentials,
                ),
                ..ConnectionDetails::default()
            },
            device: DeviceOnly::default(),
            unknown: BTreeMap::new(),
            ..self.clone()
        };
        // The reader types the token, so unlike a browser sign-in it uses no account of theirs.
        if self.login_mode() == AuthMode::EntraToken {
            carried.set_login_mode(AuthMode::EntraToken);
        }
        carried
    }

    fn database_target(&self) -> String {
        let mut target = String::new();
        if !self.username.is_empty() && self.login_mode() != AuthMode::EntraToken {
            target.push_str(&self.username);
            target.push('@');
        }
        target.push_str(&self.host);
        target.push(':');
        target.push_str(&self.port.to_string());
        let database = self.database_to_open();
        if !database.is_empty() {
            target.push('/');
            target.push_str(database);
        }
        target
    }

    fn ssh_target(&self) -> String {
        let Some(ssh) = &self.ssh else {
            return self.host.clone();
        };
        match ssh.username.as_deref().filter(|user| !user.is_empty()) {
            Some(user) => format!("{user}@{}", ssh.host),
            None => ssh.host.clone(),
        }
    }

    /// A passphrase belongs to a key file, so the path identifies it
    /// better than the host. Without a path the key comes from the agent
    /// or the SSH config, and the host is all there is.
    fn passphrase_target(&self) -> String {
        match self.ssh_key_path() {
            Some(path) => path.display().to_string(),
            None => self.ssh_target(),
        }
    }
}
