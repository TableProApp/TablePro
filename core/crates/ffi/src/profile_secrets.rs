// SSH and credential profiles' secrets as the Core's own store keeps them for TablePro Sync where the app names none
// (core ADR 0088): the kinds kept and the item each is kept under, which a profile's delete takes too.

use uuid::Uuid;

use crate::host::{HostSecretError, ProfileKindTag};
use crate::sync::{SyncedSecretParentTag, SyncedSecretRef};

struct Kept {
    // The envelope table's name.
    kind: &'static str,
    item: &'static str,
    // In English, as every label the Core writes.
    label: &'static str,
}

// An SSH profile's password and key passphrase are named as a connection's are, under the profile's own parent.
const SSH: [Kept; 3] = [
    Kept {
        kind: "ssh_password",
        item: "ssh-password",
        label: "TablePro SSH profile password",
    },
    Kept {
        kind: "ssh_key_passphrase",
        item: "ssh-passphrase",
        label: "TablePro SSH profile key passphrase",
    },
    Kept {
        kind: "ssh_totp_secret",
        item: "ssh-totp-secret",
        label: "TablePro SSH profile one-time code secret",
    },
];
const CREDENTIAL: [Kept; 1] = [Kept {
    kind: "password",
    item: "database-password",
    label: "TablePro credential profile password",
}];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProfileSecret {
    pub(crate) profile: ProfileKindTag,
    pub(crate) id: Uuid,
    pub(crate) item: &'static str,
    pub(crate) label: &'static str,
}

fn kept(profile: ProfileKindTag) -> &'static [Kept] {
    match profile {
        ProfileKindTag::Ssh => &SSH,
        ProfileKindTag::Credential => &CREDENTIAL,
    }
}

// A connection's own three stay with the Core's secret store (ADR 0077), so none is named for it.
pub(crate) fn kinds(parent: SyncedSecretParentTag) -> Vec<String> {
    let profile = match parent {
        SyncedSecretParentTag::Connection => return Vec::new(),
        SyncedSecretParentTag::SshProfile => ProfileKindTag::Ssh,
        SyncedSecretParentTag::CredentialProfile => ProfileKindTag::Credential,
    };
    kept(profile).iter().map(|entry| entry.kind.to_owned()).collect()
}

// Every item a profile of this kind can hold, for its delete.
pub(crate) fn items(profile: ProfileKindTag) -> impl Iterator<Item = &'static str> {
    kept(profile).iter().map(|entry| entry.item)
}

pub(crate) fn profile_secret(secret: &SyncedSecretRef) -> Result<ProfileSecret, HostSecretError> {
    let profile = match secret.parent {
        SyncedSecretParentTag::SshProfile => ProfileKindTag::Ssh,
        SyncedSecretParentTag::CredentialProfile => ProfileKindTag::Credential,
        SyncedSecretParentTag::Connection => {
            return Err(HostSecretError::Unavailable {
                detail: "a connection's secrets are kept by the Core's secret store".to_owned(),
            });
        }
    };
    let named = kept(profile)
        .iter()
        .find(|entry| entry.kind == secret.kind)
        .ok_or_else(|| HostSecretError::Unavailable {
            detail: "this device keeps no such secret".to_owned(),
        })?;
    let id = Uuid::parse_str(&secret.parent_id).map_err(|_| HostSecretError::Failed {
        detail: "not a record id".to_owned(),
    })?;
    Ok(ProfileSecret {
        profile,
        id,
        item: named.item,
        label: named.label,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(parent: SyncedSecretParentTag, kind: &str, id: &str) -> SyncedSecretRef {
        SyncedSecretRef {
            parent,
            parent_id: id.to_owned(),
            kind: kind.to_owned(),
        }
    }

    #[test]
    fn the_profiles_secrets_are_kept_and_a_connection_s_are_left_to_the_core_s_store() {
        assert_eq!(
            kinds(SyncedSecretParentTag::SshProfile),
            ["ssh_password", "ssh_key_passphrase", "ssh_totp_secret"]
        );
        assert_eq!(kinds(SyncedSecretParentTag::CredentialProfile), ["password"]);
        assert!(kinds(SyncedSecretParentTag::Connection).is_empty());
    }

    #[test]
    fn each_kept_kind_maps_to_its_profile_s_item() {
        let id = Uuid::new_v4();
        let text = id.to_string().to_uppercase();
        for (parent, profile, kind, item, label) in [
            (
                SyncedSecretParentTag::SshProfile,
                ProfileKindTag::Ssh,
                "ssh_password",
                "ssh-password",
                "TablePro SSH profile password",
            ),
            (
                SyncedSecretParentTag::SshProfile,
                ProfileKindTag::Ssh,
                "ssh_key_passphrase",
                "ssh-passphrase",
                "TablePro SSH profile key passphrase",
            ),
            (
                SyncedSecretParentTag::SshProfile,
                ProfileKindTag::Ssh,
                "ssh_totp_secret",
                "ssh-totp-secret",
                "TablePro SSH profile one-time code secret",
            ),
            (
                SyncedSecretParentTag::CredentialProfile,
                ProfileKindTag::Credential,
                "password",
                "database-password",
                "TablePro credential profile password",
            ),
        ] {
            assert_eq!(
                profile_secret(&reference(parent, kind, &text)).unwrap(),
                ProfileSecret {
                    profile,
                    id,
                    item,
                    label
                }
            );
        }
    }

    #[test]
    fn a_kind_the_profile_does_not_hold_a_connection_and_a_bad_id_are_refused() {
        let id = Uuid::new_v4().to_string();
        for refused in [
            reference(SyncedSecretParentTag::CredentialProfile, "ssh_password", &id),
            reference(SyncedSecretParentTag::SshProfile, "password", &id),
            reference(SyncedSecretParentTag::Connection, "password", &id),
            reference(SyncedSecretParentTag::SshProfile, "ssh_password", "not an id"),
        ] {
            assert!(profile_secret(&refused).is_err(), "{refused:?} was taken");
        }
    }

    #[test]
    fn a_profile_s_delete_takes_every_item_it_can_hold() {
        assert_eq!(
            items(ProfileKindTag::Ssh).collect::<Vec<_>>(),
            ["ssh-password", "ssh-passphrase", "ssh-totp-secret"]
        );
        assert_eq!(
            items(ProfileKindTag::Credential).collect::<Vec<_>>(),
            ["database-password"]
        );
    }
}
