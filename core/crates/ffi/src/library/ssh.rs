use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;
use tablepro_storage::{
    RemoteFileAccess, SavedSshAuth, SavedSshConfig, SshJumpAuth, SshJumpHost, SshRemoteFile, SshTotp, SshTotpAlgorithm,
    SshTotpMode,
};
use uuid::Uuid;

use super::convert::shown;
use super::form::path;
use super::{
    RemoteFileAccessTag, SshAuthTag, SshJumpAuthTag, SshJumpHostRecord, SshOptionsRecord, SshSettings,
    SshTotpAlgorithmTag, SshTotpModeTag, SshTotpRecord, parse_id,
};
use crate::error::CoreError;

// A form's settings over the stored tunnel: what the form leaves out keeps its stored value.
pub(crate) fn edited_ssh(settings: &SshSettings, stored: Option<&SavedSshConfig>) -> SavedSshConfig {
    let mut ssh = SavedSshConfig {
        // A save that carries the tunnel means it is on, unless it says otherwise: a form with no switch sends none.
        enabled: settings.enabled.unwrap_or(true),
        port: settings.port,
        username: settings
            .username
            .as_ref()
            .map(|user| user.trim().to_owned())
            .filter(|user| !user.is_empty()),
        jump_hosts: settings
            .jump_hosts
            .iter()
            .filter(|hop| !hop.host.trim().is_empty())
            .map(|hop| SshJumpHost {
                host: hop.host.trim().to_owned(),
                ..jump_host(hop)
            })
            .collect(),
        ..SavedSshConfig::new(settings.host.trim(), saved_auth(&settings.auth, false))
    }
    .kept_over(stored);
    if let Some(options) = &settings.options {
        apply_options(options, &mut ssh);
    }
    if matches!(ssh.auth, SavedSshAuth::PrivateKey { .. }) {
        ssh.kept_key_path = None;
    }
    ssh
}

// As a library holds them, nothing trimmed; a key a newer build wrote stays from `unknown`.
pub(crate) fn stored_ssh(
    settings: &SshSettings,
    unknown: BTreeMap<String, Value>,
) -> Result<SavedSshConfig, CoreError> {
    let mut ssh = SavedSshConfig {
        enabled: settings.enabled.unwrap_or(true),
        host: settings.host.clone(),
        port: settings.port,
        username: settings.username.clone(),
        // A hop id that does not read is refused, not dropped: the store would write the hop back without it.
        jump_hosts: settings
            .jump_hosts
            .iter()
            .map(|hop| {
                Ok(SshJumpHost {
                    id: hop.id.as_deref().map(parse_id).transpose()?,
                    ..jump_host(hop)
                })
            })
            .collect::<Result<_, CoreError>>()?,
        auth: saved_auth(&settings.auth, true),
        unknown,
        ..SavedSshConfig::new("", SavedSshAuth::Agent)
    };
    if let Some(options) = &settings.options {
        apply_options(options, &mut ssh);
    }
    Ok(ssh)
}

// A save of a profile is an edit; a profile keeps the keys a newer build stored in it.
pub(crate) fn saved_ssh(settings: &SshSettings) -> SavedSshConfig {
    edited_ssh(settings, None)
}

fn saved_auth(auth: &SshAuthTag, as_stored: bool) -> SavedSshAuth {
    match auth {
        SshAuthTag::Agent => SavedSshAuth::Agent,
        SshAuthTag::PrivateKey {
            path: key,
            has_passphrase,
        } => SavedSshAuth::PrivateKey {
            path: match as_stored {
                true => key.as_ref().map(PathBuf::from),
                false => path(key.as_ref()),
            },
            has_passphrase: *has_passphrase,
        },
        SshAuthTag::Password => SavedSshAuth::Password,
        SshAuthTag::KeyboardInteractive => SavedSshAuth::KeyboardInteractive,
        SshAuthTag::None => SavedSshAuth::None,
    }
}

fn jump_host(hop: &SshJumpHostRecord) -> SshJumpHost {
    SshJumpHost {
        id: hop.id.as_deref().and_then(|id| Uuid::parse_str(id.trim()).ok()),
        host: hop.host.clone(),
        port: hop.port,
        username: hop.username.clone(),
        auth: hop.auth.map(|auth| match auth {
            SshJumpAuthTag::Agent => SshJumpAuth::Agent,
            SshJumpAuthTag::PrivateKey => SshJumpAuth::PrivateKey,
        }),
        key_path: hop.key_path.as_ref().map(PathBuf::from),
    }
}

fn apply_options(options: &SshOptionsRecord, ssh: &mut SavedSshConfig) {
    ssh.kept_key_path = options.kept_key_path.as_ref().map(PathBuf::from);
    ssh.agent_socket = options.agent_socket.as_ref().map(PathBuf::from);
    ssh.totp = SshTotp {
        mode: match options.totp.mode {
            SshTotpModeTag::Off => SshTotpMode::Off,
            SshTotpModeTag::AutoGenerate => SshTotpMode::AutoGenerate,
            SshTotpModeTag::PromptAtConnect => SshTotpMode::PromptAtConnect,
        },
        algorithm: match options.totp.algorithm {
            SshTotpAlgorithmTag::Sha1 => SshTotpAlgorithm::Sha1,
            SshTotpAlgorithmTag::Sha256 => SshTotpAlgorithm::Sha256,
            SshTotpAlgorithmTag::Sha512 => SshTotpAlgorithm::Sha512,
        },
        digits: options.totp.digits,
        period: options.totp.period,
    };
    ssh.remote_file = SshRemoteFile {
        path: options.remote_file_path.clone(),
        access: match options.remote_file_access {
            RemoteFileAccessTag::ReadOnlyCopy => RemoteFileAccess::ReadOnlyCopy,
            RemoteFileAccessTag::OnServer => RemoteFileAccess::OnServer,
        },
    };
}

pub(crate) fn ssh_settings(ssh: &SavedSshConfig) -> SshSettings {
    SshSettings {
        host: ssh.host.clone(),
        port: ssh.port,
        username: ssh.username.clone(),
        jump_hosts: ssh.jump_hosts.iter().map(SshJumpHostRecord::from).collect(),
        auth: match &ssh.auth {
            SavedSshAuth::Agent => SshAuthTag::Agent,
            SavedSshAuth::PrivateKey { path, has_passphrase } => SshAuthTag::PrivateKey {
                path: path.as_deref().map(shown),
                has_passphrase: *has_passphrase,
            },
            SavedSshAuth::Password => SshAuthTag::Password,
            SavedSshAuth::KeyboardInteractive => SshAuthTag::KeyboardInteractive,
            SavedSshAuth::None => SshAuthTag::None,
        },
        enabled: Some(ssh.enabled),
        options: Some(SshOptionsRecord {
            kept_key_path: ssh.kept_key_path.as_deref().map(shown),
            agent_socket: ssh.agent_socket.as_deref().map(shown),
            totp: SshTotpRecord {
                mode: match ssh.totp.mode {
                    SshTotpMode::Off => SshTotpModeTag::Off,
                    SshTotpMode::AutoGenerate => SshTotpModeTag::AutoGenerate,
                    SshTotpMode::PromptAtConnect => SshTotpModeTag::PromptAtConnect,
                },
                algorithm: match ssh.totp.algorithm {
                    SshTotpAlgorithm::Sha1 => SshTotpAlgorithmTag::Sha1,
                    SshTotpAlgorithm::Sha256 => SshTotpAlgorithmTag::Sha256,
                    SshTotpAlgorithm::Sha512 => SshTotpAlgorithmTag::Sha512,
                },
                digits: ssh.totp.digits,
                period: ssh.totp.period,
            },
            remote_file_path: ssh.remote_file.path.clone(),
            remote_file_access: match ssh.remote_file.access {
                RemoteFileAccess::ReadOnlyCopy => RemoteFileAccessTag::ReadOnlyCopy,
                RemoteFileAccess::OnServer => RemoteFileAccessTag::OnServer,
            },
        }),
    }
}

impl From<&SshJumpHost> for SshJumpHostRecord {
    fn from(hop: &SshJumpHost) -> Self {
        Self {
            id: hop.id.map(|id| id.to_string()),
            host: hop.host.clone(),
            port: hop.port,
            username: hop.username.clone(),
            auth: hop.auth.map(|auth| match auth {
                SshJumpAuth::Agent => SshJumpAuthTag::Agent,
                SshJumpAuth::PrivateKey => SshJumpAuthTag::PrivateKey,
            }),
            key_path: hop.key_path.as_deref().map(shown),
        }
    }
}
