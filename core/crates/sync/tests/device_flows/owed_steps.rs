// What an account rotation owes its teams (0100): each team the account held when the rotation began is rotated
// without the members the removal review marked, whatever rotates the team after it, whatever stops the team for a
// while, and across Sign Out and the takeover of the file.

use std::sync::Arc;

use secrecy::SecretString;
use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, random_uuid};
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::scope_key::KeyRef;
use tablepro_keys::wrap::scope_key_target;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::{KindName, ScopeName};
use tablepro_sync::api::key_flows::{
    AccountFlows, DeviceFlows, ReviewedMember, ShownAs, StopAction, StopFlows, TeamFlows,
};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{KeyTrust, PendingFlow, Row, RowKey, ScopeRow, StoppedCause};
use tablepro_sync::api::transport::{RejectedCode, ServiceTransport, TransportError};
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::key_flows::HookCall;

use crate::harness::{
    Device, approve, new_account, opened_with, owned_team, put_rows, stored_in_team, team_pass, typed_back, v,
};
use crate::rotation::rotate_keeping_only_self;

fn version_id(team: TeamId, number: u32) -> String {
    KeyRecordId::Version(team_key(team, number)).to_wire()
}

fn team_key(team: TeamId, number: u32) -> KeyRef {
    KeyRef {
        owner: team.0,
        purpose: KeyPurpose::Team,
        version: v(number),
    }
}

// Whether the server holds a wrap of the team's version `number` to `account` at `av` 1, where the member stays.
fn wrapped_to(server: &FakeServer, team: TeamId, number: u32, account: AccountId) -> bool {
    let target = scope_key_target(team_key(team, number), account, v(1));
    stored_in_team(server, team, "key.wrap", &KeyRecordId::Wrap(target).to_wire())
}

fn flow(av: u32) -> RowKey {
    RowKey::KeyPending(PendingFlow::AccountRotation { av: v(av) })
}

fn owed(av: u32) -> RowKey {
    RowKey::KeyPending(PendingFlow::OwedTeamSteps { av: v(av) })
}

async fn key_device(device: &Device) -> tablepro_keys::encoding::KeyDeviceId {
    device.service.device_keys().await.unwrap().current.unwrap().key_device
}

// While a team refills against a new epoch no roster decides for it, so its step waits.
async fn refilling(device: &Device, team: TeamId, refill: bool) {
    let Some(Row::Scope(row)) = device.get(RowKey::Scope(ScopeName::Team(team))).await else {
        unreachable!("no scope row for the team")
    };
    put_rows(device, vec![Row::Scope(ScopeRow { refill, ..row })]).await;
}

// A, B and C are one person's devices; T is A's team, where A confirmed M while B held the account's keys, and C syncs
// it too. B is then lost.
struct Stage {
    server: Arc<FakeServer>,
    member: AccountId,
    team: TeamId,
    a: Device,
    b: Device,
    c: Device,
    r: SecretString,
}

async fn stage() -> Stage {
    let server = FakeServer::new();
    let (account, member) = (new_account(), new_account());
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(account, Role::Owner), (member, Role::Member)]);
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let b = Device::new(&server, account, "dev_b").await;
    approve(&b, &a).await;
    let c = Device::new(&server, account, "dev_c").await;
    approve(&c, &a).await;
    team_pass(&a, team).await;
    a.service.create_team_keys(team).await.unwrap();
    let m = Device::new(&server, member, "dev_m").await;
    m.genesis().await;
    team_pass(&m, team).await;
    team_pass(&a, team).await;
    a.service
        .confirm_member(team, member, ShownAs::default())
        .await
        .unwrap();
    team_pass(&c, team).await;
    Stage {
        server,
        member,
        team,
        a,
        b,
        c,
        r,
    }
}

impl Stage {
    // A removes B's row, then its keys, keeps C and marks M; T's step waits, as for a team that refills.
    async fn removal_marking_the_member(&self) {
        refilling(&self.a, self.team, true).await;
        self.server.set_step_up(&self.a.row, true);
        self.a.service.remove_device_row(self.b.row.clone()).await.unwrap();
        let review = self
            .a
            .service
            .begin_removal(self.r.clone(), vec![key_device(&self.b).await])
            .await
            .unwrap();
        let marked: Vec<ReviewedMember> = review
            .members
            .iter()
            .filter(|reviewed| reviewed.team == self.team && reviewed.account == self.member)
            .cloned()
            .collect();
        assert_eq!(
            marked.len(),
            1,
            "the review lists the member A confirmed while B held the keys"
        );
        self.a
            .service
            .finish_removal(review.review, vec![key_device(&self.c).await], marked)
            .await
            .unwrap();
        assert!(!stored_in_team(
            &self.server,
            self.team,
            "key.version",
            &version_id(self.team, 2)
        ));
    }
}

// A replaces its recovery key while the removal still owes T. The replace carries the mark, so ending the removal's
// flow when the replace applies does not give M the next team key.
#[tokio::test]
async fn a_replace_on_the_same_device_carries_the_removal_s_marks() {
    let s = stage().await;
    s.removal_marking_the_member().await;
    let draft = s.a.service.begin_replace(s.r.clone()).await.unwrap();
    s.a.service
        .finish_replace(draft.recovery.draft, typed_back(&draft.recovery), Vec::new())
        .await
        .unwrap();
    refilling(&s.a, s.team, false).await;

    s.a.service.resume_rotation(v(3)).await.unwrap();
    s.a.service.resume_rotation(v(2)).await.unwrap();

    assert!(stored_in_team(&s.server, s.team, "key.version", &version_id(s.team, 2)));
    assert!(!wrapped_to(&s.server, s.team, 2, s.member));
    assert!(s.a.get(flow(2)).await.is_none());
    assert!(s.a.get(flow(3)).await.is_none());
}

// C, kept by A's removal, replaces the recovery key and rotates T as any holder may after a replace, keeping M, whom
// only A's review marked. A's removal step finds a version its account wrote since, which M holds, and rotates T again
// without M.
#[tokio::test]
async fn a_rotation_another_device_of_the_account_wrote_with_a_marked_member_does_not_meet_the_step() {
    let s = stage().await;
    s.removal_marking_the_member().await;
    s.c.pull().await;
    let draft = s.c.service.begin_replace(s.r.clone()).await.unwrap();
    s.c.service
        .finish_replace(
            draft.recovery.draft,
            typed_back(&draft.recovery),
            vec![key_device(&s.a).await],
        )
        .await
        .unwrap();
    s.c.service.resume_rotation(v(3)).await.unwrap();
    let kept_by_c = wrapped_to(&s.server, s.team, 2, s.member);
    s.a.pull().await;
    refilling(&s.a, s.team, false).await;
    team_pass(&s.a, s.team).await;

    s.a.service.resume_rotation(v(2)).await.unwrap();

    assert!(kept_by_c);
    assert!(stored_in_team(&s.server, s.team, "key.version", &version_id(s.team, 3)));
    assert!(!wrapped_to(&s.server, s.team, 3, s.member));
    assert!(s.a.get(flow(2)).await.is_none());
}

// The same, then C replaces the key again and its team step has not run, so the account stands past the `av` C
// rotated T under. A took that version before and counted M among its holders, which still stands: A rotates T again
// without M.
#[tokio::test]
async fn a_marked_member_a_later_account_av_makes_stale_still_holds_the_version() {
    let s = stage().await;
    s.removal_marking_the_member().await;
    s.c.pull().await;
    let replaced = replace_keeping(&s.c, &s.r, &s.a).await;
    s.c.service.resume_rotation(v(3)).await.unwrap();
    s.a.pull().await;
    team_pass(&s.a, s.team).await;
    replace_keeping(&s.c, &replaced, &s.a).await;
    s.a.pull().await;
    refilling(&s.a, s.team, false).await;
    team_pass(&s.a, s.team).await;

    s.a.service.resume_rotation(v(2)).await.unwrap();

    assert!(wrapped_to(&s.server, s.team, 2, s.member));
    assert!(stored_in_team(&s.server, s.team, "key.version", &version_id(s.team, 3)));
    assert!(!wrapped_to(&s.server, s.team, 3, s.member));
}

// The other order: A meets the version C wrote only once the account stands past the `av` C wrote it under. A stops
// there and its step waits; C's next step rotates T, still keeping M, and A, taking that version, rotates T again
// without M.
#[tokio::test]
async fn a_version_a_meets_only_after_the_account_moved_on_leaves_the_step_waiting_until_it_can_judge_it() {
    let s = stage().await;
    s.removal_marking_the_member().await;
    s.c.pull().await;
    let replaced = replace_keeping(&s.c, &s.r, &s.a).await;
    s.c.service.resume_rotation(v(3)).await.unwrap();
    replace_keeping(&s.c, &replaced, &s.a).await;
    s.a.pull().await;
    refilling(&s.a, s.team, false).await;
    team_pass(&s.a, s.team).await;
    s.a.service.resume_rotation(v(2)).await.unwrap();
    let waited =
        s.a.get(flow(2)).await.is_some() && !stored_in_team(&s.server, s.team, "key.version", &version_id(s.team, 3));
    s.c.service.resume_rotation(v(4)).await.unwrap();
    team_pass(&s.a, s.team).await;
    s.a.service.resume_rotation(v(2)).await.unwrap();

    assert!(waited);
    assert!(wrapped_to(&s.server, s.team, 3, s.member));
    assert!(stored_in_team(&s.server, s.team, "key.version", &version_id(s.team, 4)));
    assert!(!wrapped_to(&s.server, s.team, 4, s.member));
    assert!(s.a.get(flow(2)).await.is_none());
}

// The new recovery key's text.
async fn replace_keeping(device: &Device, recovery: &SecretString, keep: &Device) -> SecretString {
    let draft = device.service.begin_replace(recovery.clone()).await.unwrap();
    device
        .service
        .finish_replace(
            draft.recovery.draft,
            typed_back(&draft.recovery),
            vec![key_device(keep).await],
        )
        .await
        .unwrap();
    draft.recovery.text
}

// The person rotates T by hand while the removal still owes it: the rotation leaves M out too, and the removal's step
// is met by it.
#[tokio::test]
async fn a_rotation_by_hand_leaves_out_the_members_a_removal_still_owes_the_team() {
    let s = stage().await;
    s.server.set_step_up(&s.a.row, true);
    s.a.service.remove_device_row(s.b.row.clone()).await.unwrap();
    // The account rotation and the certificate copied into T apply; the team rotation is refused.
    s.a.wire.refuse_push_after(2, RejectedCode::BadStatement);
    let review =
        s.a.service
            .begin_removal(s.r.clone(), vec![key_device(&s.b).await])
            .await
            .unwrap();
    let marked: Vec<ReviewedMember> = review
        .members
        .iter()
        .filter(|reviewed| reviewed.account == s.member)
        .cloned()
        .collect();
    s.a.service
        .finish_removal(review.review, vec![key_device(&s.c).await], marked)
        .await
        .unwrap();
    team_pass(&s.a, s.team).await;

    s.a.service.rotate_team(s.team, Vec::new()).await.unwrap();
    s.a.service.resume_rotation(v(2)).await.unwrap();

    assert!(stored_in_team(&s.server, s.team, "key.version", &version_id(s.team, 2)));
    assert!(!wrapped_to(&s.server, s.team, 2, s.member));
    assert!(!stored_in_team(
        &s.server,
        s.team,
        "key.version",
        &version_id(s.team, 3)
    ));
    assert!(s.a.get(flow(2)).await.is_none());
}

// A team stopped on this device when the removal runs is still owed: its step waits for the stop to clear instead of
// being marked done unrotated, which would leave the team `rotation due` with every other holder waiting on this flow.
async fn a_stopped_team_waits(cause: StoppedCause) {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let team = owned_team(&a).await;
    let key = RowKey::KeyVersion(ScopeName::Team(team), KeyPurpose::Team);
    let Some(Row::KeyVersion(ok)) = a.get(key).await else {
        unreachable!("no team row")
    };
    let mut stopped = ok.clone();
    stopped.stop(cause);
    put_rows(&a, vec![Row::KeyVersion(stopped)]).await;

    rotate_keeping_only_self(&a, &r).await;
    let waiting = a.get(flow(2)).await.is_some();
    let unrotated = !stored_in_team(&server, team, "key.version", &version_id(team, 2));
    put_rows(&a, vec![Row::KeyVersion(ok)]).await;
    a.service.resume_rotation(v(2)).await.unwrap();

    assert!(waiting);
    assert!(unrotated);
    assert!(stored_in_team(&server, team, "key.version", &version_id(team, 2)));
    assert!(a.get(flow(2)).await.is_none());
}

#[tokio::test]
async fn a_team_stopped_by_a_catch_up_is_rotated_once_the_stop_clears() {
    a_stopped_team_waits(StoppedCause::CatchUp).await;
}

#[tokio::test]
async fn a_team_holding_a_restart_is_rotated_once_the_restart_is_decided() {
    a_stopped_team_waits(StoppedCause::RestartHeld).await;
}

// A recovery on a file with no anchor drops the team rows before its steps run. It named the teams it held first, so
// each waits for the team's next pull and is rotated then, not marked done.
#[tokio::test]
async fn an_unanchored_recovery_rotates_the_teams_it_held_once_they_are_pulled_again() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let team = owned_team(&a).await;
    let d = Device::new(&server, account, "dev_d").await;
    approve(&d, &a).await;
    team_pass(&d, team).await;
    let d = d.reopen(opened_with(KeyTrust::Unanchored)).await;

    d.service.recover(r).await.unwrap();
    d.server_approves().await;
    d.service.resume_rotation(v(2)).await.unwrap();
    let waited = d.get(flow(2)).await.is_some() && !stored_in_team(&server, team, "key.version", &version_id(team, 2));
    team_pass(&d, team).await;
    d.service.resume_rotation(v(2)).await.unwrap();

    assert!(waited);
    assert!(stored_in_team(&server, team, "key.version", &version_id(team, 2)));
    assert!(d.get(flow(2)).await.is_none());
}

// A signs out while its removal still owes T. The keys go and the mark stays. Approved again, A holds only the
// account's current keys, and T is still wrapped to the older one; C, which holds it, rotates T by hand and keeps M,
// whom only A's review marked. A then reads that version and rotates T again without M.
#[tokio::test]
async fn sign_out_keeps_the_marks_a_removal_owes_for_the_next_approved_device() {
    let s = stage().await;
    s.removal_marking_the_member().await;

    s.a.service.sign_out().await.unwrap();
    let kept = s.a.get(owed(2)).await.is_some() && s.a.get(flow(2)).await.is_none();
    s.c.pull().await;
    approve(&s.a, &s.c).await;
    team_pass(&s.c, s.team).await;
    s.c.service.rotate_team(s.team, Vec::new()).await.unwrap();
    let kept_by_c = wrapped_to(&s.server, s.team, 2, s.member);
    refilling(&s.a, s.team, false).await;
    team_pass(&s.a, s.team).await;
    s.a.service.resume_rotation(v(2)).await.unwrap();

    assert!(kept);
    assert!(kept_by_c);
    assert!(stored_in_team(&s.server, s.team, "key.version", &version_id(s.team, 3)));
    assert!(!wrapped_to(&s.server, s.team, 3, s.member));
    assert!(s.a.get(owed(2)).await.is_none());
}

// A step that waits asks for no pass of its own, so a device that cannot finish it is not woken on every pass.
#[tokio::test]
async fn a_waiting_team_step_asks_for_no_pass() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let team = owned_team(&a).await;
    refilling(&a, team, true).await;
    rotate_keeping_only_self(&a, &r).await;
    let before = a.hooks.calls().len();

    a.service.resume_rotation(v(2)).await.unwrap();

    assert!(!a.hooks.calls()[before..].contains(&HookCall::PassSoon));
    assert!(a.get(flow(2)).await.is_some());
}

// A step the server turns away for now ends the resume with that error, the flow's row written first, so the pass
// backs off for the server's `Retry-After` instead of asking for another at once.
#[tokio::test]
async fn a_team_step_the_server_rate_limits_ends_the_resume_with_that_error() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let team = owned_team(&a).await;
    refilling(&a, team, true).await;
    rotate_keeping_only_self(&a, &r).await;
    refilling(&a, team, false).await;
    let before = a.hooks.calls().len();
    let limited = TransportError::RateLimited {
        retry_after_ms: Some(30_000),
    };
    a.wire.fail_next_push(limited.clone());

    let resumed = a.service.resume_rotation(v(2)).await;

    assert_eq!(resumed, Err(SyncError::Transport(limited)));
    assert!(!a.hooks.calls()[before..].contains(&HookCall::PassSoon));
    assert!(a.get(flow(2)).await.is_some());
    assert!(!stored_in_team(&server, team, "key.version", &version_id(team, 2)));
}

// D holds the team's key objects from before its recovery, but judged none of them, so its flow named no team. The step
// waits until an arrival judges them, and rotates the team the account held under its old key.
#[tokio::test]
async fn a_recovery_on_a_new_device_rotates_the_team_it_had_read_but_not_judged() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let team = owned_team(&a).await;
    let d = Device::new(&server, account, "dev_d").await;
    d.pull().await;
    team_pass(&d, team).await;

    d.service.recover(r).await.unwrap();
    d.server_approves().await;
    d.service.resume_rotation(v(2)).await.unwrap();
    let waited = d.get(flow(2)).await.is_some() && !stored_in_team(&server, team, "key.version", &version_id(team, 2));
    team_pass(&d, team).await;
    d.service.resume_rotation(v(2)).await.unwrap();

    assert!(waited);
    assert!(stored_in_team(&server, team, "key.version", &version_id(team, 2)));
    assert!(d.get(flow(2)).await.is_none());
}

// The owner rotated by hand before the member's new device got to it, with a wrap to the member's new key.
#[tokio::test]
async fn a_recovery_on_a_new_device_leaves_a_team_already_rotated_for_its_new_key() {
    let server = FakeServer::new();
    let (owner, member) = (new_account(), new_account());
    let o = Device::new(&server, owner, "dev_o").await;
    o.genesis().await;
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(owner, Role::Owner), (member, Role::Editor)]);
    team_pass(&o, team).await;
    o.service.create_team_keys(team).await.unwrap();
    let m = Device::new(&server, member, "dev_m").await;
    let r = m.genesis().await;
    team_pass(&m, team).await;
    team_pass(&o, team).await;
    o.service
        .confirm_member(team, member, ShownAs::default())
        .await
        .unwrap();
    let d = Device::new(&server, member, "dev_d").await;
    d.pull().await;
    team_pass(&d, team).await;

    d.service.recover(r).await.unwrap();
    d.server_approves().await;
    d.service.resume_rotation(v(2)).await.unwrap();
    team_pass(&o, team).await;
    o.service.rotate_team(team, Vec::new()).await.unwrap();
    team_pass(&d, team).await;
    d.service.resume_rotation(v(2)).await.unwrap();

    assert!(stored_in_team(&server, team, "key.version", &version_id(team, 2)));
    assert!(!stored_in_team(&server, team, "key.version", &version_id(team, 3)));
    assert!(d.get(flow(2)).await.is_none());
}

// C is kept by A's removal and reads the team due before A's step ran. It is not the account's only device, so A may
// hold marks C knows nothing of, and C leaves the rotation to A.
#[tokio::test]
async fn a_kept_device_leaves_the_rotation_to_the_one_that_ran_the_review() {
    let s = stage().await;
    s.removal_marking_the_member().await;
    s.server.set_rotation_due(s.team, true);

    s.c.pull().await;
    for _ in 0..2 {
        team_pass(&s.c, s.team).await;
    }
    let left = !stored_in_team(&s.server, s.team, "key.version", &version_id(s.team, 2));
    refilling(&s.a, s.team, false).await;
    team_pass(&s.a, s.team).await;
    s.a.service.resume_rotation(v(2)).await.unwrap();

    assert_eq!(s.c.av().await, 2);
    assert!(left);
    assert!(stored_in_team(&s.server, s.team, "key.version", &version_id(s.team, 2)));
    assert!(!wrapped_to(&s.server, s.team, 2, s.member));
}

// D recovered on an earlier build, whose flow ended without rotating T, then approved E. D still knows it rotated the
// account, and E, which D approved, leaves T to it.
#[tokio::test]
async fn a_recovered_device_whose_flow_ended_rotates_the_team_after_it_approved_another() {
    let server = FakeServer::new();
    let account = new_account();
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    let team = owned_team(&a).await;
    let d = Device::new(&server, account, "dev_d").await;
    d.pull().await;
    d.service.recover(r).await.unwrap();
    d.server_approves().await;
    let mut txn = d.txn().await;
    txn.delete(&flow(2)).await.unwrap();
    txn.commit().await.unwrap();
    let e = Device::new(&server, account, "dev_e").await;
    approve(&e, &d).await;
    server.set_rotation_due(team, true);

    for _ in 0..2 {
        team_pass(&e, team).await;
    }
    let left = !stored_in_team(&server, team, "key.version", &version_id(team, 2));
    for _ in 0..2 {
        team_pass(&d, team).await;
        team_pass(&e, team).await;
    }

    assert!(left);
    assert!(stored_in_team(&server, team, "key.version", &version_id(team, 2)));
    assert!(!stored_in_team(&server, team, "key.version", &version_id(team, 3)));
}

// A server that hides A's certificate from C makes C look like the account's only device. C still leaves the rotation
// to A, whose review marked M.
#[tokio::test]
async fn a_kept_device_shown_no_other_device_still_leaves_the_rotation_to_the_review() {
    let s = stage().await;
    s.removal_marking_the_member().await;
    s.server.set_rotation_due(s.team, true);

    s.c.pull().await;
    let id = KeyRecordId::Device {
        account: s.a.account,
        key_device: key_device(&s.a).await,
        av: v(2),
    };
    let row = RowKey::KeyObject(
        ScopeName::Personal,
        KindName::parse("key.device").unwrap(),
        id.to_wire(),
    );
    assert!(s.c.get(row.clone()).await.is_some());
    let mut txn = s.c.txn().await;
    txn.delete(&row).await.unwrap();
    txn.commit().await.unwrap();
    for _ in 0..2 {
        team_pass(&s.c, s.team).await;
    }

    assert_eq!(s.c.av().await, 2);
    assert!(!stored_in_team(
        &s.server,
        s.team,
        "key.version",
        &version_id(s.team, 2)
    ));
}

// The engine's end of a pass: what the device has to say of its teams goes up.
async fn sends_reports(device: &Device) {
    for action in device.service.stop_actions().await.unwrap() {
        let proof = device.proof().await;
        match action {
            StopAction::Report { team, version } => device.wire.report_stopped(team, version, proof).await.unwrap(),
            StopAction::Withdraw { team } => device.wire.withdraw_stopped(team, proof).await.unwrap(),
        }
        device.service.stop_action_sent(action).await.unwrap();
    }
}

fn reports(server: &FakeServer, team: TeamId) -> Vec<(AccountId, u32)> {
    let reports = server.stop_reports(team);
    reports
        .iter()
        .map(|report| (report.account, report.version.get()))
        .collect()
}

// A is one person's computer and O another owner's. T's key is wrapped to the person's keys at `av` 1, their account
// moved on, and D, approved after that, has only the newer keys.
struct Approved {
    server: Arc<FakeServer>,
    member: AccountId,
    team: TeamId,
    a: Device,
    d: Device,
    o: Device,
    r: SecretString,
}

async fn approved_after_a_rotation() -> Approved {
    let server = FakeServer::new();
    let (account, other, member) = (new_account(), new_account(), new_account());
    let team = TeamId(random_uuid().unwrap());
    let roster = [(account, Role::Owner), (other, Role::Admin), (member, Role::Member)];
    server.add_team(team, &roster);
    let a = Device::new(&server, account, "dev_a").await;
    let r = a.genesis().await;
    team_pass(&a, team).await;
    a.service.create_team_keys(team).await.unwrap();
    let o = Device::new(&server, other, "dev_o").await;
    o.genesis().await;
    let m = Device::new(&server, member, "dev_m").await;
    m.genesis().await;
    for device in [&o, &m, &a] {
        team_pass(device, team).await;
    }
    a.service.confirm_member(team, other, ShownAs::default()).await.unwrap();
    a.service
        .confirm_member(team, member, ShownAs::default())
        .await
        .unwrap();
    team_pass(&o, team).await;
    refilling(&a, team, true).await;
    rotate_keeping_only_self(&a, &r).await;
    let d = Device::new(&server, account, "dev_d").await;
    approve(&d, &a).await;
    server.set_rotation_due(team, true);
    Approved {
        server,
        member,
        team,
        a,
        d,
        o,
        r,
    }
}

// D did not rotate the account, so it leaves the team to A and says nothing.
#[tokio::test]
async fn an_approved_device_that_cannot_open_the_team_key_reports_nothing() {
    let s = approved_after_a_rotation().await;
    for _ in 0..2 {
        team_pass(&s.d, s.team).await;
        sends_reports(&s.d).await;
        team_pass(&s.o, s.team).await;
    }

    assert_eq!(reports(&s.server, s.team), []);
    assert!(!stored_in_team(
        &s.server,
        s.team,
        "key.version",
        &version_id(s.team, 2)
    ));
}

// D then removes A and marks M in the review. It cannot open the team's version, so it asks. O's app rotates the team at
// its next sync and still keeps M; D, which can open that version, takes its report back and rotates without M.
#[tokio::test]
async fn a_device_that_cannot_open_the_team_key_asks_once_and_then_leaves_out_the_member_it_marked() {
    let s = approved_after_a_rotation().await;
    team_pass(&s.d, s.team).await;
    s.server.set_step_up(&s.d.row, true);
    s.d.service.remove_device_row(s.a.row.clone()).await.unwrap();
    let review =
        s.d.service
            .begin_removal(s.r.clone(), vec![key_device(&s.a).await])
            .await
            .unwrap();
    let marked: Vec<ReviewedMember> = review
        .members
        .iter()
        .filter(|reviewed| reviewed.team == s.team && reviewed.account == s.member)
        .cloned()
        .collect();
    assert_eq!(marked.len(), 1);
    refilling(&s.d, s.team, true).await;
    s.d.service
        .finish_removal(review.review, Vec::new(), marked)
        .await
        .unwrap();
    s.server.set_rotation_due(s.team, true);
    let pushed = s.d.wire.pushed.lock().unwrap().len();
    sends_reports(&s.d).await;
    let before_its_step = reports(&s.server, s.team);
    refilling(&s.d, s.team, false).await;
    for _ in 0..2 {
        team_pass(&s.d, s.team).await;
        s.d.service.resume_rotation(v(3)).await.unwrap();
        sends_reports(&s.d).await;
    }
    let asked = reports(&s.server, s.team);
    let shown = s.d.service.team_keys(s.team).await.unwrap().stopped.len();
    // The step first copies this device's own new certificate into the team, which rotates nothing.
    let rotations = s.d.wire.pushed.lock().unwrap()[pushed..]
        .iter()
        .filter(|push| push.iter().any(|change| change.kind.as_str() != "key.member"))
        .count();

    team_pass(&s.o, s.team).await;
    let kept_by_o = wrapped_to(&s.server, s.team, 2, s.member);
    team_pass(&s.d, s.team).await;
    sends_reports(&s.d).await;
    let taken_back = reports(&s.server, s.team);
    s.d.service.resume_rotation(v(3)).await.unwrap();

    assert_eq!(before_its_step, [], "the answer ends the step only once it ran");
    assert_eq!(asked, [(s.d.account, 1)]);
    assert_eq!(shown, 0, "the person has nothing to do about their own report");
    assert_eq!(rotations, 0, "no rotation it cannot make is tried");
    assert!(kept_by_o);
    assert_eq!(taken_back, []);
    assert!(stored_in_team(&s.server, s.team, "key.version", &version_id(s.team, 3)));
    assert!(!wrapped_to(&s.server, s.team, 3, s.member));
    assert!(s.d.get(flow(3)).await.is_none());
}
