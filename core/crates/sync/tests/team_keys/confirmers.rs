// The teams a reset would leave with no one to confirm this account again (0106): it is their only owner or admin,
// and another member holds the current key.

use tablepro_sync::api::key_flows::{ResetFlows, TeamFlows};
use tablepro_sync::api::scopes::Role;

use super::flows::{created, team_pass};
use super::harness::new_account;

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
