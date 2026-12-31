#![no_main]

use libfuzzer_sys::fuzz_target;
use tablepro_keys::encoding::{
    AccountId, KeyPurpose, LiveLogId, LiveSessionId, Origin, TeamId, Version, uuid_from_wire,
};
use tablepro_keys::envelope::Sealed;
use tablepro_keys::keys::{ScopeKey, Signature};
use tablepro_keys::live::{
    Adoption, BatchHead, LiveChain, LiveLog, Opened, Sender, VaultKey, VersionKey, open_snapshot,
};
use tablepro_keys::scope_key::{KeyRef, Start, VersionRecord};

fn log() -> LiveLog {
    let id = uuid_from_wire("019A6B30-1D27-7E9A-8C44-2F5B7A1E0C63").expect("id");
    let origin = Origin::parse("https://sync.example.com").expect("origin");
    LiveLog::new(&origin, TeamId(id), "library_query", "query", LiveLogId(id), 1).expect("log")
}

fn kv(byte: u8) -> Version {
    Version::new(u32::from(byte % 3) + 1).expect("version")
}

fn key(kv: Version) -> ScopeKey {
    ScopeKey::from_bytes([kv.get() as u8; 32])
}

fn record(kv: Version) -> VersionRecord {
    let vault = uuid_from_wire("019A6B30-1D27-7E9A-8C44-2F5B7A1E0C63").expect("id");
    VersionRecord {
        key: KeyRef {
            owner: vault,
            purpose: KeyPurpose::Team,
            version: kv,
        },
        start: Start::Next,
        kid: key(kv).kid().expect("kid"),
        signer: AccountId(vault),
        signer_av: kv,
        sig: Signature([0; 64]),
    }
}

// Whatever the server numbers, a device that was there from the start, one that is stored and read back at each step,
// and one that joined at a mark say the same of it.
fuzz_target!(|data: &[u8]| {
    // The log's own fingerprint in front, or no input would ever get past it.
    let mut stored = LiveChain::start(log(), "", kv(0))
        .expect("start")
        .to_bytes()
        .expect("bytes");
    stored.truncate(33);
    stored.extend_from_slice(data);
    let position = data.first_chunk().map_or(0, |at| u64::from_be_bytes(*at));
    if let Ok(chain) = LiveChain::from_bytes(log(), position, &stored) {
        assert_eq!(chain.to_bytes().expect("bytes"), stored);
    }
    let id = uuid_from_wire("019A6B2E-8F3C-7D41-B2A5-6C0E9F14D7B8").expect("id");
    let from = Sender {
        account: AccountId(id),
        session: LiveSessionId(id),
    };
    let keys: Vec<ScopeKey> = (0..3).map(|byte| key(kv(byte))).collect();
    let records: Vec<VersionRecord> = (0..3).map(|byte| record(kv(byte))).collect();
    let sealing: Vec<VersionKey> = (0..3)
        .map(|at| VersionKey::new(&records[at], &keys[at]).expect("a key and its record"))
        .collect();
    let find = |kv: Version| {
        sealing
            .get(kv.get() as usize - 1)
            .map_or(VaultKey::NotYet, |key| VaultKey::Held(*key))
    };
    let start = LiveChain::start(log(), "SELECT 1", kv(0)).expect("start");
    let mut devices = vec![start.clone(), start];
    let mut sent: Vec<(BatchHead, Sealed)> = Vec::new();
    for step in data.as_chunks::<5>().0.iter().take(64) {
        let [what, version, back, flags, change] = *step;
        let position = devices[0].position();
        let mut head = BatchHead {
            from,
            count: position + 1,
            after: position.saturating_sub(u64::from(back % 8)),
            mark: flags & 1 == 1,
            adopts: (flags & 2 == 2).then(|| Adoption::new("tag", u64::from(back))),
        };
        let mut sealed = match devices[0].seal_batch(sealing[usize::from(version % 3)], &head, &[change]) {
            Ok(sealed) => sealed,
            Err(_) => Sealed {
                kv: kv(version),
                nonce: [change; 12],
                ct: vec![change; 80],
            },
        };
        match what % 8 {
            0 => head.after = u64::from(back),
            1 => head.mark = !head.mark,
            2 => sealed.kv = kv(change),
            3 => sealed.ct[usize::from(change) % 80] ^= 1,
            5 => head.adopts = None,
            4 if !sent.is_empty() => (head, sealed) = sent[usize::from(change) % sent.len()].clone(),
            _ => {}
        }
        devices[1] = {
            let bytes = devices[1].to_bytes().expect("bytes");
            LiveChain::from_bytes(log(), position, &bytes).expect("what was stored")
        };
        // Some versions are of another suite, for everyone alike.
        let other_suite = flags & 12 == 12;
        let find = |kv: Version| if other_suite { VaultKey::OtherSuite } else { find(kv) };
        let results: Vec<String> = devices
            .iter_mut()
            .map(|device| match device.open_batch(find, position + 1, &head, &sealed) {
                Ok(Opened::Batch(plaintext)) => format!("{plaintext:?}"),
                other => format!("{other:?}"),
            })
            .collect();
        assert!(results.iter().all(|result| *result == results[0]), "{results:?}");
        assert!(devices.iter().all(|device| *device == devices[0]));
        if devices.len() < 6
            && let Ok((head, sealed)) = devices[0].seal_snapshot(sealing[2], from, b"text")
        {
            assert!(sealed.kv >= head.log_kv);
            let opened = open_snapshot(sealing[2], &log(), kv(2), &head, &sealed).expect("as it was sealed");
            if let Ok(joined) = LiveChain::join(opened, head.number, devices[0].chain(), "SELECT 1") {
                devices.push(joined);
            }
        }
        sent.push((head, sealed));
    }
});
