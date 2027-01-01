// Three accounts and a team whose library an app from before encryption wrote: Ana owns it, Ben and Chi edit it. Each
// has the current app and keys of their own; Ana made the team's key and confirmed Ben, and Chi waits.

use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_sync::api::key_flows::{ShownAs, TeamFlows};
use tablepro_sync::api::team_encryption::TeamConversion;
use tablepro_sync::api::team_library::TeamLibraryControl;

use crate::computer::Computer;
use crate::library::Library;
use crate::old_app::OldApp;
use crate::stack::{MemberChange, change_member, kill_server, team_of};
use crate::team::{at_risk, keys, settle, version};
use crate::way_in::{Stack, User};

pub struct Rehearsal {
    pub stack: Stack,
    pub team: TeamId,
    pub library: Library,
    pub ana: Computer,
    pub ben: Computer,
    pub chi: Computer,
    // On another computer of Chi's.
    pub old_app: OldApp,
}

impl Rehearsal {
    pub async fn started(library: Library) -> Self {
        let stack = Stack::from_env();
        // The server counts 20 sign-in emails an hour of one address, in its memory, and one test takes most of them.
        kill_server().await.start().await;
        let [ana, ben, chi] = ["ana", "ben", "chi"].map(|name| User::new(&stack, name));
        let mut ana = Computer::signed_in(&stack, &ana, "Ana").await;
        let mut ben = Computer::signed_in(&stack, &ben, "Ben").await;
        let mut chi = Computer::signed_in(&stack, &chi, "Chi").await;
        let team = team_of(&ana.user, &[&ben.user, &chi.user]).await;
        let old_app = OldApp::signed_in(&stack, &chi.user).await;
        old_app.publishes(team, &library).await;

        ana.open().await;
        ben.open().await;
        chi.open().await;
        for computer in [&ana, &ben, &chi] {
            computer.set_up_keys().await;
        }
        ana.keys().create_team_keys(team).await.expect("the team's key");
        let started = Self {
            stack,
            team,
            library,
            ana,
            ben,
            chi,
            old_app,
        };
        started.confirm(&started.ben).await;
        started
    }

    pub async fn confirm(&self, member: &Computer) {
        self.confirm_on(&self.ana, member).await;
    }

    // `owner` is one of Ana's computers.
    pub async fn confirm_on(&self, owner: &Computer, member: &Computer) {
        member.pass().await;
        owner.pass().await;
        owner
            .keys()
            .confirm_member(self.team, member.account_id(), ShownAs::default())
            .await
            .expect("the member confirmed");
        settle(&[owner, member]).await;
        assert!(keys(member, self.team).await.holder);
    }

    // Everyone at risk named back, as the sheet does once Ana chose Turn On Anyway.
    pub async fn turn_on(&self) -> TeamConversion {
        let people = at_risk(&self.ana, self.team).await;
        self.turn_on_naming(people).await
    }

    pub async fn turn_on_naming(&self, people: Vec<AccountId>) -> TeamConversion {
        self.ana
            .stepping_up(async || self.ana.sync().turn_on_team_encryption(self.team, people.clone()).await)
            .await
            .expect("the start")
    }

    // In the portal, where Ana is signed in. Ana's app then changes the team's key without being asked.
    pub async fn remove_chi(&self) {
        change_member(&self.ana.browser, self.team, &self.chi.user, MemberChange::Removed).await;
    }

    pub async fn version(&self) -> u32 {
        version(&self.ana, self.team).await
    }
}
