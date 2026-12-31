use std::cmp::Reverse;
use std::collections::HashSet;

use uuid::Uuid;
use zeroize::Zeroizing;

use crate::KeysError;
use crate::b64;
use crate::body::{KeyBody, WrapBody, body_json};
use crate::crypto::TAG_LEN;
use crate::encoding::{AccountId, KeyDeviceId, KeyPurpose, Version, uuid_from_wire, uuid_to_wire};
use crate::json::{self, Count, JsonValue, Members, Sink, push_string};
use crate::keys::Ed25519Public;
use crate::keys::Signature;
use crate::padding;
use crate::wrap::Wrapper;

// How a pin was made (ADR 0056, Pins).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PinHow {
    FirstUse,
    Compared,
    Replaced,
}

impl PinHow {
    pub fn name(self) -> &'static str {
        match self {
            Self::FirstUse => "first_use",
            Self::Compared => "compared",
            Self::Replaced => "replaced",
        }
    }

    pub fn parse(text: &str) -> Result<Self, KeysError> {
        match text {
            "first_use" => Ok(Self::FirstUse),
            "compared" => Ok(Self::Compared),
            "replaced" => Ok(Self::Replaced),
            _ => Err(KeysError::encoding("unknown pin `how`")),
        }
    }

    // After a replace the pinned IK endorsed: the IK the person compared signed the new one, so the comparison goes on
    // (ADR 0163).
    pub fn after_replace(self) -> Self {
        match self {
            Self::Compared => Self::Compared,
            Self::FirstUse | Self::Replaced => Self::Replaced,
        }
    }
}

// An IK seen replaced, with the `av` of the replace certificate that retired it (ADR 0066, Replace points). A
// certificate under it verifies as history only below that `av`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Replaced {
    pub ik: Ed25519Public,
    pub av: Version,
}

// The replace point of `ik` in a replaced list, if it is in it.
pub fn replace_point(replaced: &[Replaced], ik: &Ed25519Public) -> Option<Version> {
    replaced.iter().find(|entry| entry.ik == *ik).map(|entry| entry.av)
}

// Two replaced lists as one: each IK once, in the order it was replaced, at the lower of its two points (ADR 0066,
// Replace points).
pub fn merge_replaced(own: &[Replaced], offered: &[Replaced]) -> Vec<Replaced> {
    let mut out = own.to_vec();
    for entry in offered {
        match out.iter_mut().find(|held| held.ik == entry.ik) {
            Some(held) => held.av = held.av.min(entry.av),
            None => out.push(*entry),
        }
    }
    out
}

// The most replaced IKs a `trust` wrap carries of one pin. With 500 people whose lists are all this long, the record
// keeps room for 1,000 scope keys; a list without an end would let a server fail every approval (ADR 0163).
pub const REPLACED_IN_A_WRAP: usize = 16;

// The `most` entries of a replaced list with the highest replace points, in the order they had.
fn newest_replaced(replaced: &[Replaced], most: usize) -> Vec<Replaced> {
    let mut newest: Vec<(usize, &Replaced)> = replaced.iter().enumerate().collect();
    newest.sort_unstable_by_key(|(index, entry)| Reverse((entry.av, *index)));
    newest.truncate(most);
    newest.sort_unstable_by_key(|(index, _)| *index);
    newest.into_iter().map(|(_, entry)| *entry).collect()
}

#[derive(Clone, PartialEq, Eq)]
pub struct TrustPin {
    pub account: AccountId,
    pub ik: Ed25519Public,
    pub av: Version,
    pub how: PinHow,
    pub alert: bool,
    // In the order each was replaced.
    pub replaced: Vec<Replaced>,
}

impl TrustPin {
    // Nothing is lost but the keys themselves: the new device pins the account on first use again.
    fn is_plain(&self) -> bool {
        self.how == PinHow::FirstUse && !self.alert && self.replaced.is_empty()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct TrustVersion {
    // The account for `personal` and `history`, the team for `team`.
    pub owner: Uuid,
    pub purpose: KeyPurpose,
    pub version: Version,
    // The SHA-256 of that version record's signed bytes.
    pub record: [u8; 32],
}

// Whose pins a wrap that is too large may leave out (ADR 0163).
#[derive(Clone, Default)]
pub struct Standing {
    // Signed or holds a version the wrap carries. A new device takes such a version on its signer's word, so without
    // the pin it would take one on the word of whoever the server puts in the signer's place.
    pub kept: HashSet<AccountId>,
    // On no roster of the person's teams.
    pub gone: HashSet<AccountId>,
}

// The `trust` wrap's plaintext: the approver's pins and the newest version of each scope key it holds.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct TrustPlaintext {
    pub pins: Vec<TrustPin>,
    pub versions: Vec<TrustVersion>,
}

// Whom a person trusts is private, so no account, key or digest is printed.
impl std::fmt::Debug for TrustPin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrustPin")
            .field("how", &self.how)
            .field("alert", &self.alert)
            .field("replaced", &self.replaced.len())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for TrustVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrustVersion")
            .field("purpose", &self.purpose)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for TrustPlaintext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrustPlaintext")
            .field("pins", &self.pins)
            .field("versions", &self.versions)
            .finish()
    }
}

// 1 MiB a record, on its `fields` encoded without HTML escaping (ADR 0051, Limits).
pub const RECORD_LIMIT: usize = 1 << 20;

// Written straight into `out`, so the integer leaves no copy on the heap.
fn push_version(out: &mut impl Sink, version: Version) {
    let mut digits = [0_u8; 10];
    let mut at = digits.len();
    let mut value = version.get();
    loop {
        at -= 1;
        digits[at] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    for digit in &digits[at..] {
        out.push(char::from(*digit));
    }
}

fn encode_pin(pin: &TrustPin, out: &mut impl Sink) {
    out.push_str("{\"account\":");
    push_string(out, &Zeroizing::new(pin.account.to_wire()));
    out.push_str(",\"ik\":");
    push_string(out, &Zeroizing::new(b64::encode(&pin.ik.0)));
    out.push_str(",\"av\":");
    push_version(out, pin.av);
    out.push_str(",\"how\":");
    push_string(out, pin.how.name());
    out.push_str(if pin.alert {
        ",\"alert\":true,\"replaced\":["
    } else {
        ",\"alert\":false,\"replaced\":["
    });
    for (position, replaced) in pin.replaced.iter().enumerate() {
        if position > 0 {
            out.push(',');
        }
        out.push_str("{\"ik\":");
        push_string(out, &Zeroizing::new(b64::encode(&replaced.ik.0)));
        out.push_str(",\"av\":");
        push_version(out, replaced.av);
        out.push('}');
    }
    out.push_str("]}");
}

fn encode_version(version: &TrustVersion, out: &mut impl Sink) {
    out.push_str("{\"owner\":");
    push_string(out, &Zeroizing::new(uuid_to_wire(version.owner)));
    out.push_str(",\"purpose\":");
    push_string(out, version.purpose.name());
    out.push_str(",\"version\":");
    push_version(out, version.version);
    out.push_str(",\"record\":");
    push_string(out, &Zeroizing::new(b64::encode(&version.record)));
    out.push('}');
}

// The length of a `trust` wrap record's `fields` whose plaintext is `plaintext_len` bytes before padding.
pub fn trust_wrap_record_len(plaintext_len: usize, wrapper_av: Version) -> Result<usize, KeysError> {
    let empty = WrapBody {
        enc: [0; 32],
        ct: Vec::new(),
        wrapper: Wrapper {
            account: AccountId(Uuid::nil()),
            av: wrapper_av,
            key_device: KeyDeviceId(Uuid::nil()),
        },
        sig: Signature([0; 64]),
    };
    let base = body_json(&KeyBody::Wrap(empty)).len();
    let ct = padding::padded_len(plaintext_len)?
        .checked_add(TAG_LEN)
        .ok_or(KeysError::encoding("trust plaintext too long"))?;
    Ok(base + (ct * 4).div_ceil(3))
}

impl TrustPlaintext {
    // Sized before it is written, so no copy of the plaintext is left behind by a reallocation.
    pub fn encode(&self) -> Zeroizing<String> {
        let mut count = Count::default();
        self.encode_into(&mut count);
        let mut out = Zeroizing::new(String::with_capacity(count.0));
        self.encode_into(&mut *out);
        out
    }

    fn encode_into(&self, out: &mut impl Sink) {
        out.push_str("{\"v\":1,\"pins\":[");
        for (index, pin) in self.pins.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            encode_pin(pin, out);
        }
        out.push_str("],\"versions\":[");
        for (index, version) in self.versions.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            encode_version(version, out);
        }
        out.push_str("]}");
    }

    // Refuses a duplicate, missing or wrongly typed member and an unknown `v`; ignores an unknown
    // member. `pins` holds one entry per account and `versions` one per scope key.
    pub fn parse(bytes: &[u8]) -> Result<Self, KeysError> {
        let value = Zeroizing::new(json::parse(bytes)?);
        let mut members = Members::of(&value)?;
        check_format(&mut members)?;
        let pins = members.array("pins")?.iter().map(parse_pin).collect::<Result<_, _>>()?;
        let versions = members
            .array("versions")?
            .iter()
            .map(parse_version)
            .collect::<Result<_, _>>()?;
        let trust = Self { pins, versions };
        trust.check_unique()?;
        Ok(trust)
    }

    pub fn check_unique(&self) -> Result<(), KeysError> {
        let accounts: HashSet<AccountId> = self.pins.iter().map(|pin| pin.account).collect();
        let keys: HashSet<(Uuid, KeyPurpose)> = self
            .versions
            .iter()
            .map(|version| (version.owner, version.purpose))
            .collect();
        if accounts.len() != self.pins.len() || keys.len() != self.versions.len() {
            return Err(KeysError::encoding(
                "a second pin for an account, or a second version for a scope key",
            ));
        }
        Ok(())
    }

    // Whether the `trust` wrap record fits `limit` with everyone in it.
    pub fn fits_whole(&self, limit: usize, wrapper_av: Version) -> Result<bool, KeysError> {
        Ok(self.shortened(REPLACED_IN_A_WRAP).record_len(wrapper_av)? <= limit)
    }

    // The plaintext whose `trust` wrap record fits `limit`, giving up in this order only what it must (ADR 0163): plain
    // first-use pins of people who are gone, the older half of the replaced lists and so on down to none, other pins of
    // people who are gone, then plain first-use pins of anyone else. Pins go from the end. None when it still does not
    // fit: no alert, no comparison and no pin of someone `standing` keeps is dropped.
    pub fn fit_record(
        &self,
        limit: usize,
        wrapper_av: Version,
        standing: &Standing,
    ) -> Result<Option<Self>, KeysError> {
        let plain: HashSet<AccountId> = self
            .pins
            .iter()
            .filter(|pin| pin.is_plain())
            .map(|pin| pin.account)
            .collect();
        let gone = |pin: &TrustPin| standing.gone.contains(&pin.account);
        let may_go =
            |pin: &TrustPin| !pin.alert && pin.how != PinHow::Compared && !standing.kept.contains(&pin.account);
        let mut most = REPLACED_IN_A_WRAP;
        let mut fitted = self.shortened(most);
        if fitted.leave_out(limit, wrapper_av, |pin| {
            may_go(pin) && gone(pin) && plain.contains(&pin.account)
        })? {
            return Ok(Some(fitted));
        }
        while most > 0 {
            most /= 2;
            fitted = fitted.shortened(most);
            if fitted.record_len(wrapper_av)? <= limit {
                return Ok(Some(fitted));
            }
        }
        let fits = fitted.leave_out(limit, wrapper_av, |pin| may_go(pin) && gone(pin))?
            || fitted.leave_out(limit, wrapper_av, |pin| may_go(pin) && plain.contains(&pin.account))?;
        Ok(fits.then_some(fitted))
    }

    fn shortened(&self, most: usize) -> Self {
        Self {
            pins: self
                .pins
                .iter()
                .map(|pin| TrustPin {
                    replaced: newest_replaced(&pin.replaced, most),
                    ..pin.clone()
                })
                .collect(),
            versions: self.versions.clone(),
        }
    }

    fn record_len(&self, wrapper_av: Version) -> Result<usize, KeysError> {
        let mut count = Count::default();
        self.encode_into(&mut count);
        trust_wrap_record_len(count.0, wrapper_av)
    }

    // Leaves out pins `spare` allows, from the end and no more than it takes, in one walk. False when it still does not
    // fit without any of them.
    fn leave_out(
        &mut self,
        limit: usize,
        wrapper_av: Version,
        spare: impl Fn(&TrustPin) -> bool,
    ) -> Result<bool, KeysError> {
        let mut plaintext = Count::default();
        self.encode_into(&mut plaintext);
        let mut plaintext = plaintext.0;
        let mut count = self.pins.len();
        let mut out = HashSet::new();
        let mut spares = self.pins.iter().rev().filter(|pin| spare(pin));
        let fits = loop {
            if trust_wrap_record_len(plaintext, wrapper_av)? <= limit {
                break true;
            }
            let Some(pin) = spares.next() else {
                break false;
            };
            let mut len = Count::default();
            encode_pin(pin, &mut len);
            // Its comma goes with it, but for the last pin left.
            plaintext -= len.0 + usize::from(count > 1);
            count -= 1;
            out.insert(pin.account);
        };
        drop(spares);
        self.pins.retain(|pin| !out.contains(&pin.account));
        Ok(fits)
    }
}

pub(crate) fn check_format(members: &mut Members<'_>) -> Result<(), KeysError> {
    if json::as_integer(members.required("v")?)? != 1 {
        return Err(KeysError::encoding("unknown plaintext format `v`"));
    }
    Ok(())
}

fn parse_pin(value: &JsonValue) -> Result<TrustPin, KeysError> {
    let mut members = Members::of(value)?;
    let account = AccountId(uuid_from_wire(members.string("account")?)?);
    let ik = Ed25519Public(b64::decode_exact(members.string("ik")?)?);
    let av = members.version("av")?;
    let how = PinHow::parse(members.string("how")?)?;
    let alert = members.boolean("alert")?;
    let replaced: Vec<Replaced> = members
        .array("replaced")?
        .iter()
        .map(parse_replaced)
        .collect::<Result<_, _>>()?;
    let iks: HashSet<Ed25519Public> = replaced.iter().map(|entry| entry.ik).collect();
    if iks.len() != replaced.len() {
        return Err(KeysError::encoding("an IK twice in a pin's replaced list"));
    }
    Ok(TrustPin {
        account,
        ik,
        av,
        how,
        alert,
        replaced,
    })
}

fn parse_replaced(value: &JsonValue) -> Result<Replaced, KeysError> {
    let mut members = Members::of(value)?;
    let ik = Ed25519Public(b64::decode_exact(members.string("ik")?)?);
    let av = members.version("av")?;
    Ok(Replaced { ik, av })
}

pub(crate) fn parse_version(value: &JsonValue) -> Result<TrustVersion, KeysError> {
    let mut members = Members::of(value)?;
    let owner = uuid_from_wire(members.string("owner")?)?;
    let purpose = KeyPurpose::parse(members.string("purpose")?)?;
    let version = members.version("version")?;
    let record = b64::decode_exact(members.string("record")?)?;
    Ok(TrustVersion {
        owner,
        purpose,
        version,
        record,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use uuid::Uuid;

    use super::{
        PinHow, RECORD_LIMIT, REPLACED_IN_A_WRAP, Replaced, Standing, TrustPin, TrustPlaintext, TrustVersion,
        merge_replaced, trust_wrap_record_len,
    };
    use crate::KeysError;
    use crate::encoding::{AccountId, KeyPurpose, Version};
    use crate::keys::Ed25519Public;

    fn pin(account: u128, how: PinHow, alert: bool, replaced: usize) -> TrustPin {
        TrustPin {
            account: AccountId(Uuid::from_u128(account)),
            ik: Ed25519Public([3; 32]),
            av: Version::new(4).unwrap(),
            how,
            alert,
            replaced: (0..replaced)
                .map(|index| Replaced {
                    ik: Ed25519Public([4 + u8::try_from(index).unwrap(); 32]),
                    av: Version::new(2).unwrap(),
                })
                .collect(),
        }
    }

    fn sample() -> TrustPlaintext {
        TrustPlaintext {
            pins: vec![pin(1, PinHow::Compared, true, 1), pin(2, PinHow::FirstUse, false, 0)],
            versions: vec![TrustVersion {
                owner: Uuid::from_u128(2),
                purpose: KeyPurpose::Team,
                version: Version::new(7).unwrap(),
                record: [5; 32],
            }],
        }
    }

    #[test]
    fn round_trips() {
        let trust = sample();
        let encoded = trust.encode();
        assert_eq!(encoded.capacity(), encoded.len(), "sized once, so never moved");
        assert_eq!(TrustPlaintext::parse(trust.encode().as_bytes()).unwrap(), trust);
    }

    #[test]
    fn a_replaced_entry_carries_its_point_and_one_ik_twice_is_refused() {
        let text = sample().encode();
        let entry = format!("{{\"ik\":\"{}\",\"av\":2}}", crate::b64::encode(&[4; 32]));
        let twice = text.replacen(&entry, &format!("{entry},{entry}"), 1);

        assert!(text.contains(&format!("\"replaced\":[{entry}]")));
        assert!(matches!(
            TrustPlaintext::parse(twice.as_bytes()),
            Err(KeysError::Encoding { .. })
        ));
    }

    #[test]
    fn a_merge_keeps_each_ik_once_in_order_at_its_lower_point() {
        let entry = |byte: u8, av: u32| Replaced {
            ik: Ed25519Public([byte; 32]),
            av: Version::new(av).unwrap(),
        };

        let merged = merge_replaced(&[entry(1, 5), entry(2, 3)], &[entry(2, 2), entry(3, 7), entry(1, 6)]);

        assert_eq!(merged, vec![entry(1, 5), entry(2, 2), entry(3, 7)]);
    }

    #[test]
    fn unknown_members_are_ignored_and_bad_ones_refused() {
        let text = sample().encode();
        let extra = text.replacen("{\"v\":1,", "{\"v\":1,\"later\":{\"x\":[1]},", 1);
        assert_eq!(TrustPlaintext::parse(extra.as_bytes()).unwrap(), sample());
        let unknown_v = text.replacen("\"v\":1", "\"v\":2", 1);
        assert!(matches!(
            TrustPlaintext::parse(unknown_v.as_bytes()),
            Err(KeysError::Encoding { .. })
        ));
        let duplicate = text.replacen("{\"v\":1,", "{\"v\":1,\"v\":1,", 1);
        assert!(TrustPlaintext::parse(duplicate.as_bytes()).is_err());
        let wrong_type = text.replacen("\"alert\":true", "\"alert\":1", 1);
        assert!(TrustPlaintext::parse(wrong_type.as_bytes()).is_err());
        let missing = text.replacen("\"alert\":true,", "", 1);
        assert!(TrustPlaintext::parse(missing.as_bytes()).is_err());
        let lower_case = text.replace(
            "00000000-0000-0000-0000-000000000001",
            "00000000-0000-0000-0000-00000000000a",
        );
        assert!(TrustPlaintext::parse(lower_case.as_bytes()).is_err());
        let second_pin = text.replace(
            "00000000-0000-0000-0000-000000000002",
            "00000000-0000-0000-0000-000000000001",
        );
        assert!(TrustPlaintext::parse(second_pin.as_bytes()).is_err());
    }

    #[test]
    fn fitting_drops_only_plain_first_use_pins_from_the_end() {
        let av = Version::new(3).unwrap();
        let many: Vec<TrustPin> = (1..=40)
            .map(|account| pin(account, PinHow::FirstUse, false, 0))
            .collect();
        let mut pins = vec![
            pin(100, PinHow::Compared, false, 0),
            pin(101, PinHow::Replaced, false, 0),
        ];
        pins.extend(many);
        pins.push(pin(102, PinHow::FirstUse, true, 0));
        let trust = TrustPlaintext {
            pins,
            versions: Vec::new(),
        };
        let size = |trust: &TrustPlaintext| trust_wrap_record_len(trust.encode().len(), av).unwrap();
        // Dropping one pin at a time from the end and measuring the whole record, as the ADR words it.
        let naive = |limit: usize| {
            let mut candidate = trust.clone();
            loop {
                if size(&candidate) <= limit {
                    return Some(candidate);
                }
                let last = candidate.pins.iter().rposition(TrustPin::is_plain)?;
                candidate.pins.remove(last);
            }
        };
        let floor = TrustPlaintext {
            pins: trust.pins.iter().filter(|pin| !pin.is_plain()).cloned().collect(),
            versions: Vec::new(),
        };
        for limit in size(&floor)..=(size(&trust) + 2) {
            assert_eq!(
                trust.fit_record(limit, av, &Standing::default()).unwrap(),
                naive(limit),
                "limit {limit}"
            );
        }
    }

    #[test]
    fn a_wrap_too_large_gives_up_strangers_first_and_never_an_alert_a_comparison_or_whoever_a_version_rests_on() {
        let av = Version::new(3).unwrap();
        // How they were met, an alert, whether they replaced keys, and whether they left. A version rests on the last two.
        let roles = [
            (PinHow::Compared, false, true, true),
            (PinHow::Replaced, false, true, true),
            (PinHow::Replaced, true, true, true),
            (PinHow::FirstUse, false, true, true),
            (PinHow::FirstUse, false, false, true),
            (PinHow::FirstUse, false, false, false),
            (PinHow::FirstUse, false, true, false),
            (PinHow::FirstUse, false, false, true),
            (PinHow::Replaced, false, false, true),
        ];
        // Enough of each that leaving one group out passes a padding step.
        let people: Vec<(usize, TrustPin)> = (0..30_u128)
            .flat_map(|at| (0_u128..).zip(roles).map(move |(role, entry)| (at, role, entry)))
            .map(|(at, role, (how, alert, replaced, _))| {
                let mut person = pin(at * 100 + role, how, alert, 0);
                if replaced {
                    person.replaced = long_list(16);
                }
                (usize::try_from(role).unwrap(), person)
            })
            .collect();
        let trust = TrustPlaintext {
            pins: people.iter().map(|(_, pin)| pin.clone()).collect(),
            versions: Vec::new(),
        };
        let accounts = |of: &[usize]| -> HashSet<AccountId> {
            people
                .iter()
                .filter(|(role, _)| of.contains(role))
                .map(|(_, pin)| pin.account)
                .collect()
        };
        let left: Vec<usize> = (0..roles.len()).filter(|role| roles[*role].3).collect();
        let standing = Standing {
            kept: accounts(&[7, 8]),
            gone: accounts(&left),
        };
        let size = |trust: &TrustPlaintext| trust_wrap_record_len(trust.encode().len(), av).unwrap();

        // Every wrap it may end as, the fullest first, and where each stage ends.
        let mut fitted = trust.clone();
        let mut steps = vec![fitted.clone()];
        let mut ends = vec![0];
        let leave_out = |of: &[usize], fitted: &mut TrustPlaintext, steps: &mut Vec<TrustPlaintext>| {
            let of = accounts(of);
            while let Some(at) = fitted.pins.iter().rposition(|pin| of.contains(&pin.account)) {
                fitted.pins.remove(at);
                steps.push(fitted.clone());
            }
            steps.len() - 1
        };
        ends.push(leave_out(&[4], &mut fitted, &mut steps));
        for most in [8, 4, 2, 1, 0] {
            fitted = fitted.shortened(most);
            steps.push(fitted.clone());
        }
        ends.push(steps.len() - 1);
        ends.push(leave_out(&[1, 3], &mut fitted, &mut steps));
        ends.push(leave_out(&[5], &mut fitted, &mut steps));

        let sizes: Vec<usize> = steps.iter().map(size).collect();
        let mut stages = HashSet::new();
        for limit in ends.iter().flat_map(|end| [sizes[*end] - 1, sizes[*end]]) {
            let expected = sizes.iter().position(|size| *size <= limit);
            assert_eq!(
                trust.fit_record(limit, av, &standing).unwrap().as_ref(),
                expected.map(|index| &steps[index]),
                "limit {limit}"
            );
            stages.insert(expected.map(|index| ends.partition_point(|end| *end < index)));
        }
        assert_eq!(
            stages,
            [None, Some(0), Some(1), Some(2), Some(3), Some(4)]
                .into_iter()
                .collect()
        );
    }

    // `count` replaced IKs, the newest first, so the order alone doesn't tell which are the newest.
    fn long_list(count: usize) -> Vec<Replaced> {
        (0..count)
            .map(|index| {
                let mut ik = [7; 32];
                ik[..8].copy_from_slice(&(index as u64).to_be_bytes());
                Replaced {
                    ik: Ed25519Public(ik),
                    av: Version::new(Version::MAX - u32::try_from(index).unwrap()).unwrap(),
                }
            })
            .collect()
    }

    #[test]
    fn a_wrap_takes_the_newest_replaced_iks_of_a_pin() {
        let mut long = pin(1, PinHow::Compared, true, 0);
        long.replaced = long_list(REPLACED_IN_A_WRAP + 3);
        let short = pin(2, PinHow::Compared, false, REPLACED_IN_A_WRAP);
        let trust = TrustPlaintext {
            pins: vec![long.clone(), short.clone()],
            versions: Vec::new(),
        };

        let fitted = trust
            .fit_record(RECORD_LIMIT, Version::FIRST, &Standing::default())
            .unwrap()
            .unwrap();

        assert_eq!(fitted.pins[0].replaced, long.replaced[..REPLACED_IN_A_WRAP]);
        assert!(fitted.pins[0].alert && fitted.pins[0].how == PinHow::Compared);
        assert_eq!(fitted.pins[1], short);
    }

    #[test]
    fn five_hundred_people_with_endless_replaced_lists_fit_a_wrap() {
        let av = Version::new(Version::MAX).unwrap();
        let replaced = long_list(200);
        let trust = TrustPlaintext {
            pins: (0..500)
                .map(|account| TrustPin {
                    av,
                    replaced: replaced.clone(),
                    ..pin(account, PinHow::FirstUse, false, 0)
                })
                .collect(),
            versions: (0..1_000)
                .map(|owner| TrustVersion {
                    owner: Uuid::from_u128(owner),
                    purpose: KeyPurpose::Personal,
                    version: av,
                    record: [5; 32],
                })
                .collect(),
        };
        assert!(trust_wrap_record_len(trust.encode().len(), av).unwrap() > RECORD_LIMIT);

        let fitted = trust
            .fit_record(RECORD_LIMIT, av, &Standing::default())
            .unwrap()
            .unwrap();

        assert_eq!(fitted.pins.len(), 500);
        assert!(fitted.pins.iter().all(|pin| pin.replaced.len() == REPLACED_IN_A_WRAP));
        assert!(trust_wrap_record_len(fitted.encode().len(), av).unwrap() <= RECORD_LIMIT);
    }

    #[test]
    fn the_record_length_follows_the_padding_scale() {
        let av = Version::new(9).unwrap();
        assert_eq!(
            trust_wrap_record_len(0, av).unwrap(),
            trust_wrap_record_len(63, av).unwrap()
        );
        assert!(trust_wrap_record_len(64, av).unwrap() > trust_wrap_record_len(63, av).unwrap());
    }
}
