// Whatever order people sign, confirm, reset, leave and sync in, each ending a vault's row names has to end it (0163).
// Short random orders with honest people and an honest server, then everyone does what their row says until everybody in
// the vault has a key someone new can check, or a row says that the key is lost.

use std::collections::BTreeMap;
use std::sync::Arc;

use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{
    Acceptance, AccountFlows, ResetFlows, ResetKind, TeamFlows, VaultKey, VaultKeyEnd, VaultKeyWait,
};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{Row, RowKey};
use tablepro_sync_testing::service::FakeServer;

use super::flows::new_team;
use super::harness::{Device, new_account, typed_back};
use super::vaults::{compare, member, pass};

const NAMES: [&str; 5] = ["owner", "creator", "admin", "second", "editor"];
const RESET_WAIT_US: i64 = 7 * 24 * 3600 * 1_000_000;
const ROUNDS: usize = 14;

#[derive(Debug, Clone, Copy)]
enum Step {
    Sync(usize),
    Confirm { by: usize, who: usize },
    Compare { by: usize, who: usize },
    Reset(usize),
    Due,
    Role(usize, Option<Role>),
}

struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % end as u64).unwrap()
    }

    fn step(&mut self) -> Step {
        let (by, who) = (self.below(NAMES.len()), self.below(NAMES.len()));
        match self.below(12) {
            0..=3 => Step::Sync(who),
            4..=6 => Step::Confirm { by, who },
            7 => Step::Compare { by, who },
            8 | 9 => Step::Reset(who),
            10 => Step::Due,
            // The Owner stays the Owner (0160).
            _ if who == 0 => Step::Due,
            _ => Step::Role(who, [None, Some(Role::Editor), Some(Role::Admin)][self.below(3)]),
        }
    }
}

struct World {
    server: Arc<FakeServer>,
    vault: TeamId,
    accounts: Vec<AccountId>,
    devices: Vec<Device>,
    roles: Vec<Option<Role>>,
    rows: usize,
}

impl World {
    // The creator's app made the key. Nobody else's app was open since.
    async fn new() -> Self {
        let server = FakeServer::new();
        let vault = new_team();
        let accounts: Vec<AccountId> = NAMES.iter().map(|_| new_account()).collect();
        let roles = vec![
            Some(Role::Owner),
            Some(Role::Admin),
            Some(Role::Admin),
            Some(Role::Admin),
            Some(Role::Editor),
        ];
        let people: Vec<(AccountId, Role)> = accounts.iter().copied().zip(roles.iter().flatten().copied()).collect();
        server.add_team(vault, &people);
        server.set_vault(vault, new_team(), Some(accounts[1]));
        let mut devices = Vec::new();
        for (account, name) in accounts.iter().zip(NAMES) {
            devices.push(member(&server, *account, name).await);
        }
        let world = Self {
            server,
            vault,
            accounts,
            devices,
            roles,
            rows: 0,
        };
        for who in 0..NAMES.len() {
            world.sync(who).await;
        }
        compare(&world.devices[1], world.accounts[0]).await;
        world.devices[1].service.request_vault_key(vault).await.unwrap();
        world.sync(1).await;
        world
    }

    fn who(&self, account: AccountId) -> usize {
        self.accounts.iter().position(|known| *known == account).unwrap()
    }

    async fn sync(&self, who: usize) {
        if self.roles[who].is_some() {
            pass(&self.devices[who], self.vault).await.unwrap();
            return;
        }
        let key = RowKey::Scope(ScopeName::Team(self.vault));
        if let Some(Row::Scope(mut row)) = self.devices[who].get(key).await {
            row.role = None;
            self.devices[who].put(vec![Row::Scope(row)]).await;
        }
    }

    fn set_role(&mut self, who: usize, role: Option<Role>) {
        self.server.set_role(self.vault, self.accounts[who], role);
        self.roles[who] = role;
    }

    // A new device starts over with a new recovery key, once the 7 days passed.
    async fn reset(&mut self, who: usize) {
        self.rows += 1;
        let account = self.accounts[who];
        let row = format!("{}-{}", NAMES[who], self.rows);
        let device = Device::new(&self.server, account, &row).await;
        device.pull().await;
        let draft = device.service.begin_reset(ResetKind::StartEmpty).await.unwrap();
        let proposed = device
            .service
            .finish_reset_proposal(draft.draft, typed_back(&draft))
            .await
            .unwrap();
        self.server.advance_clock(RESET_WAIT_US);
        // Its clock is the server's at the start of the app.
        let device = device.restarted();
        device.service.activate_reset(proposed.reset).await.unwrap();
        device.server_approves().await;
        device.pull().await;
        self.devices[who] = device;
    }

    async fn take(&mut self, step: Step) {
        match step {
            Step::Sync(who) => self.sync(who).await,
            // The app offers it for someone in the vault, and says why it fails.
            Step::Confirm { by, who } => {
                if by != who && self.roles[by].is_some() && self.roles[who].is_some() {
                    self.confirm(by, who).await;
                }
            }
            Step::Compare { by, who } => self.compare(by, who).await,
            Step::Reset(who) => self.reset(who).await,
            Step::Due => self.server.set_rotation_due(self.vault, true),
            Step::Role(who, role) => self.set_role(who, role),
        }
    }

    async fn compare(&self, by: usize, who: usize) {
        if by == who || self.settle(by, who, Acceptance::Compared).await {
            return;
        }
        let service = &self.devices[by].service;
        if let Ok(shown) = service.fingerprint(self.accounts[who]).await {
            let _ = service.words_compared(self.accounts[who], shown.ik).await;
        }
    }

    // Takes the new key of someone the app shows an alert on. False when it shows none.
    async fn settle(&self, by: usize, who: usize, how: Acceptance) -> bool {
        let (service, account) = (&self.devices[by].service, self.accounts[who]);
        let Some(change) = service.key_change(account).await.unwrap() else {
            return false;
        };
        service
            .accept_key_change(account, change.offered.ik, how)
            .await
            .unwrap();
        true
    }

    async fn confirm(&self, by: usize, who: usize) {
        self.settle(by, who, Acceptance::WithoutComparing).await;
        let (service, account) = (&self.devices[by].service, self.accounts[who]);
        let _ = service.confirm_member(self.vault, account).await;
    }

    async fn says(&self) -> BTreeMap<usize, VaultKey> {
        let mut says = BTreeMap::new();
        for (who, device) in self.devices.iter().enumerate() {
            if self.roles[who].is_some() {
                let key = device.service.vault_key(self.vault).await.unwrap().unwrap();
                says.insert(who, key);
            }
        }
        says
    }

    // What `who`'s row asks of someone. The rest needs their app open, which each round does. `waited` once that ended
    // nothing.
    async fn follow(&mut self, who: usize, key: &VaultKey, waited: bool) {
        let ends = match key {
            VaultKey::KeysChanged { account } | VaultKey::WordsDiffer { account } => {
                return self.compare(who, self.who(*account)).await;
            }
            VaultKey::NoKey { by } => {
                let by = self.who(*by);
                let _ = self.devices[by].service.request_vault_key(self.vault).await;
                return;
            }
            VaultKey::Starting {
                wait:
                    VaultKeyWait::CompareOwner { owner }
                    | VaultKeyWait::OwnerKeysChanged { owner }
                    | VaultKeyWait::OwnerWordsDiffer { owner },
            } => return self.compare(who, self.who(*owner)).await,
            VaultKey::Refused { ends }
            | VaultKey::Unconfirmed { ends }
            | VaultKey::Held {
                newcomers_wait: Some(ends),
            } => ends.clone(),
            _ => return,
        };
        match ends {
            VaultKeyEnd::SettleAlert { account } => self.compare(who, self.who(account)).await,
            VaultKeyEnd::ConfirmFirst { people } => {
                for account in people {
                    self.confirm(who, self.who(account)).await;
                }
            }
            VaultKeyEnd::Confirm { account, by } | VaultKeyEnd::OwnerSetsUpKeys { owner: account, by } => {
                for by in by {
                    self.confirm(self.who(by), self.who(account)).await;
                }
            }
            VaultKeyEnd::MakeAdmin {
                or_add_back: Some(account),
                ..
            }
            | VaultKeyEnd::HolderSigns {
                or_add_back: Some(account),
                ..
            } if waited => {
                self.set_role(self.who(account), Some(Role::Admin));
            }
            VaultKeyEnd::MakeAdmin { people, .. } => self.set_role(self.who(people[0]), Some(Role::Admin)),
            VaultKeyEnd::AddBack { account } => self.set_role(self.who(account), Some(Role::Admin)),
            VaultKeyEnd::Compare { with } => self.compare(0, self.who(with)).await,
            VaultKeyEnd::Opens { .. } | VaultKeyEnd::HolderSigns { .. } | VaultKeyEnd::KeyLost => {}
        }
    }
}

const DONE: VaultKey = VaultKey::Held { newcomers_wait: None };

// What was left when following the rows ended nothing. None when it did.
async fn stuck(steps: &[Step]) -> Option<String> {
    let mut world = World::new().await;
    for step in steps {
        world.take(*step).await;
    }
    let mut says = BTreeMap::new();
    for round in 0..ROUNDS {
        for who in 0..NAMES.len() {
            world.sync(who).await;
        }
        says = world.says().await;
        if says.values().all(|key| *key == DONE) {
            return None;
        }
        let lost = says.values().any(|key| {
            matches!(
                key,
                VaultKey::Refused {
                    ends: VaultKeyEnd::KeyLost
                } | VaultKey::Unconfirmed {
                    ends: VaultKeyEnd::KeyLost
                }
            )
        });
        if lost {
            let holds: Vec<&str> = says
                .iter()
                .filter(|(_, key)| matches!(key, VaultKey::Held { .. }))
                .map(|(who, _)| NAMES[*who])
                .collect();
            return (!holds.is_empty()).then(|| format!("lost, and {holds:?} have it: {}", world.told(&says)));
        }
        for (who, key) in &says {
            world.follow(*who, key, round >= ROUNDS / 3).await;
        }
    }
    Some(world.told(&says))
}

impl World {
    fn told(&self, says: &BTreeMap<usize, VaultKey>) -> String {
        let mut text = String::new();
        for (who, key) in says {
            text.push_str(&format!("\n    {}: {key:?}", NAMES[*who]));
        }
        for (account, name) in self.accounts.iter().zip(NAMES) {
            text = text.replace(&format!("{account:?}"), name);
        }
        text
    }
}

fn refused(ends: VaultKeyEnd) -> VaultKey {
    VaultKey::Refused { ends }
}

// Both founders were given a key that goes back to neither of them, so neither waits for the other.
#[tokio::test]
async fn a_key_both_founders_refuse_ends_with_a_comparison() {
    let mut world = World::new().await;
    let (owner, creator, admin) = (0, 1, 2);
    world.confirm(creator, admin).await;
    world.sync(admin).await;
    world.reset(creator).await;
    world.sync(creator).await;
    world.server.set_rotation_due(world.vault, true);
    for _ in 0..2 {
        world.sync(admin).await;
    }
    world.confirm(admin, creator).await;
    for who in [owner, creator, admin] {
        world.sync(who).await;
    }

    let says = world.says().await;
    let with = world.accounts[admin];
    assert_eq!(says[&owner], refused(VaultKeyEnd::Compare { with }));
    let opens = VaultKeyEnd::Opens {
        people: vec![world.accounts[owner]],
    };
    assert_eq!(says[&creator], refused(opens.clone()));
    assert_eq!(
        says[&admin],
        VaultKey::Held {
            newcomers_wait: Some(opens)
        }
    );

    world.compare(owner, admin).await;
    for _ in 0..2 {
        for who in [owner, creator, admin] {
            world.sync(who).await;
        }
    }
    let says = world.says().await;
    assert!(
        [owner, creator, admin].iter().all(|who| says[who] == DONE),
        "{}",
        world.told(&says)
    );
}

// A reset leaves a wrap to the old key behind. The row asks for a new one, and not for a founder's app.
#[tokio::test]
async fn whoever_reset_their_keys_is_confirmed_again() {
    let mut world = World::new().await;
    let (creator, admin) = (1, 2);
    world.confirm(creator, admin).await;
    world.sync(admin).await;
    world.reset(admin).await;
    world.sync(admin).await;
    let account = world.accounts[admin];
    let says = world.says().await;
    assert!(
        matches!(&says[&admin], VaultKey::Unconfirmed { ends: VaultKeyEnd::Confirm { account: who, .. } } if *who == account),
        "{}",
        world.told(&says)
    );
}

// The key was changed before their app ever took the one they were given, by someone who couldn't tell they had it.
#[tokio::test]
async fn whoever_a_newer_version_left_out_is_confirmed_again() {
    let (creator, admin, second, editor) = (1, 2, 3, 4);
    let confirm = |by, who| Step::Confirm { by, who };
    let orders: [&[Step]; 3] = [
        &[
            Step::Reset(admin),
            confirm(creator, second),
            Step::Due,
            Step::Sync(second),
            Step::Sync(second),
            confirm(creator, editor),
            Step::Reset(creator),
        ],
        &[
            Step::Due,
            Step::Sync(0),
            confirm(creator, editor),
            Step::Role(creator, Some(Role::Editor)),
            confirm(0, creator),
            Step::Reset(creator),
        ],
        &[
            confirm(second, editor),
            Step::Reset(0),
            Step::Reset(second),
            confirm(creator, editor),
            Step::Sync(0),
            Step::Sync(second),
            Step::Reset(creator),
            Step::Sync(admin),
            Step::Sync(editor),
        ],
    ];
    for steps in orders {
        assert_eq!(stuck(steps).await, None, "{steps:?}");
    }
}

// Nobody has a key both founders left behind.
#[tokio::test]
async fn a_key_only_founders_who_reset_had_is_lost() {
    let mut world = World::new().await;
    world.reset(0).await;
    world.reset(1).await;
    for who in [0, 1] {
        world.sync(who).await;
    }
    let says = world.says().await;
    assert_eq!(
        says[&1],
        VaultKey::Unconfirmed {
            ends: VaultKeyEnd::KeyLost
        },
        "{}",
        world.told(&says)
    );
}

#[tokio::test]
async fn every_ending_a_row_names_ends_it_in_any_order() {
    let orders: u64 = std::env::var("ORDERS").map_or(200, |text| text.parse().unwrap());
    let mut failed = Vec::new();
    for seed in 1..=orders {
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let steps: Vec<Step> = (0..2 + random.below(9)).map(|_| random.step()).collect();
        if let Some(left) = stuck(&steps).await {
            failed.push((steps, left));
        }
    }
    failed.sort_by_key(|(steps, _)| steps.len());
    let count = failed.len();
    let shortest: Vec<String> = failed
        .into_iter()
        .take(6)
        .map(|(steps, left)| format!("{steps:?}{left}"))
        .collect();
    assert!(
        shortest.is_empty(),
        "{count} of {orders} stuck:\n{}",
        shortest.join("\n")
    );
}
