// What a hostile server serves a team member, straight to the key layer in order: S3-C1 and S5-M2 of gate G0, with
// the pins and certificates the real account flows keep. Each must fail closed.

use tablepro_keys::body::{AccountBody, KeyBody, KeyObject, VersionBody, WrapBody};
use tablepro_keys::cert::{AccountCertificate, CertKind};
use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, Version};
use tablepro_keys::keys::{AccountKeys, Ed25519Seed, ScopeKey};
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::scope_key::{KeyRef, Start, VersionRecord};
use tablepro_keys::trust::PinHow;
use tablepro_keys::wrap::{Wrap, Wrapper, scope_key_target};
use tablepro_sync::api::ids::{EpochId, KindName, ScopeName};
use tablepro_sync::api::key_flows::{
    AccountFlows, ArrivalOrder, HeldRestart, KeyApplied, KeyArrival, KeyNoticeKind, ScannedCode, TeamFlows, VaultKeyAt,
};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{KeyObjectRow, KeyVersionState, Row, RowKey, StoppedCause};
use tablepro_sync::api::transport::{PulledRecord, ServiceMeta};

use super::flows::{Team, created, team_pass, v};
use super::harness::{Device, new_account, record_of, refused_codes, stored, typed_back};

pub(super) struct Signer {
    account: AccountId,
    av: Version,
    keys: AccountKeys,
    key_device: tablepro_keys::encoding::KeyDeviceId,
}

pub(super) async fn signer(device: &Device) -> Signer {
    let mut txn = device.txn().await;
    let own = device.service.own_account(txn.as_mut()).await.unwrap().unwrap();
    Signer {
        account: device.account,
        av: own.av,
        keys: own.keys,
        key_device: own.device.key_device,
    }
}

// Who a server says signed something: their account and certificate, over keys it made up.
pub(super) async fn impostor(device: &Device) -> Signer {
    Signer {
        keys: AccountKeys::generate().unwrap(),
        ..signer(device).await
    }
}

fn team_key(team: TeamId, version: u32) -> KeyRef {
    KeyRef {
        owner: team.0,
        purpose: KeyPurpose::Team,
        version: v(version),
    }
}

pub(super) fn certificate(by: &Signer, at: u32, ik: &Ed25519Seed) -> KeyObject {
    let public = by.keys.public().unwrap();
    let origin = super::harness::origin();
    let certificate = AccountCertificate::sign(
        &origin,
        by.account,
        v(at),
        CertKind::GenesisOrRotation,
        ik,
        public,
        None,
    )
    .unwrap();
    KeyObject {
        id: KeyRecordId::Member {
            account: by.account,
            av: v(at),
        },
        body: KeyBody::Member(AccountBody::of(&certificate)),
    }
}

pub(super) fn version_object(team: TeamId, number: u32, key: &ScopeKey, by: &Signer) -> KeyObject {
    let record = VersionRecord::sign(
        &super::harness::origin(),
        team_key(team, number),
        Start::Next,
        key,
        by.account,
        by.av,
        &by.keys.ask,
    )
    .unwrap();
    KeyObject {
        id: KeyRecordId::Version(record.key),
        body: KeyBody::Version(VersionBody::of(&record)),
    }
}

fn wrap_object(team: TeamId, number: u32, key: &ScopeKey, by: &Signer, to: &Signer) -> KeyObject {
    let target = scope_key_target(team_key(team, number), to.account, to.av);
    let wrap = Wrap::seal_scope_key(
        &super::harness::origin(),
        target,
        &to.keys.public().unwrap().aek,
        key,
        Wrapper {
            account: by.account,
            av: by.av,
            key_device: by.key_device,
        },
        &by.keys.ask,
    )
    .unwrap();
    KeyObject {
        id: KeyRecordId::Wrap(target),
        body: KeyBody::Wrap(WrapBody::of(&wrap)),
    }
}

fn pulled(object: &KeyObject) -> PulledRecord {
    PulledRecord {
        service: Some(ServiceMeta {
            version: 1,
            revision: 1,
            epoch: EpochId(uuid::Uuid::nil()),
            updated_at_us: 1,
            taken_at_us: 1,
            held_until_us: None,
            expires_at_us: None,
            updated_by: None,
            updated_device: None,
            updated_by_name: None,
        }),
        ..record_of(object)
    }
}

pub(super) async fn served(device: &Device, team: TeamId, objects: &[KeyObject]) -> KeyApplied {
    device
        .service
        .apply_team_objects(KeyArrival {
            scope: ScopeName::Team(team),
            records: objects.iter().map(pulled).collect(),
            order: ArrivalOrder::InOrder,
            in_force: None,
        })
        .await
        .unwrap()
}

// A, an admin, held version 1 and then replaced its recovery key, which its teammate P followed. A removed device
// still holds A's account keys from `av` 1. M is an account the server added, with keys but no confirmation.
struct Stage {
    t: Team,
    p: Device,
    m: Signer,
    a_before: Signer,
}

async fn staged() -> Stage {
    let (a_id, p_id, m_id) = (new_account(), new_account(), new_account());
    let t = created(&[(a_id, Role::Admin), (p_id, Role::Editor), (m_id, Role::Member)]).await;
    let (a, recovery) = t.joined_with_recovery(a_id, "a-row").await;
    let p = t.confirmed(p_id, "p-row").await;
    let m = t.joined(m_id, "m-row").await;
    team_pass(&t.owner, t.team).await;
    t.owner.service.confirm_member(t.team, a_id).await.unwrap();
    let a_before = signer(&a).await;
    a.pull().await;
    let draft = a.service.begin_replace(recovery).await.unwrap();
    a.service
        .finish_replace(draft.recovery.draft, typed_back(&draft.recovery), Vec::new())
        .await
        .unwrap();
    // The server hides that the team is due a rotation, which P would run before the test's own versions.
    t.server.set_rotation_due(t.team, false);
    a.service.publish_member_certificate(t.team).await.unwrap();
    team_pass(&p, t.team).await;
    assert_eq!(p.pin(a_id).await.unwrap().av, v(2));
    let m = signer(&m).await;
    Stage { t, p, m, a_before }
}

#[tokio::test]
async fn s3_c1_a_version_under_a_removed_devices_old_key_then_its_recipients_version_stop_the_member_at_one() {
    let s = staged().await;
    let (attacker_two, attacker_three) = (ScopeKey::generate().unwrap(), ScopeKey::generate().unwrap());
    let p_signer = signer(&s.p).await;
    let objects = [
        version_object(s.t.team, 2, &attacker_two, &s.a_before),
        wrap_object(s.t.team, 2, &attacker_two, &s.a_before, &s.m),
        version_object(s.t.team, 3, &attacker_three, &s.m),
        wrap_object(s.t.team, 3, &attacker_three, &s.m, &p_signer),
    ];

    let applied = served(&s.p, s.t.team, &objects).await;

    // A replace stands in for the device removal K7-2 builds; the old key's `av` is below A's newest either way.
    assert_eq!(refused_codes(&applied).first(), Some(&"keys.stale"));
    let keys = s.p.service.team_keys(s.t.team).await.unwrap();
    assert_eq!((keys.version, keys.state), (Some(v(1)), KeyVersionState::Stopped));
    assert_eq!(keys.stopped_cause, Some(StoppedCause::CatchUp));
    assert!(!keys.holder);
}

#[tokio::test]
async fn s5_m2_a_stopped_member_counts_no_wrap_it_first_sees_and_refuses_the_rotation_of_an_account_it_never_counted() {
    let s = staged().await;
    let p_signer = signer(&s.p).await;
    let stale = ScopeKey::generate().unwrap();
    served(&s.p, s.t.team, &[version_object(s.t.team, 2, &stale, &s.a_before)]).await;
    let one = ScopeKey::generate().unwrap();
    let rotation = ScopeKey::generate().unwrap();
    s.t.server.set_role(s.t.team, s.m.account, Some(Role::Admin));
    team_pass(&s.p, s.t.team).await;

    let applied = served(
        &s.p,
        s.t.team,
        &[
            wrap_object(s.t.team, 1, &one, &s.a_before, &s.m),
            version_object(s.t.team, 3, &rotation, &s.m),
            wrap_object(s.t.team, 3, &rotation, &s.m, &p_signer),
        ],
    )
    .await;

    assert!(refused_codes(&applied).contains(&"keys.not_holder"), "{applied:?}");
    let keys = s.p.service.team_keys(s.t.team).await.unwrap();
    assert_eq!((keys.version, keys.state), (Some(v(1)), KeyVersionState::Stopped));
}

// 0108: only a device that joined with no record of the team goes up by who may hold it. A's own computer counted the
// holders itself, so a confirmation its left keys sign later, and what that account signs, stop it as they stop P.
#[tokio::test]
async fn an_admin_whose_device_counted_the_holders_takes_nothing_from_a_member_its_lost_keys_confirm_later() {
    let (a_id, m_id) = (new_account(), new_account());
    let t = created(&[(a_id, Role::Admin), (m_id, Role::Member)]).await;
    let (a, recovery) = t.joined_with_recovery(a_id, "a-row").await;
    let m = signer(&t.joined(m_id, "m-row").await).await;
    team_pass(&t.owner, t.team).await;
    t.owner.service.confirm_member(t.team, a_id).await.unwrap();
    team_pass(&a, t.team).await;
    let lost = signer(&a).await;
    a.pull().await;
    let draft = a.service.begin_replace(recovery).await.unwrap();
    a.service
        .finish_replace(draft.recovery.draft, typed_back(&draft.recovery), Vec::new())
        .await
        .unwrap();
    let own = signer(&a).await;
    let (one, two) = (ScopeKey::generate().unwrap(), ScopeKey::generate().unwrap());

    let applied = served(
        &a,
        t.team,
        &[
            wrap_object(t.team, 1, &one, &lost, &m),
            version_object(t.team, 2, &two, &m),
            wrap_object(t.team, 2, &two, &m, &own),
        ],
    )
    .await;

    assert!(refused_codes(&applied).contains(&"keys.not_holder"), "{applied:?}");
    let keys = a.service.team_keys(t.team).await.unwrap();
    assert_eq!((keys.version, keys.state), (Some(v(1)), KeyVersionState::Stopped));
}

// The version in force is the replay position: a stopped member still counts the versions the server served, so an
// envelope a removed device writes under the old key after them is refused, as the honest server would refuse it.
#[tokio::test]
async fn the_version_in_force_follows_what_the_server_served_and_an_envelope_under_an_older_one_is_stale() {
    let s = staged().await;
    let p_signer = signer(&s.p).await;
    let (attacker_two, attacker_three) = (ScopeKey::generate().unwrap(), ScopeKey::generate().unwrap());

    let applied = served(
        &s.p,
        s.t.team,
        &[
            version_object(s.t.team, 2, &attacker_two, &s.a_before),
            version_object(s.t.team, 3, &attacker_three, &s.m),
            wrap_object(s.t.team, 3, &attacker_three, &s.m, &p_signer),
        ],
    )
    .await;

    assert_eq!(applied.in_force, Some(v(3)));
    let keys = s.p.service.team_keys(s.t.team).await.unwrap();
    assert_eq!((keys.version, keys.state), (Some(v(1)), KeyVersionState::Stopped));
    let sealed =
        s.t.owner
            .service
            .seal_team_envelope(
                s.t.team,
                tablepro_keys::envelope::EnvelopeId::new(
                    tablepro_keys::envelope::ParentKind::LibraryConnection,
                    "warehouse",
                    tablepro_keys::envelope::SecretKind::Password,
                )
                .unwrap(),
                secrecy::SecretString::from("old"),
                serde_json::json!({}),
                None,
            )
            .await
            .unwrap();
    let opened =
        s.p.service
            .open_team_envelope(
                s.t.team,
                tablepro_keys::envelope::EnvelopeId::new(
                    tablepro_keys::envelope::ParentKind::LibraryConnection,
                    "warehouse",
                    tablepro_keys::envelope::SecretKind::Password,
                )
                .unwrap(),
                sealed,
                applied.in_force,
            )
            .await;
    assert_eq!(opened.unwrap_err().code(), "keys.stale");
}

// A catch-up stop clears only through the stop flow: the owner, who held version 1, re-confirms the stopped member with
// version 3 and its wrap, and the member takes it and queues the withdrawal of its report in the same commit.
#[tokio::test]
async fn a_stopped_member_takes_a_holding_owners_re_confirmation_and_withdraws_its_report() {
    let s = staged().await;
    let p_signer = signer(&s.p).await;
    let owner = signer(&s.t.owner).await;
    let stale = ScopeKey::generate().unwrap();
    served(&s.p, s.t.team, &[version_object(s.t.team, 2, &stale, &s.a_before)]).await;
    let stopped = s.p.service.team_keys(s.t.team).await.unwrap();
    let three = ScopeKey::generate().unwrap();

    let applied = served(
        &s.p,
        s.t.team,
        &[
            version_object(s.t.team, 3, &three, &owner),
            wrap_object(s.t.team, 3, &three, &owner, &p_signer),
        ],
    )
    .await;

    assert_eq!(stopped.stopped_cause, Some(StoppedCause::CatchUp));
    assert!(refused_codes(&applied).is_empty(), "{applied:?}");
    let keys = s.p.service.team_keys(s.t.team).await.unwrap();
    assert_eq!((keys.version, keys.state), (Some(v(3)), KeyVersionState::Ok));
    assert_eq!(keys.stopped_cause, None);
    let withdrawal =
        tablepro_sync::api::state::RowKey::KeyPending(tablepro_sync::api::state::PendingFlow::StopWithdrawal {
            team: s.t.team,
        });
    assert!(s.p.txn().await.get(&withdrawal).await.unwrap().is_some());
}

// The replay position goes past a version this device refuses for good only to the version it holds, by the record it
// verified and the server served, and only in a set: nothing else a server puts there moves it.
#[tokio::test]
async fn the_version_in_force_passes_a_refused_one_only_to_the_record_the_device_verified() {
    let s = staged().await;
    let p_signer = signer(&s.p).await;
    let owner = signer(&s.t.owner).await;
    // The keys of a certificate at `av` 2 P doesn't follow.
    let refused = Signer { av: v(2), ..s.a_before };
    let (two, three) = (ScopeKey::generate().unwrap(), ScopeKey::generate().unwrap());
    let second = version_object(s.t.team, 2, &two, &refused);
    served(&s.p, s.t.team, std::slice::from_ref(&second)).await;
    let replay = async || s.p.service.team_replay(s.t.team, Some(v(1))).await.unwrap();
    assert_eq!(replay().await, Some(v(1)));

    let applied = served(
        &s.p,
        s.t.team,
        &[
            version_object(s.t.team, 3, &three, &owner),
            wrap_object(s.t.team, 3, &three, &owner, &p_signer),
        ],
    )
    .await;
    let keys = s.p.service.team_keys(s.t.team).await.unwrap();
    assert_eq!((keys.version, keys.state), (Some(v(3)), KeyVersionState::Ok));
    assert_eq!(applied.in_force, Some(v(1)));
    assert_eq!(replay().await, Some(v(3)));

    let four = ScopeKey::generate().unwrap();
    served(&s.p, s.t.team, &[version_object(s.t.team, 4, &four, &refused)]).await;
    assert_eq!(replay().await, Some(v(3)), "a version above the one held");

    served(&s.p, s.t.team, &[second]).await;
    let again = s.p.service.team_replay(s.t.team, Some(v(3))).await.unwrap();
    assert_eq!(again, Some(v(3)), "an older version served again");

    let id = version_object(s.t.team, 3, &three, &owner).id;
    let place = RowKey::KeyObject(
        ScopeName::Team(s.t.team),
        KindName::parse(id.kind().name()).unwrap(),
        id.to_wire(),
    );
    let Some(Row::KeyObject(verified)) = s.p.get(place.clone()).await else {
        panic!("no record of version 3")
    };
    let other = version_object(s.t.team, 3, &four, &owner);
    s.p.put(vec![Row::KeyObject(KeyObjectRow {
        fields: other.fields_json(),
        ..verified.clone()
    })])
    .await;
    assert_eq!(replay().await, Some(v(1)), "another record at its place");

    s.p.put(vec![Row::KeyObject(KeyObjectRow {
        served: None,
        ..verified
    })])
    .await;
    assert_eq!(replay().await, Some(v(1)), "a record the server never served");

    let mut txn = s.p.txn().await;
    txn.delete(&place).await.unwrap();
    txn.commit().await.unwrap();
    assert_eq!(replay().await, Some(v(1)), "no record there");
}

fn restart_object(team: TeamId, number: u32, key: &ScopeKey, by: &Signer) -> KeyObject {
    let record = VersionRecord::sign(
        &super::harness::origin(),
        team_key(team, number),
        Start::Over,
        key,
        by.account,
        by.av,
        &by.keys.ask,
    )
    .unwrap();
    KeyObject {
        id: KeyRecordId::Version(record.key),
        body: KeyBody::Version(VersionBody::of(&record)),
    }
}

// 0064's vectors: a restart shown to a member that held an earlier version is held and nothing is taken under it; words
// of another key are no acceptance; the person compares the signer's words and accepts, and the restart applies with
// its signer a holder. P was left out of version 2, so its account holds nothing current and only the comparison
// stands between it and a key the server's own account M made.
#[tokio::test]
async fn a_restart_another_account_signed_waits_for_the_person_to_compare_its_signers_words() {
    let s = staged().await;
    let p_signer = signer(&s.p).await;
    team_pass(&s.t.owner, s.t.team).await;
    s.t.owner
        .service
        .rotate_team(s.t.team, vec![s.p.account])
        .await
        .unwrap();
    team_pass(&s.p, s.t.team).await;
    let left_out = s.p.service.team_keys(s.t.team).await.unwrap();
    let restart = ScopeKey::generate().unwrap();

    let applied = served(
        &s.p,
        s.t.team,
        &[
            restart_object(s.t.team, 3, &restart, &s.m),
            wrap_object(s.t.team, 3, &restart, &s.m, &p_signer),
        ],
    )
    .await;

    assert_eq!((left_out.version, left_out.holder), (Some(v(2)), false));
    assert!(refused_codes(&applied).is_empty(), "{applied:?}");
    let held = s.p.service.team_keys(s.t.team).await.unwrap();
    assert_eq!((held.version, held.state), (Some(v(2)), KeyVersionState::Stopped));
    assert_eq!(held.stopped_cause, Some(StoppedCause::RestartHeld));
    let shown = s.p.service.held_restart(s.t.team).await.unwrap().unwrap();
    assert_eq!((shown.version, shown.signer), (v(3), s.m.account));
    assert_eq!(shown.words.words.len(), 6);
    let sealed =
        s.p.service
            .seal_team_envelope(
                s.t.team,
                tablepro_keys::envelope::EnvelopeId::new(
                    tablepro_keys::envelope::ParentKind::LibraryConnection,
                    "warehouse",
                    tablepro_keys::envelope::SecretKind::Password,
                )
                .unwrap(),
                secrecy::SecretString::from("new"),
                serde_json::json!({}),
                None,
            )
            .await;
    assert_eq!(sealed.unwrap_err().code(), "keys.restart_held");
    // What was typed together before still opens (0164).
    let live = s.p.service.vault_sealing_key(s.t.team).await;
    assert_eq!(live.unwrap_err().code(), "keys.restart_held");
    assert!(matches!(
        s.p.service.vault_key_at(s.t.team, v(1)).await.unwrap(),
        VaultKeyAt::Held(_)
    ));

    // The restart came because no holder is left among the owners and admins; a roster read saying so ends nothing.
    for account in [s.t.owner.account, s.a_before.account] {
        s.t.server.set_role(s.t.team, account, Some(Role::Member));
    }
    s.t.server.set_role(s.t.team, s.m.account, Some(Role::Owner));
    team_pass(&s.p, s.t.team).await;
    assert_eq!(
        s.p.service.team_keys(s.t.team).await.unwrap().stopped_cause,
        Some(StoppedCause::RestartHeld)
    );

    let other = tablepro_keys::keys::Ed25519Seed::generate().unwrap().public().unwrap();
    let wrong = s.p.service.accept_restart(s.t.team, other).await;
    assert_eq!(wrong.unwrap_err().code(), "keys.restart_held");
    assert_eq!(
        s.p.service.team_keys(s.t.team).await.unwrap().stopped_cause,
        Some(StoppedCause::RestartHeld)
    );

    // Words that didn't match keep the restart held, to be compared again right there.
    s.p.service
        .account_words_differ(s.m.account, shown.words.ik)
        .await
        .unwrap();
    team_pass(&s.p, s.t.team).await;
    assert!(!shown.words_differed);
    assert_eq!(
        s.p.service.held_restart(s.t.team).await.unwrap().unwrap(),
        HeldRestart {
            words_differed: true,
            ..shown.clone()
        }
    );
    assert_eq!(
        s.p.service.team_keys(s.t.team).await.unwrap().stopped_cause,
        Some(StoppedCause::RestartHeld)
    );
    let wrong = s.p.service.accept_restart(s.t.team, other).await;
    assert_eq!(wrong.unwrap_err().code(), "keys.restart_held");
    assert!(s.p.pin(s.m.account).await.unwrap().alert);
    // An approval's merge raises it for the alert it opens.
    let changed = KeyNoticeKind::KeysChanged { account: s.m.account };
    s.p.service.raise_notice(changed.clone()).unwrap();

    s.p.service.accept_restart(s.t.team, shown.signer_ik).await.unwrap();

    let notices = s.p.service.notices().await.unwrap();
    assert!(notices.iter().all(|notice| notice.kind != changed));

    let taken = s.p.service.team_keys(s.t.team).await.unwrap();
    assert_eq!(
        (taken.version, taken.state, taken.stopped_cause),
        (Some(v(3)), KeyVersionState::Ok, None)
    );
    assert!(taken.holder);
    let pin = s.p.pin(s.m.account).await.unwrap();
    assert_eq!((pin.ik, pin.how, pin.alert), (shown.signer_ik, PinHow::Compared, false));
}

// Other keys on offer are answered first: words of the pinned ones take no restart meanwhile.
#[tokio::test]
async fn a_held_restart_waits_while_its_signer_has_other_keys_on_offer() {
    let s = staged().await;
    let p_signer = signer(&s.p).await;
    team_pass(&s.t.owner, s.t.team).await;
    s.t.owner
        .service
        .rotate_team(s.t.team, vec![s.p.account])
        .await
        .unwrap();
    team_pass(&s.p, s.t.team).await;
    let restart = ScopeKey::generate().unwrap();
    served(
        &s.p,
        s.t.team,
        &[
            restart_object(s.t.team, 3, &restart, &s.m),
            wrap_object(s.t.team, 3, &restart, &s.m, &p_signer),
        ],
    )
    .await;
    let shown = s.p.service.held_restart(s.t.team).await.unwrap().unwrap();
    s.p.service
        .account_words_differ(s.m.account, shown.words.ik)
        .await
        .unwrap();

    let unrelated = Ed25519Seed::generate().unwrap();
    let av = s.p.pin(s.m.account).await.unwrap().av.get() + 1;
    served(&s.p, s.t.team, &[certificate(&s.m, av, &unrelated)]).await;
    let accepted = s.p.service.accept_restart(s.t.team, shown.signer_ik).await;

    assert_eq!(accepted.unwrap_err().code(), "sync.not_allowed");
    assert!(s.p.pin(s.m.account).await.unwrap().alert);
}

// First use looks at every certificate of someone new, so it must leave alone a person this account compared: in another
// scope too, whatever that scope shows first.
#[tokio::test]
async fn a_compared_teammate_keeps_their_pin_whatever_certificate_another_vault_shows_first() {
    let Stage { t, p, m, .. } = staged().await;
    let known = p.pin(m.account).await.unwrap();
    let words = p.service.fingerprint(m.account).await.unwrap();
    let scanned = p.service.compare_qr(m.account, words.qr.clone()).await.unwrap();
    assert_eq!(scanned, ScannedCode::Matches);
    let compared = p.pin(m.account).await.unwrap();
    assert_eq!((compared.ik, compared.how), (known.ik, PinHow::Compared));
    let unrelated = Ed25519Seed::generate().unwrap();

    let older = TeamId(tablepro_keys::encoding::random_uuid().unwrap());
    let real = KeyObject::parse(
        "key.member",
        &format!("{}/1", m.account.to_wire()),
        stored(
            &t.server,
            m.account,
            "key.account",
            &format!("{}/1", m.account.to_wire()),
        )
        .fields_json()
        .as_bytes(),
    )
    .unwrap();
    let applied = served(&p, older, &[real, certificate(&m, 2, &unrelated)]).await;
    assert!(applied.refused.is_empty(), "{:?}", refused_codes(&applied));
    let alerted = p.pin(m.account).await.unwrap();
    assert_eq!(
        (alerted.ik, alerted.av, alerted.alert, alerted.replaced),
        (compared.ik, v(1), true, Vec::new())
    );

    p.put(vec![Row::KeyPin(compared.clone())]).await;
    let first = TeamId(tablepro_keys::encoding::random_uuid().unwrap());
    let applied = served(&p, first, &[certificate(&m, 1, &unrelated)]).await;
    assert_eq!(refused_codes(&applied), ["keys.signature"]);
    assert_eq!(p.pin(m.account).await.unwrap(), compared);
}
