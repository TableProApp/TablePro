use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::lenient::Identified;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretOwnerKind {
    Connection,
    SshProfile,
    CredentialProfile,
}

/// A record whose secrets a library write takes out with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SecretOwner {
    pub kind: SecretOwnerKind,
    pub id: Uuid,
}

impl SecretOwner {
    pub fn new(kind: SecretOwnerKind, id: Uuid) -> Self {
        Self { kind, id }
    }
}

impl SecretOwnerKind {
    // Its place in a list of the three kinds' ids.
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Connection => 0,
            Self::SshProfile => 1,
            Self::CredentialProfile => 2,
        }
    }
}

impl Identified for SecretOwner {
    fn id(&self) -> Uuid {
        self.id
    }
}
