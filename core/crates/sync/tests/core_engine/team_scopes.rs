// Several scopes of one team (0152): each is a team of its own to the engine, with its own key, roster and library, and
// keeps the owning team and the name the server gives it.

use tablepro_keys::encoding::{TeamId, Version, random_uuid};
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{ShownAs, TeamFlows};
use tablepro_sync::api::scopes::{LibraryState, Role};
use tablepro_sync::api::state::TeamScopeRow;
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::ScopeOwner;

use super::device::Device;
use super::harness::new_account;
use super::newer_suite::owner_with_team;
use super::team_library_sealed::{FIRST, SECOND, joined, publish, query, sql};

fn row(scope: TeamId, team: Option<TeamId>, name: Option<&str>) -> TeamScopeRow {
    TeamScopeRow {
        scope: ScopeName::Team(scope),
        team,
        name: name.map(str::to_owned),
    }
}

fn in_order(mut rows: Vec<TeamScopeRow>) -> Vec<TeamScopeRow> {
    rows.sort_by_key(|row| row.scope);
    rows
}

async fn scopes(device: &Device) -> Vec<TeamScopeRow> {
    in_order(device.sync.team_scopes().await.unwrap())
}

#[tokio::test]
async fn a_scope_keeps_its_name_until_the_server_says_otherwise_and_its_team_for_good() {
    let server = FakeServer::new();
    let (account, team, mac) = owner_with_team(&server).await;
    let first = row(team, None, None);
    assert_eq!(scopes(&mac).await, vec![first.clone()]);
    let second = TeamId(random_uuid().unwrap());
    server.add_team(second, &[(account, Role::Owner)]);
    server.set_scope_owner(second, Some(team), Some("Finance"));
    mac.pass().await;

    let mac = mac.restarted().await;
    let listed = |name| in_order(vec![first.clone(), row(second, Some(team), name)]);
    assert_eq!(scopes(&mac).await, listed(Some("Finance")));

    server.set_scope_owner(second, Some(team), Some("Payroll"));
    mac.pass().await;
    assert_eq!(scopes(&mac).await, listed(Some("Payroll")));
    server.set_scope_owner(second, None, None);
    mac.pass().await;
    assert_eq!(scopes(&mac).await, listed(None));
    server.set_scope_owner(second, Some(second), None);
    mac.pass().await;
    assert_eq!(scopes(&mac).await, listed(None));
    server.set_listed(second, false);
    server.set_listed(team, false);
    mac.pass().await;
    assert_eq!(scopes(&mac).await, [row(second, Some(team), None)]);
}

// The second scope's owner is a member of the first, so nothing of one may stand in for the other.
#[tokio::test]
async fn two_scopes_of_one_team_keep_their_keys_people_and_items_apart() {
    let server = FakeServer::new();
    server.set_sealed_library(true);
    let (ana, bo) = (new_account(), new_account());
    let (first, second) = (TeamId(random_uuid().unwrap()), TeamId(random_uuid().unwrap()));
    server.add_team(first, &[(ana, Role::Owner), (bo, Role::Editor)]);
    server.add_team(second, &[(bo, Role::Owner), (ana, Role::Editor)]);
    server.set_scope_owner(second, Some(first), Some("Finance"));
    for team in [first, second] {
        server.set_library(team, Some(LibraryState::Sealed));
    }
    let dir = tempfile::tempdir().unwrap();
    let ana_mac = joined(&server, ana, "dev_ana", dir.path()).await;
    let bo_mac = joined(&server, bo, "dev_bo", dir.path()).await;
    ana_mac.keys.create_team_keys(first).await.unwrap();
    bo_mac.keys.create_team_keys(second).await.unwrap();
    for device in [&ana_mac, &bo_mac] {
        device.pass().await;
    }
    ana_mac
        .keys
        .confirm_member(first, bo, ShownAs::default())
        .await
        .unwrap();
    bo_mac
        .keys
        .confirm_member(second, ana, ShownAs::default())
        .await
        .unwrap();
    for device in [&ana_mac, &bo_mac] {
        device.pass().await;
    }

    publish(&ana_mac, first, vec![query(FIRST, "Users", "select 1")]).await;
    publish(&bo_mac, second, vec![query(SECOND, "Pay", "select 2")]).await;
    ana_mac.pass().await;
    bo_mac.pass().await;
    server.set_role(second, ana, None);
    for device in [&bo_mac, &ana_mac] {
        device.pass().await;
    }

    for device in [&ana_mac, &bo_mac] {
        let keys = device.keys.team_keys(first).await.unwrap();
        assert_eq!((keys.version, keys.holder), (Some(Version::FIRST), true));
        assert_eq!(sql(device, first, FIRST).as_deref(), Some("select 1"));
        assert_eq!(sql(device, first, SECOND), None);
    }
    let keys = bo_mac.keys.team_keys(second).await.unwrap();
    assert_eq!((keys.version, keys.holder), (Version::new(2).ok(), true));
    assert_eq!(sql(&bo_mac, second, SECOND).as_deref(), Some("select 2"));
    assert_eq!(sql(&bo_mac, second, FIRST), None);
    let query_id = super::team_library_sealed::id;
    assert!(
        server
            .stored(ScopeOwner::Team(first), "library_query", &query_id(SECOND))
            .is_none()
    );
    assert!(
        server
            .stored(ScopeOwner::Team(second), "library_query", &query_id(FIRST))
            .is_none()
    );
}
