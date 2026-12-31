// Accepting a member's new key judges the teams again (0100): what the member signed under that key waited for the
// person, and is decided once they accept, not only when the team's next object arrives.

use tablepro_keys::body::{KeyBody, KeyObject, VersionBody, WrapBody};
use tablepro_keys::encoding::{KeyDeviceId, KeyPurpose, TeamId, random_uuid};
use tablepro_keys::keys::ScopeKey;
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::scope_key::{KeyRef, Start, VersionRecord};
use tablepro_keys::wrap::{Wrap, Wrapper, scope_key_target};
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{Acceptance, AccountFlows, ArrivalOrder, KeyArrival, ShownAs, TeamFlows};
use tablepro_sync::api::scopes::Role;
use tablepro_sync_testing::FakeServer;

use crate::harness::{Device, foreign_certificate_with_keys, new_account, origin, served, team_pass, v};

// O, T's owner, shows under a new IK that endorses nothing, then restarts T and wraps the restart to A, a member O had
// not confirmed. The restart waits while O's key change is open; once A's person accepts the new key, A takes it, as a
// member does on first use.
#[tokio::test]
async fn accepting_a_member_s_new_key_takes_the_restart_it_wrapped_to_this_account() {
    let server = FakeServer::new();
    let (account, owner) = (new_account(), new_account());
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(owner, Role::Owner), (account, Role::Member)]);
    let o = Device::new(&server, owner, "dev_o").await;
    o.genesis().await;
    team_pass(&o, team).await;
    o.service.create_team_keys(team).await.unwrap();
    let a = Device::new(&server, account, "dev_a").await;
    a.genesis().await;
    team_pass(&a, team).await;

    let (certificate, keys) = foreign_certificate_with_keys(owner, 2);
    let KeyBody::Account(body) = certificate.body else {
        unreachable!("an account certificate")
    };
    let new_ik = body.certificate(owner, v(2)).ik;
    let member = KeyObject {
        id: KeyRecordId::Member {
            account: owner,
            av: v(2),
        },
        body: KeyBody::Member(body),
    };
    let key = KeyRef {
        owner: team.0,
        purpose: KeyPurpose::Team,
        version: v(2),
    };
    let restart_key = ScopeKey::generate().unwrap();
    let record = VersionRecord::sign(&origin(), key, Start::Over, &restart_key, owner, v(2), &keys.ask).unwrap();
    let restart = KeyObject {
        id: KeyRecordId::Version(key),
        body: KeyBody::Version(VersionBody::of(&record)),
    };
    let own_aek = {
        let mut txn = a.txn().await;
        a.service.own_account(txn.as_mut()).await.unwrap().unwrap().public.aek
    };
    let target = scope_key_target(key, account, v(1));
    let wrap = Wrap::seal_scope_key(
        &origin(),
        target,
        &own_aek,
        &restart_key,
        Wrapper {
            account: owner,
            av: v(2),
            key_device: KeyDeviceId(random_uuid().unwrap()),
        },
        &keys.ask,
    )
    .unwrap();
    let wrapped = KeyObject {
        id: KeyRecordId::Wrap(target),
        body: KeyBody::Wrap(WrapBody::of(&wrap)),
    };
    a.service
        .apply_team_objects(KeyArrival {
            scope: ScopeName::Team(team),
            records: vec![served(&member), served(&restart), served(&wrapped)],
            order: ArrivalOrder::InOrder,
            in_force: None,
        })
        .await
        .unwrap();
    let waiting = a.service.team_keys(team).await.unwrap();

    a.service
        .accept_key_change(owner, new_ik, Acceptance::Compared, ShownAs::default())
        .await
        .unwrap();
    let taken = a.service.team_keys(team).await.unwrap();

    assert_eq!((waiting.version, waiting.holder), (None, false));
    assert_eq!((taken.version, taken.holder), (Some(v(2)), true));
}
