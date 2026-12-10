// The categories this device syncs (0054, Rules for both providers): a kind turned off sends nothing and takes nothing,
// and the password switch does the same for envelopes. An envelope also goes with its record's kind (0114, An envelope
// follows its record's category). What a pull passed over while a kind was off is read again once it is on, so a
// deletion pulled meanwhile lands then.

use std::collections::BTreeSet;

use tablepro_records::Kind;
use tablepro_records::record_id::parse_envelope_id;

use crate::api::control::SyncCategories;
use crate::api::ids::KindName;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCategories {
    off: BTreeSet<Kind>,
    passwords: bool,
    // A kind this build does not know is held by id for a newer build (0054, Rules for both providers).
    unknown: bool,
    // The kinds the person turned off, whose records keep their secrets on the device with them.
    kept: BTreeSet<Kind>,
}

// Everything syncs until the app says otherwise.
impl Default for DeviceCategories {
    fn default() -> Self {
        Self {
            off: BTreeSet::new(),
            passwords: true,
            unknown: true,
            kept: BTreeSet::new(),
        }
    }
}

impl From<&SyncCategories> for DeviceCategories {
    fn from(categories: &SyncCategories) -> Self {
        // A kind this build does not know has no store to turn off.
        let off: BTreeSet<Kind> = categories.off.iter().filter_map(|kind| kind.known()).collect();
        Self {
            kept: off.clone(),
            off,
            passwords: categories.passwords,
            unknown: true,
        }
    }
}

impl DeviceCategories {
    // Key objects sync whatever the person turned off: the account's keys and the teams' rest on them.
    pub fn syncs(&self, kind: Kind) -> bool {
        if kind.is_key() {
            return true;
        }
        if kind == Kind::SecretEnvelope && !self.passwords {
            return false;
        }
        !self.off.contains(&kind)
    }

    // Whether the record at `record_id` syncs: as its kind does, and for an envelope only while the person has its
    // record's kind on too. A kind off only until the device can seal its records leaves their envelopes as they were.
    pub fn syncs_record(&self, kind: Kind, record_id: &str) -> bool {
        self.syncs(kind)
            && (kind != Kind::SecretEnvelope
                || parse_envelope_id(record_id).is_none_or(|(parent, _, _)| !self.kept.contains(&parent)))
    }

    // Every kind off but the key objects, and the passwords with them: the personal scope of a device whose personal
    // provider is not TablePro Sync. A kind off is read again once it is on, so turning personal sync on later takes
    // what came meanwhile (0054, Providers; Rules for both providers).
    pub fn keys_only() -> Self {
        Self {
            off: Kind::ALL.into_iter().filter(|kind| !kind.is_key()).collect(),
            passwords: false,
            unknown: false,
            kept: BTreeSet::new(),
        }
    }

    // Every personal data kind off, known or not: a device that cannot seal or open them yet takes and sends none, and
    // reads them again once it can (0114).
    #[must_use]
    pub fn without_personal_data(mut self) -> Self {
        self.off.extend(
            Kind::ALL
                .into_iter()
                .filter(|kind| tablepro_records::kind::is_personal_data(kind.as_str())),
        );
        self.unknown = false;
        self
    }

    // Whether a record of a kind this build does not know is kept. A key object always is.
    pub fn keeps_unknown(&self, kind: &KindName) -> bool {
        self.unknown || kind.is_key()
    }

    // The kinds on, for a transport that takes them as a set.
    pub fn on(&self) -> impl Iterator<Item = Kind> + '_ {
        Kind::ALL.into_iter().filter(|kind| self.syncs(*kind))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ids::KindName;

    #[test]
    fn an_off_kind_and_the_password_switch_stop_their_kinds_but_never_key_objects() {
        let categories = DeviceCategories::from(&SyncCategories {
            off: vec![KindName::of(Kind::MacosSettings), KindName::of(Kind::KeyAccount)],
            passwords: false,
        });

        assert!(!categories.syncs(Kind::MacosSettings));
        assert!(!categories.syncs(Kind::SecretEnvelope));
        assert!(categories.syncs(Kind::KeyAccount));
        assert!(categories.syncs(Kind::Connection));
        assert!(DeviceCategories::default().syncs(Kind::SecretEnvelope));
    }

    #[test]
    fn an_envelope_goes_with_its_record_s_kind_as_the_person_set_it() {
        let profiles_off = DeviceCategories::from(&SyncCategories {
            off: vec![KindName::of(Kind::SshProfile)],
            passwords: true,
        });
        let profile = "ssh_profile/6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C01/ssh_password";
        let connection = "connection/6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C02/password";

        assert!(!profiles_off.syncs_record(Kind::SecretEnvelope, profile));
        assert!(profiles_off.syncs_record(Kind::SecretEnvelope, connection));
        assert!(!profiles_off.syncs_record(Kind::SshProfile, "6F1C2A9E-0B4D-4C8E-9A51-3D7E2B1F0C01"));
        assert!(profiles_off.syncs_record(Kind::SecretEnvelope, "an id this build does not read"));
        let unsealed = DeviceCategories::default().without_personal_data();
        assert!(unsealed.syncs_record(Kind::SecretEnvelope, connection));
    }

    #[test]
    fn keys_only_turns_off_every_kind_but_the_key_objects() {
        let categories = DeviceCategories::keys_only();

        for kind in Kind::ALL {
            assert_eq!(categories.syncs(kind), kind.is_key(), "{kind:?}");
        }
        assert!(!categories.keeps_unknown(&KindName::parse("newer_kind").unwrap()));
        assert!(categories.keeps_unknown(&KindName::parse("key.newer").unwrap()));
        assert!(DeviceCategories::default().keeps_unknown(&KindName::parse("newer_kind").unwrap()));
    }
}
