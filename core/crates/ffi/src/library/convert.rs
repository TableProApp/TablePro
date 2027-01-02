use std::path::Path;

use chrono::{DateTime, Utc};
use tablepro_core::{AiPolicy, ExternalAccess, OracleEncryption, OracleLogin, OracleRole, SafeModeLevel, TlsMode};
use tablepro_storage::{
    ConnectionGroup, ConnectionProject, ConnectionTag, LibraryIcon, ProjectMembership, SavedConnection,
    offers_file_access,
};
use uuid::Uuid;

use super::ssh::ssh_settings;
use super::{
    AiPolicyTag, ConnectionRecord, ExternalAccessTag, GroupRecord, LibraryIconRecord, OracleEncryptionTag,
    OracleLoginRecord, OracleRoleTag, ProjectRecord, SafeModeTag, TagRecord, TlsModeTag, TlsSettings,
};

const ORACLE: &str = "oracle";

impl From<TlsMode> for TlsModeTag {
    fn from(mode: TlsMode) -> Self {
        match mode {
            TlsMode::Disable => Self::Disable,
            TlsMode::Prefer => Self::Prefer,
            TlsMode::Require => Self::Require,
            TlsMode::VerifyCa => Self::VerifyCa,
            TlsMode::VerifyFull => Self::VerifyFull,
            TlsMode::Strict => Self::Strict,
        }
    }
}

impl From<TlsModeTag> for TlsMode {
    fn from(tag: TlsModeTag) -> Self {
        match tag {
            TlsModeTag::Disable => Self::Disable,
            TlsModeTag::Prefer => Self::Prefer,
            TlsModeTag::Require => Self::Require,
            TlsModeTag::VerifyCa => Self::VerifyCa,
            TlsModeTag::VerifyFull => Self::VerifyFull,
            TlsModeTag::Strict => Self::Strict,
        }
    }
}

impl From<SafeModeTag> for SafeModeLevel {
    fn from(tag: SafeModeTag) -> Self {
        match tag {
            SafeModeTag::Silent => Self::Silent,
            SafeModeTag::Alert => Self::Alert,
            SafeModeTag::AlertFull => Self::AlertFull,
            SafeModeTag::SafeMode => Self::SafeMode,
            SafeModeTag::SafeModeFull => Self::SafeModeFull,
            SafeModeTag::ReadOnly => Self::ReadOnly,
        }
    }
}

impl From<SafeModeLevel> for SafeModeTag {
    fn from(level: SafeModeLevel) -> Self {
        match level {
            SafeModeLevel::Silent => Self::Silent,
            SafeModeLevel::Alert => Self::Alert,
            SafeModeLevel::AlertFull => Self::AlertFull,
            SafeModeLevel::SafeMode => Self::SafeMode,
            SafeModeLevel::SafeModeFull => Self::SafeModeFull,
            SafeModeLevel::ReadOnly => Self::ReadOnly,
        }
    }
}

impl From<AiPolicyTag> for AiPolicy {
    fn from(tag: AiPolicyTag) -> Self {
        match tag {
            AiPolicyTag::Ask => Self::Ask,
            AiPolicyTag::Allow => Self::Allow,
            AiPolicyTag::Never => Self::Never,
            AiPolicyTag::AppDefault => Self::AppDefault,
        }
    }
}

impl From<AiPolicy> for AiPolicyTag {
    fn from(policy: AiPolicy) -> Self {
        match policy {
            AiPolicy::Ask => Self::Ask,
            AiPolicy::Allow => Self::Allow,
            AiPolicy::Never => Self::Never,
            AiPolicy::AppDefault => Self::AppDefault,
        }
    }
}

impl From<ExternalAccessTag> for ExternalAccess {
    fn from(tag: ExternalAccessTag) -> Self {
        match tag {
            ExternalAccessTag::Blocked => Self::Blocked,
            ExternalAccessTag::ReadOnly => Self::ReadOnly,
            ExternalAccessTag::ReadWrite => Self::ReadWrite,
        }
    }
}

impl From<ExternalAccess> for ExternalAccessTag {
    fn from(access: ExternalAccess) -> Self {
        match access {
            ExternalAccess::Blocked => Self::Blocked,
            ExternalAccess::ReadOnly => Self::ReadOnly,
            ExternalAccess::ReadWrite => Self::ReadWrite,
        }
    }
}

impl From<OracleLoginRecord> for OracleLogin {
    fn from(record: OracleLoginRecord) -> Self {
        Self {
            names_sid: record.names_sid,
            role: match record.role {
                OracleRoleTag::Normal => OracleRole::Normal,
                OracleRoleTag::SysDba => OracleRole::SysDba,
                OracleRoleTag::SysOper => OracleRole::SysOper,
            },
            encryption: match record.encryption {
                OracleEncryptionTag::Accepted => OracleEncryption::Accepted,
                OracleEncryptionTag::Requested => OracleEncryption::Requested,
                OracleEncryptionTag::Required => OracleEncryption::Required,
                OracleEncryptionTag::Rejected => OracleEncryption::Rejected,
            },
        }
    }
}

impl From<OracleLogin> for OracleLoginRecord {
    fn from(login: OracleLogin) -> Self {
        Self {
            names_sid: login.names_sid,
            role: match login.role {
                OracleRole::Normal => OracleRoleTag::Normal,
                OracleRole::SysDba => OracleRoleTag::SysDba,
                OracleRole::SysOper => OracleRoleTag::SysOper,
            },
            encryption: match login.encryption {
                OracleEncryption::Accepted => OracleEncryptionTag::Accepted,
                OracleEncryption::Requested => OracleEncryptionTag::Requested,
                OracleEncryption::Required => OracleEncryptionTag::Required,
                OracleEncryption::Rejected => OracleEncryptionTag::Rejected,
            },
        }
    }
}

impl From<&LibraryIcon> for LibraryIconRecord {
    fn from(icon: &LibraryIcon) -> Self {
        match icon {
            LibraryIcon::Named(named) => Self::Named {
                id: named.id().to_owned(),
            },
            LibraryIcon::Symbol(symbol) => Self::Symbol {
                name: symbol.as_str().to_owned(),
            },
        }
    }
}

pub(super) fn shown(path: &Path) -> String {
    path.display().to_string()
}

impl From<&SavedConnection> for ConnectionRecord {
    fn from(saved: &SavedConnection) -> Self {
        Self {
            id: saved.id.to_string(),
            name: saved.name.clone(),
            driver_id: saved.driver_id.clone(),
            host: saved.host.clone(),
            port: saved.port,
            database: saved.database_to_open().to_owned(),
            username: saved.username.clone(),
            auth_mode: saved.login_mode().into(),
            tls: TlsSettings {
                mode: saved.tls.mode.into(),
                ca_file: saved.tls.ca_file.as_deref().map(shown),
                // Half an identity, which a library can hold, reads back with its empty side as none.
                client_certificate: saved
                    .tls
                    .client_identity
                    .as_ref()
                    .map(|identity| shown(&identity.certificate))
                    .filter(|path| !path.is_empty()),
                client_key: saved
                    .tls
                    .client_identity
                    .as_ref()
                    .map(|identity| shown(&identity.key))
                    .filter(|path| !path.is_empty()),
                server_name: saved.tls.server_name.clone(),
            },
            ssh: saved.ssh.as_ref().map(ssh_settings),
            safe_mode: saved.safe_mode.into(),
            query_timeout_secs: saved.query_timeout_secs,
            color: saved.color.map(|color| color.id().to_owned()),
            group_id: saved.group_id.map(|id| id.to_string()),
            last_opened_ms: saved.last_opened_at.map(|at: DateTime<Utc>| at.timestamp_millis()),
            tags: saved.tags.iter().map(Uuid::to_string).collect(),
            ai_policy: Some(saved.ai_policy.into()),
            external_access: Some(saved.external_access.into()),
            project_id: saved.project_id.map(|id| id.to_string()),
            icon: saved.icon.as_ref().map(LibraryIconRecord::from),
            order: saved.order,
            local_only: None,
            connect_timeout_secs: saved.connect_timeout_secs(),
            allows_file_access: offers_file_access(&saved.driver_id).then(|| saved.allows_file_access()),
            edited_from: None,
            oracle: (saved.driver_id == ORACLE).then(|| saved.oracle_login().into()),
            recorded_type: saved.device.recorded_type.clone(),
        }
    }
}

impl ConnectionRecord {
    pub(crate) fn shown(saved: &SavedConnection, project: Option<Uuid>) -> Self {
        Self {
            project_id: project.map(|id| id.to_string()),
            ..Self::from(saved)
        }
    }
}

impl GroupRecord {
    pub(super) fn shown(group: &ConnectionGroup, membership: &ProjectMembership) -> Self {
        Self {
            project_id: membership.of_group(group.id).map(|id| id.to_string()),
            ..Self::from(group)
        }
    }
}

// As stored: a top-level group's own project, none below it.
impl From<&ConnectionGroup> for GroupRecord {
    fn from(group: &ConnectionGroup) -> Self {
        Self {
            id: group.id.to_string(),
            name: group.name.as_str().to_owned(),
            parent_id: group.parent_id.map(|id| id.to_string()),
            order: group.order,
            color: group.color.map(|color| color.id().to_owned()),
            project_id: group.project_id.map(|id| id.to_string()),
            icon: group.icon.as_ref().map(LibraryIconRecord::from),
        }
    }
}

impl From<&ConnectionProject> for ProjectRecord {
    fn from(project: &ConnectionProject) -> Self {
        Self {
            id: project.id.to_string(),
            name: project.name.as_str().to_owned(),
            order: project.order,
            color: project.color.map(|color| color.id().to_owned()),
            icon: project.icon.as_ref().map(LibraryIconRecord::from),
        }
    }
}

impl From<&ConnectionTag> for TagRecord {
    fn from(tag: &ConnectionTag) -> Self {
        Self {
            id: tag.id.to_string(),
            name: tag.name.as_str().to_owned(),
            color: tag.color.map(|color| color.id().to_owned()),
            is_preset: tag.is_preset,
        }
    }
}
