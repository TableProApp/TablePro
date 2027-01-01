// Who confirms whom: the teams a reset would leave with no one to confirm this account again (0106), and the person
// whose words didn't match (0056, Pins).

use tablepro_keys::encoding::AccountId;
use tablepro_sync::api::key_flows::{AccountFlows, MemberKeyStatus, ResetFlows, ScannedCode, ShownAs, TeamFlows};
use tablepro_sync::api::scopes::Role;

use super::flows::{Team, created, team_pass};
use super::harness::{code_of_no_one, new_account};

#[tokio::test]
async fn a_team_whose_only_owner_or_admin_is_this_account_is_listed_while_another_member_holds_the_key() {
    let editor = new_account();
    let t = created(&[(editor, Role::Editor)]).await;
    let me = t.owner.account;

    let before_any_holder = t.owner.service.teams_only_this_account_confirms().await.unwrap();
    t.confirmed(editor, "editor-row").await;
    team_pass(&t.owner, t.team).await;
    let with_a_holder = t.owner.service.teams_only_this_account_confirms().await.unwrap();
    let keys = t.owner.service.team_keys(t.team).await.unwrap();
    t.server.set_role(t.team, editor, Some(Role::Admin));
    team_pass(&t.owner, t.team).await;
    let with_another_admin = t.owner.service.teams_only_this_account_confirms().await.unwrap();

    assert!(before_any_holder.is_empty());
    assert_eq!(with_a_holder, [t.team]);
    assert!(keys.sole_confirmer(me));
    assert!(!keys.sole_confirmer(editor));
    assert!(with_another_admin.is_empty());
}

async fn status(t: &Team, account: AccountId) -> MemberKeyStatus {
    let keys = t.owner.service.team_keys(t.team).await.unwrap();
    keys.members
        .iter()
        .find(|member| member.account == account)
        .unwrap()
        .status
}

#[tokio::test]
async fn a_person_whose_words_differed_is_not_confirmed_until_a_later_comparison_matches() {
    let editor = new_account();
    let t = created(&[(editor, Role::Editor)]).await;
    t.joined(editor, "editor-row").await;
    team_pass(&t.owner, t.team).await;
    let owner = &t.owner.service;
    let shown = owner.fingerprint(editor).await.unwrap();
    let before = status(&t, editor).await;

    owner.account_words_differ(editor, shown.ik).await.unwrap();
    team_pass(&t.owner, t.team).await;
    let differed = status(&t, editor).await;
    let refused = owner.confirm_member(t.team, editor, ShownAs::default()).await;
    owner
        .words_compared(editor, shown.ik, ShownAs::default())
        .await
        .unwrap();
    let matched = status(&t, editor).await;
    let scanned = owner
        .compare_qr(editor, code_of_no_one(), ShownAs::default())
        .await
        .unwrap();
    let after_the_scan = status(&t, editor).await;
    owner
        .words_compared(editor, shown.ik, ShownAs::default())
        .await
        .unwrap();
    owner.confirm_member(t.team, editor, ShownAs::default()).await.unwrap();

    assert_eq!(before, MemberKeyStatus::AwaitingConfirmation);
    assert_eq!(differed, MemberKeyStatus::WordsDiffer);
    assert_eq!(refused.unwrap_err().code(), "sync.not_allowed");
    assert_eq!(matched, MemberKeyStatus::AwaitingConfirmation);
    assert_eq!(scanned, ScannedCode::Differs);
    assert_eq!(after_the_scan, MemberKeyStatus::WordsDiffer);
    assert_eq!(status(&t, editor).await, MemberKeyStatus::Holder);
}
