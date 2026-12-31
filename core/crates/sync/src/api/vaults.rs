// What an app asks of a team's vaults (0160): which there are, who is in each, and the changes a person makes to them.
// A vault's key is `TeamFlows::vault_key`'s (0163).

use tablepro_keys::encoding::{AccountId, TeamId};

use super::key_flows::VaultMaker;
use super::scopes::Role;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamVaults {
    // Oldest first, the team's first one among them. To its owner and admins every one, to anyone else those they are in.
    pub vaults: Vec<Vault>,
    // How many the team may have, its first one included.
    pub limit: Option<u32>,
    // Whether the server takes a new one, None from a server that doesn't say. A seat, the plan and the limit are not in it.
    pub creation_open: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vault {
    pub id: TeamId,
    pub name: String,
    // None for a team owner or admin who is not in it.
    pub role: Option<Role>,
    pub people: Vec<VaultPerson>,
    pub maker: VaultMaker,
    pub has_key: bool,
    // Nothing was ever sealed in it, so its creator may delete it too, with no step-up.
    pub unused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VaultPerson {
    pub account: AccountId,
    pub role: Role,
    // Without a seat the vault is closed to them, and their place stays.
    pub has_seat: bool,
    pub has_keys: bool,
}

// What became of someone just put in a vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultAdded {
    // They have the key, or this device sends it once its next pass read them there: this person compared them before.
    KeyFollows,
    // Someone with the key confirms them first, or this device can't tell: it hasn't got the key, or an alert is open.
    Confirm,
}

// This device hasn't got the vault's key, so it can't tell whether the person being taken out is the last who has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultRemovalRisk {
    // Who has the key and may confirm this account first: the person being taken out too, and this account when another
    // of its computers has the key. Empty when nobody is known to.
    pub confirmers: Vec<AccountId>,
}

// Why the server refuses a change of a vault (0160). A closed team, a vault that is gone and one this account isn't in
// all answer `TransportError::NotFound`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VaultRefusal {
    TooMany,
    // Only its Owner or an Admin may.
    Role,
    PersonNeedsSeat,
    OwnerFixed,
    // A team's first vault can't be deleted, and the roles in it are the team's.
    First,
}

impl VaultRefusal {
    pub(crate) fn parse(code: &str) -> Option<Self> {
        Some(match code {
            "too_many_vaults" => Self::TooMany,
            "vault_role_required" => Self::Role,
            "person_needs_seat" => Self::PersonNeedsSeat,
            "vault_owner_fixed" => Self::OwnerFixed,
            "first_vault" => Self::First,
            _ => return None,
        })
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::TooMany => "sync.too_many_vaults",
            Self::Role => "sync.vault_role_required",
            Self::PersonNeedsSeat => "sync.person_needs_seat",
            Self::OwnerFixed => "sync.vault_owner_fixed",
            Self::First => "sync.first_vault",
        }
    }
}
