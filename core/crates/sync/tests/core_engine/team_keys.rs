// A team's keys before and after the device first reads the team: a team the web portal made after the device's last
// pass is one it has no roster of yet, so it cannot tell whether the team has a key, and no team key action runs before
// a pass reads it (0051, `members`).

use tablepro_keys::encoding::{TeamId, Version, random_uuid};
use tablepro_sync::api::key_flows::TeamFlows;
use tablepro_sync::api::scopes::Role;
use tablepro_sync_testing::FakeServer;

use super::device::Device;
use super::harness::new_account;

// E2E O5: the owner made the team on the web portal and pressed Create Team Keys at once, before a pass read the team.
// The keys say the team is not read yet, so the apps offer no Create, and the create itself says why it waits.
#[tokio::test]
async fn an_owner_creates_a_new_team_s_keys_once_a_pass_read_the_team() {
    let server = FakeServer::new();
    let account = new_account();
    let mac = Device::new(&server, account, "dev_mac").await;
    mac.genesis().await;
    mac.pass().await;
    let team = TeamId(random_uuid().unwrap());
    server.add_team(team, &[(account, Role::Owner)]);

    let unread = mac.keys.team_keys(team).await.unwrap();
    let early = mac.keys.create_team_keys(team).await;
    mac.pass().await;
    let read = mac.keys.team_keys(team).await.unwrap();
    let created = mac.keys.create_team_keys(team).await;
    let after = mac.keys.team_keys(team).await.unwrap();

    assert!(!unread.roster_known, "{unread:?}");
    assert_eq!(early.map_err(|error| error.code()), Err("sync.team_not_read"));
    assert_eq!((read.roster_known, read.version), (true, None), "{read:?}");
    assert!(created.is_ok(), "{created:?}");
    assert_eq!((after.version, after.holder), (Some(Version::FIRST), true), "{after:?}");
}
