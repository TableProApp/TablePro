// Whatever order people sign, confirm, reset, leave and sync in, each ending a vault's row names has to end it (0163).
// Short random orders with honest people and an honest server, then everyone does what their row says until everybody in
// the vault has a key someone new can check, or a row says that the key is lost. A server that lies isn't in here: the
// unit tests of the book and the vault are for that one.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use secrecy::SecretString;
use tablepro_keys::body::{KeyBody, KeyObject};
use tablepro_keys::encoding::{AccountId, KeyPurpose, TeamId, Version};
use tablepro_keys::keys::Ed25519Public;
use tablepro_keys::record_id::KeyRecordId;
use tablepro_keys::scope_key::Start;
use tablepro_keys::trust::PinHow;
use tablepro_keys::wrap::Recipient;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::key_flows::{
    Acceptance, AccountFlows, DeviceFlows, KeyState, ResetFlows, ResetKind, StopAction, StopFlows, TeamFlows, VaultKey,
    VaultKeyElse, VaultKeyEnd, VaultKeyWait,
};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{KeyVersionRow, KeyVersionState, PendingFlow, Row, RowKey, RowRange, Table};
use tablepro_sync::api::transport::{RejectedCode, ServiceTransport};
use tablepro_sync_testing::service::{FakeServer, ScopeOwner};

use super::flows::new_team;
use super::harness::{Device, new_account, stored_certificate, typed_back};
use super::vaults::{member_with_recovery, mina, pass, read_epoch, removes_a_device};

const NAMES: [&str; 5] = ["owner", "creator", "admin", "second", "editor"];
const OWNER: usize = 0;
const CREATOR: usize = 1;
const HOUR_US: i64 = 3600 * 1_000_000;
const RESET_WAIT_US: i64 = 7 * 24 * HOUR_US;
const ROUNDS: usize = 16;

#[derive(Debug, Clone, Copy)]
enum Step {
    // On all their computers.
    Sync(usize),
    SyncOne(usize, usize),
    Confirm { by: usize, who: usize },
    Compare { by: usize, who: usize },
    Differ { by: usize, who: usize },
    Reset(usize),
    // A new recovery key, which the old one vouches for.
    Replace(usize),
    // Set up with the recovery key, the old computer gone.
    NewComputer(usize),
    SecondComputer(usize),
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
        match self.below(17) {
            0..=4 => Step::SyncOne(who, self.below(2)),
            5..=7 => Step::Confirm { by, who },
            8 => Step::Compare { by, who },
            9 => Step::Differ { by, who },
            10 | 11 => Step::Reset(who),
            12 => Step::Replace(who),
            13 => Step::NewComputer(who),
            14 => Step::SecondComputer(who),
            15 => Step::Due,
            // The Owner stays the Owner (0160).
            _ if who == OWNER => Step::Due,
            _ => Step::Role(who, [None, Some(Role::Editor), Some(Role::Admin)][self.below(3)]),
        }
    }
}

struct Computer {
    device: Device,
    // The people as its last sync read them.
    roles: Vec<Option<Role>>,
    held: Option<KeyVersionRow>,
}

struct Person {
    account: AccountId,
    role: Option<Role>,
    recovery: SecretString,
    // The one they use last.
    computers: Vec<Computer>,
    // The identity keys that vouch for each other up to the one they have now.
    keys: Vec<Ed25519Public>,
    // The newest version when they were taken out: they may keep that one, and a newer one needs a new confirmation.
    left: Option<Version>,
}

struct World {
    server: Arc<FakeServer>,
    vault: TeamId,
    people: Vec<Person>,
    // Whom someone who had the key confirmed, or the vault's first key was made for, and wasn't taken out since.
    confirmed: BTreeSet<[u8; 32]>,
    // Everyone who ever was in `confirmed`, so may have signed a version.
    ever: BTreeSet<[u8; 32]>,
    // The computer that synced last, while nobody changed anything on the server since.
    current: Option<(usize, usize)>,
    rows: usize,
    // What came of each confirmation, for a failure's text.
    last: Vec<String>,
    broken: Vec<String>,
}

// The rest of the engine's pass: the rotations its account's new keys still owe, and the reports of a vault it can't open.
async fn flows(device: &Device) {
    let pending = device
        .txn()
        .await
        .scan(&RowRange::Table(Table::KeyPending))
        .await
        .unwrap();
    for row in pending {
        if let Row::KeyPending(row) = row
            && let PendingFlow::AccountRotation { av } | PendingFlow::OwedTeamSteps { av } = row.flow
        {
            // One that fails waits for the next pass.
            let _ = device.service.resume_rotation(av).await;
        }
    }
    for action in device.service.stop_actions().await.unwrap() {
        let key = device.proof().await;
        match action {
            StopAction::Report { team, version } => device.transport.report_stopped(team, version, key).await.unwrap(),
            StopAction::Withdraw { team } => device.transport.withdraw_stopped(team, key).await.unwrap(),
        }
        device.service.stop_action_sent(action).await.unwrap();
    }
}

struct Signed {
    by: AccountId,
    av: Version,
    start: Start,
}

impl World {
    // The creator's app made the key. Nobody else's app was open since. Unless they all `met` before, only the Owner's
    // was open at all.
    async fn new(met: bool) -> Self {
        let server = FakeServer::new();
        let vault = new_team();
        let roles = [Role::Owner, Role::Admin, Role::Admin, Role::Admin, Role::Editor];
        let accounts: Vec<AccountId> = NAMES.iter().map(|_| new_account()).collect();
        let members: Vec<(AccountId, Role)> = accounts.iter().copied().zip(roles).collect();
        server.add_team(vault, &members);
        server.check_recipients();
        server.set_vault(vault, new_team(), Some(accounts[CREATOR]));
        let mut people = Vec::new();
        for ((account, role), name) in members.into_iter().zip(NAMES) {
            let (device, recovery) = member_with_recovery(&server, account, name).await;
            let keys = vec![device.pin(account).await.unwrap().ik];
            people.push(Person {
                account,
                role: Some(role),
                recovery,
                computers: vec![Computer::new(device)],
                keys,
                left: None,
            });
        }
        let mut world = Self {
            server,
            vault,
            people,
            confirmed: BTreeSet::new(),
            ever: BTreeSet::new(),
            current: None,
            rows: 0,
            last: Vec::new(),
            broken: Vec::new(),
        };
        for who in 0..if met { NAMES.len() } else { CREATOR + 1 } {
            world.sync(who).await;
        }
        world.compare(CREATOR, OWNER).await;
        for who in [OWNER, CREATOR] {
            world.counts(world.people[who].keys[0]);
        }
        let creator = &world.people[CREATOR].computers[0].device;
        creator.service.request_vault_key(vault, Some(mina())).await.unwrap();
        world.sync(CREATOR).await;
        world
    }

    // Someone may confirm a key its person replaced since. It vouches for the ones after it.
    fn counts(&mut self, ik: Ed25519Public) {
        self.confirmed.insert(ik.0);
        self.ever.insert(ik.0);
        for person in &self.people {
            let later = person.keys.iter().skip_while(|key| **key != ik);
            self.ever.extend(later.map(|key| key.0));
        }
    }

    fn has_second_certificate(&self, who: usize) -> bool {
        let id = KeyRecordId::Member {
            account: self.people[who].account,
            av: Version::new(2).unwrap(),
        };
        let owner = ScopeOwner::Team(self.vault);
        self.server.stored(owner, "key.member", &id.to_wire()).is_some()
    }

    fn who(&self, account: AccountId) -> usize {
        self.people.iter().position(|person| person.account == account).unwrap()
    }

    fn device(&self, who: usize) -> &Device {
        &self.people[who].computers.last().unwrap().device
    }

    async fn sync(&mut self, who: usize) {
        for computer in 0..self.people[who].computers.len() {
            self.sync_one(who, computer).await;
        }
    }

    async fn sync_one(&mut self, who: usize, computer: usize) {
        let roles: Vec<Option<Role>> = self.people.iter().map(|person| person.role).collect();
        let (vault, inside) = (self.vault, self.people[who].role.is_some());
        let used = &mut self.people[who].computers[computer];
        if inside {
            match pass(&used.device, vault).await {
                // The app tries again later: here it's opened again an hour from now.
                Err(SyncError::Rejected {
                    code: RejectedCode::BadStatement,
                }) => {
                    self.server.advance_clock(HOUR_US);
                    used.device = used.device.restarted();
                }
                other => other.unwrap(),
            }
            flows(&used.device).await;
        } else if let Some(Row::Scope(mut row)) = used.device.get(RowKey::Scope(ScopeName::Team(vault))).await {
            row.role = None;
            used.device.put(vec![Row::Scope(row)]).await;
        }
        used.roles = roles;
        self.current = Some((who, computer));
        self.check().await;
    }

    fn set_role(&mut self, who: usize, role: Option<Role>) {
        if role.is_none() && self.people[who].role.is_some() {
            let newest = self.on_server().0.keys().last().copied();
            let person = &mut self.people[who];
            if person.keys.iter().any(|key| self.confirmed.contains(&key.0)) {
                person.left = newest;
            }
            for key in &person.keys {
                self.confirmed.remove(&key.0);
            }
        }
        self.server.set_role(self.vault, self.people[who].account, role);
        self.people[who].role = role;
        self.current = None;
    }

    async fn new_device(&mut self, who: usize) -> Device {
        self.rows += 1;
        let row = format!("{}-{}", NAMES[who], self.rows);
        let device = Device::new(&self.server, self.people[who].account, &row).await;
        device.pull().await;
        device
    }

    // A new device starts over with a new recovery key, once the 7 days passed.
    async fn reset(&mut self, who: usize) {
        let device = self.new_device(who).await;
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
        read_epoch(&device).await;
        let person = &mut self.people[who];
        person.keys = vec![device.pin(person.account).await.unwrap().ik];
        person.left = None;
        person.recovery = draft.text;
        person.computers = vec![Computer::new(device)];
        self.current = None;
    }

    // Every other computer of theirs is signed out.
    async fn replace(&mut self, who: usize) {
        let person = &mut self.people[who];
        let used = person.computers.pop().unwrap();
        let service = &used.device.service;
        used.device.pull().await;
        let draft = service.begin_replace(person.recovery.clone()).await.unwrap();
        service
            .finish_replace(draft.recovery.draft, typed_back(&draft.recovery), Vec::new())
            .await
            .unwrap();
        used.device.pull().await;
        let ik = used.device.pin(person.account).await.unwrap().ik;
        if person.keys.iter().any(|key| self.ever.contains(&key.0)) {
            self.ever.insert(ik.0);
        }
        person.keys.push(ik);
        person.recovery = draft.recovery.text;
        person.computers = vec![used];
        self.current = None;
    }

    async fn new_computer(&mut self, who: usize) {
        let device = self.new_device(who).await;
        let recovery = self.people[who].recovery.clone();
        device.service.recover(recovery).await.unwrap();
        device.server_approves().await;
        let KeyState::Approved { av, .. } = device.key_state().await else {
            unreachable!("not approved");
        };
        let next = Version::new(av.get() + 1).unwrap();
        device.service.resume_rotation(next).await.unwrap();
        device.pull().await;
        read_epoch(&device).await;
        self.people[who].computers = vec![Computer::new(device)];
        self.current = None;
    }

    // An approval also hands on the vault keys the approver has, which nobody checks again (0056). This one hands on none,
    // so what the new computer takes it checked itself.
    async fn second_computer(&mut self, who: usize) {
        let device = self.new_device(who).await;
        device.approved_by(self.device(who)).await;
        read_epoch(&device).await;
        self.people[who].computers.push(Computer::new(device));
        self.current = None;
    }

    async fn take(&mut self, step: Step) {
        match step {
            Step::Sync(who) => self.sync(who).await,
            Step::SyncOne(who, computer) => {
                self.sync_one(who, computer % self.people[who].computers.len()).await;
            }
            // The app offers it for someone in the vault, and says why it fails.
            Step::Confirm { by, who } => {
                if by != who && self.people[by].role.is_some() && self.people[who].role.is_some() {
                    self.confirm(by, who).await;
                }
            }
            Step::Compare { by, who } => self.compare(by, who).await,
            Step::Differ { by, who } => self.differ(by, who).await,
            Step::Reset(who) => self.reset(who).await,
            Step::Replace(who) => self.replace(who).await,
            Step::NewComputer(who) => self.new_computer(who).await,
            Step::SecondComputer(who) => self.second_computer(who).await,
            Step::Due => {
                self.server.set_rotation_due(self.vault, true);
                self.current = None;
            }
            Step::Role(who, role) => self.set_role(who, role),
        }
        self.check().await;
    }

    async fn compare(&self, by: usize, who: usize) {
        self.compare_on(by, self.people[by].computers.len() - 1, who).await;
    }

    async fn compare_on(&self, by: usize, computer: usize, who: usize) {
        let device = &self.people[by].computers[computer].device;
        if by == who || self.settle(device, who, Acceptance::Compared).await {
            return;
        }
        if let Ok(shown) = device.service.fingerprint(self.people[who].account).await {
            let _ = device
                .service
                .words_compared(self.people[who].account, shown.ik, mina())
                .await;
        }
    }

    async fn differ(&self, by: usize, who: usize) {
        let service = &self.device(by).service;
        let account = self.people[who].account;
        if by != who
            && let Ok(shown) = service.fingerprint(account).await
        {
            let _ = service.account_words_differ(account, shown.ik).await;
        }
    }

    // Takes the new key of someone the app shows an alert on. False when it shows none.
    async fn settle(&self, device: &Device, who: usize, how: Acceptance) -> bool {
        let account = self.people[who].account;
        let Some(change) = device.service.key_change(account).await.unwrap() else {
            return false;
        };
        device
            .service
            .accept_key_change(account, change.offered.ik, how, mina())
            .await
            .unwrap();
        true
    }

    // On whichever of their computers can.
    async fn confirm(&mut self, by: usize, who: usize) {
        let account = self.people[who].account;
        for computer in &self.people[by].computers {
            let device = &computer.device;
            self.settle(device, who, Acceptance::WithoutComparing).await;
            let confirmed = device.service.confirm_member(self.vault, account, mina()).await;
            self.last
                .push(format!("{} confirms {}: {confirmed:?}", NAMES[by], NAMES[who]));
            if confirmed.is_ok() {
                let ik = device.pin(account).await.unwrap().ik;
                self.counts(ik);
                self.current = None;
                return;
            }
        }
    }

    // Each computer in the vault, with what its row says.
    async fn says(&self) -> BTreeMap<(usize, usize), VaultKey> {
        let mut says = BTreeMap::new();
        for (who, person) in self.people.iter().enumerate() {
            for (at, computer) in person.computers.iter().enumerate() {
                if person.role.is_some() {
                    let key = computer.device.service.vault_key(self.vault).await.unwrap().unwrap();
                    says.insert((who, at), key);
                }
            }
        }
        says
    }

    // What this row asks of someone. The rest needs their app open, which each round does. `waited` once that ended
    // nothing.
    async fn follow(&mut self, (who, computer): (usize, usize), key: &VaultKey, waited: bool) {
        let ends = match key {
            VaultKey::KeysChanged { account } | VaultKey::WordsDiffer { account } => {
                return self.compare_on(who, computer, self.who(*account)).await;
            }
            VaultKey::NoKey { by } => {
                let _ = self
                    .device(self.who(*by))
                    .service
                    .request_vault_key(self.vault, Some(mina()))
                    .await;
                self.current = None;
                return;
            }
            VaultKey::Starting {
                wait:
                    VaultKeyWait::CompareOwner { owner }
                    | VaultKeyWait::OwnerKeysChanged { owner }
                    | VaultKeyWait::OwnerWordsDiffer { owner },
            } => {
                self.compare_on(who, computer, self.who(*owner)).await;
                let service = &self.people[who].computers[computer].device.service;
                let _ = service.request_vault_key(self.vault, Some(mina())).await;
                return;
            }
            VaultKey::Refused { ends }
            | VaultKey::Unconfirmed { ends }
            | VaultKey::Held {
                newcomers_wait: Some(ends),
            } => ends.clone(),
            // Their app reported it, so whoever has the key is asked to confirm them again.
            VaultKey::Stopped => {
                for by in 0..NAMES.len() {
                    if by != who && self.people[by].role.is_some_and(Role::manages_keys) {
                        self.confirm(by, who).await;
                    }
                }
                return;
            }
            _ => return,
        };
        match ends {
            VaultKeyEnd::SettleAlert { account } => self.compare_on(who, computer, self.who(account)).await,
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
                otherwise: VaultKeyElse::AddBack { account },
                ..
            }
            | VaultKeyEnd::HolderSigns {
                otherwise: VaultKeyElse::AddBack { account },
                ..
            } if waited => {
                self.set_role(self.who(account), Some(Role::Admin));
            }
            VaultKeyEnd::MakeAdmin { people, .. } => self.set_role(self.who(people[0]), Some(Role::Admin)),
            VaultKeyEnd::AddBack { account } => self.set_role(self.who(account), Some(Role::Admin)),
            VaultKeyEnd::Compare { with } => {
                let on = if who == OWNER {
                    computer
                } else {
                    self.people[OWNER].computers.len() - 1
                };
                self.compare_on(OWNER, on, self.who(with)).await;
            }
            VaultKeyEnd::Opens { .. } | VaultKeyEnd::HolderSigns { .. } | VaultKeyEnd::KeyLost => {}
        }
        self.check().await;
    }

    // The vault's versions as the server has them, whom the newest was wrapped to, and their certificate's `av`.
    fn on_server(&self) -> (BTreeMap<Version, Signed>, Vec<(AccountId, Version)>) {
        let mut versions = BTreeMap::new();
        let mut wraps = Vec::new();
        for record in self.server.records(ScopeOwner::Team(self.vault)) {
            let Some(fields) = &record.fields else { continue };
            let text = serde_json::to_string(fields).unwrap();
            let Ok(object) = KeyObject::parse(record.kind.as_str(), &record.record_id, text.as_bytes()) else {
                continue;
            };
            match (object.id, object.body) {
                (KeyRecordId::Version(key), KeyBody::Version(body)) => {
                    let (by, av, start) = (body.signer, body.signer_av, body.start);
                    versions.insert(key.version, Signed { by, av, start });
                }
                (KeyRecordId::Wrap(target), _) => {
                    if let Recipient::Account(account) = target.recipient {
                        wraps.push((target.version, account, target.recipient_version));
                    }
                }
                _ => {}
            }
        }
        let newest = versions.keys().last().copied();
        let given = wraps
            .into_iter()
            .filter(|(version, ..)| Some(*version) == newest)
            .map(|(_, account, av)| (account, av))
            .collect();
        (versions, given)
    }

    fn wraps_on_server(&self, version: Version) -> Vec<String> {
        let mut wraps = Vec::new();
        for record in self.server.records(ScopeOwner::Team(self.vault)) {
            let Some(fields) = &record.fields else { continue };
            let text = serde_json::to_string(fields).unwrap();
            if let Ok(object) = KeyObject::parse(record.kind.as_str(), &record.record_id, text.as_bytes())
                && let (KeyRecordId::Wrap(target), KeyBody::Wrap(body)) = (object.id, object.body)
                && target.version == version
                && let Recipient::Account(account) = target.recipient
            {
                let (to, by) = (NAMES[self.who(account)], NAMES[self.who(body.wrapper.account)]);
                wraps.push(format!("{to} at {} from {by}", target.recipient_version));
            }
        }
        wraps
    }

    fn signed_with(&self, account: AccountId, av: Version) -> Ed25519Public {
        stored_certificate(&self.server, account, av).ik
    }

    // Who but this computer still could have the newest version: one that has it, or whoever has a wrap to the keys they
    // have now.
    fn could_have(&self, but: (usize, usize)) -> BTreeSet<usize> {
        let (versions, given) = self.on_server();
        let newest = versions.keys().last().copied();
        let mut could = BTreeSet::new();
        for (who, person) in self.people.iter().enumerate() {
            let has = person
                .computers
                .iter()
                .enumerate()
                .any(|(at, computer)| (who, at) != but && computer.held.as_ref().map(|row| row.version) == newest);
            let given = who != but.0
                && given.iter().any(|(account, av)| {
                    *account == person.account && person.keys.contains(&self.signed_with(*account, *av))
                });
            if newest.is_some() && (has || given) {
                could.insert(who);
            }
        }
        could
    }

    // What has to hold after every step, whatever the rows say.
    async fn check(&mut self) {
        for who in 0..self.people.len() {
            for computer in 0..self.people[who].computers.len() {
                self.check_held(who, computer).await;
            }
        }
        if let Some((who, computer)) = self.current
            && self.people[who].role.is_some()
        {
            self.check_row(who, computer).await;
        }
    }

    // Nobody holds the key unless someone confirmed them, and each took it from a founder, or the Owner from someone they
    // compared. A newer one also follows from the one they had. Whoever is added back as an Admin with the key may sign
    // the next one, which counts as confirmed.
    async fn check_held(&mut self, who: usize, computer: usize) {
        let person = &self.people[who];
        let used = &person.computers[computer];
        let key = RowKey::KeyVersion(ScopeName::Team(self.vault), KeyPurpose::Team);
        let held = match used.device.get(key).await {
            Some(Row::KeyVersion(row)) if row.state == KeyVersionState::Ok => Some(row),
            _ => None,
        };
        let mut broken = Vec::new();
        let mut signed_it = None;
        if let Some(row) = &held {
            let (versions, _) = self.on_server();
            let had_one = used.held.is_some()
                || person
                    .left
                    .is_some_and(|left| left.next().is_ok_and(|next| next >= row.version));
            signed_it = versions
                .get(&row.version)
                .filter(|signed| had_one && signed.by == person.account)
                .map(|signed| self.signed_with(signed.by, signed.av));
            if !person.keys.iter().any(|key| self.confirmed.contains(&key.0))
                && person.left < Some(row.version)
                && signed_it.is_none()
            {
                broken.push(format!("{} has the key and nobody confirmed them", NAMES[who]));
            }
            let before = used.held.as_ref().map(|row| row.version);
            if before != Some(row.version) && !self.goes_back(who, used, before, row.version).await {
                broken.push(format!(
                    "{} took version {} from nobody they may",
                    NAMES[who], row.version
                ));
            }
        }
        self.broken.append(&mut broken);
        if let Some(ik) = signed_it {
            self.counts(ik);
        }
        self.people[who].computers[computer].held = held;
    }

    async fn goes_back(&self, who: usize, used: &Computer, before: Option<Version>, version: Version) -> bool {
        let (versions, _) = self.on_server();
        for (at, signed) in versions.range(..=version).rev() {
            if Some(*at) == before {
                return true;
            }
            let by = self.who(signed.by);
            let pin = used.device.pin(signed.by).await;
            let trusted = pin
                .as_ref()
                .is_some_and(|pin| !pin.alert && pin.ik == self.signed_with(signed.by, signed.av));
            let compared = pin.is_some_and(|pin| pin.how == PinHow::Compared);
            let had_it = self.ever.contains(&self.signed_with(signed.by, signed.av).0);
            let founds = by == who && had_it
                || by == OWNER
                || by == CREATOR && matches!(used.roles[CREATOR], Some(Role::Admin))
                || who == OWNER && compared && used.roles[by].is_some();
            if trusted && founds {
                return true;
            }
            if signed.start == Start::Over || !had_it {
                break;
            }
        }
        false
    }

    // A row leaves deleting the vault as the only way out, or names nobody else, only when that is so.
    async fn check_row(&mut self, who: usize, computer: usize) {
        let device = &self.people[who].computers[computer].device;
        let key = device.service.vault_key(self.vault).await.unwrap().unwrap();
        let (VaultKey::Refused { ends }
        | VaultKey::Unconfirmed { ends }
        | VaultKey::Held {
            newcomers_wait: Some(ends),
        }) = &key
        else {
            return;
        };
        let named: Vec<usize> = match ends {
            VaultKeyEnd::KeyLost => Vec::new(),
            VaultKeyEnd::HolderSigns {
                people,
                otherwise: VaultKeyElse::Delete | VaultKeyElse::DeleteOnceRefused,
            }
            | VaultKeyEnd::MakeAdmin {
                people,
                otherwise: VaultKeyElse::Delete | VaultKeyElse::DeleteOnceRefused,
            } => {
                // The apps name this person's other computers with both.
                let mut named: Vec<usize> = people.iter().map(|account| self.who(*account)).collect();
                named.push(who);
                named
            }
            _ => return,
        };
        let forgotten: Vec<&str> = self
            .could_have((who, computer))
            .into_iter()
            .filter(|other| !named.contains(other))
            .map(|other| NAMES[other])
            .collect();
        if !forgotten.is_empty() {
            let row = self.told(&BTreeMap::from([((who, computer), key.clone())]));
            self.broken.push(format!("{forgotten:?} could have the key:{row}"));
        }
    }
}

impl Computer {
    fn new(device: Device) -> Self {
        Self {
            device,
            roles: vec![None; NAMES.len()],
            held: None,
        }
    }
}

const DONE: VaultKey = VaultKey::Held { newcomers_wait: None };

fn lost(key: &VaultKey) -> bool {
    matches!(
        key,
        VaultKey::Refused {
            ends: VaultKeyEnd::KeyLost
        } | VaultKey::Unconfirmed {
            ends: VaultKeyEnd::KeyLost
        }
    )
}

// The row names people first, and deleting the vault when their apps refuse the key too.
fn or_delete(key: &VaultKey) -> bool {
    let (VaultKey::Refused { ends } | VaultKey::Unconfirmed { ends }) = key else {
        return false;
    };
    matches!(
        ends,
        VaultKeyEnd::HolderSigns {
            otherwise: VaultKeyElse::Delete | VaultKeyElse::DeleteOnceRefused,
            ..
        } | VaultKeyEnd::MakeAdmin {
            otherwise: VaultKeyElse::Delete | VaultKeyElse::DeleteOnceRefused,
            ..
        }
    )
}

// What went wrong on the way, or was left when following the rows ended nothing. None when they did.
async fn stuck(met: bool, steps: &[Step]) -> Option<String> {
    let mut world = World::new(met).await;
    for step in steps {
        world.take(*step).await;
        if let Some(broken) = world.broken.first() {
            return Some(format!(" after {step:?}: {broken}"));
        }
    }
    let mut says = BTreeMap::new();
    for round in 0..ROUNDS {
        for who in 0..NAMES.len() {
            for computer in 0..world.people[who].computers.len() {
                world.sync_one(who, computer).await;
                if let Some(broken) = world.broken.first() {
                    return Some(format!(" in round {round}: {broken}"));
                }
                if world.people[who].role.is_some() {
                    let device = &world.people[who].computers[computer].device;
                    if lost(&device.service.vault_key(world.vault).await.unwrap().unwrap()) {
                        return None;
                    }
                }
            }
        }
        says = world.says().await;
        // Whoever synced before the last change of the key takes it in the next round.
        if says.values().all(|key| *key == DONE) && world.versions().len() == 1 {
            return None;
        }
        for (computer, key) in &says {
            world.follow(*computer, key, round >= ROUNDS / 3).await;
        }
    }
    // A recovery opens only the newest keys (0100), so a computer may have a version it can't open.
    let opens = |at| !matches!(says.get(&at), Some(VaultKey::Unconfirmed { .. }));
    let held = world.people.iter().enumerate().any(|(who, person)| {
        let mut computers = person.computers.iter().enumerate();
        computers.any(|(at, computer)| computer.held.is_some() && opens((who, at)))
    });
    (held || !says.values().any(or_delete)).then(|| world.told(&says))
}

impl World {
    // The versions people have, each with its record. Everyone ends with the same one.
    fn versions(&self) -> BTreeSet<(Version, [u8; 32])> {
        self.people
            .iter()
            .filter(|person| person.role.is_some())
            .flat_map(|person| &person.computers)
            .filter_map(|computer| computer.held.as_ref())
            .map(|row| (row.version, row.record))
            .collect()
    }

    fn told(&self, says: &BTreeMap<(usize, usize), VaultKey>) -> String {
        let mut text = String::new();
        for ((who, computer), key) in says {
            text.push_str(&format!("\n    {} {computer}: {key:?}", NAMES[*who]));
        }
        for (person, name) in self.people.iter().zip(NAMES) {
            for (at, computer) in person.computers.iter().enumerate() {
                let held = computer.held.as_ref().map(|row| row.version.get());
                text.push_str(&format!(
                    "\n    {name} {at} has {held:?} with {} keys",
                    person.keys.len()
                ));
            }
        }
        let (versions, _) = self.on_server();
        for (version, signed) in versions {
            let (by, av) = (NAMES[self.who(signed.by)], signed.av);
            text.push_str(&format!(
                "\n    version {version} by {by} at {av}, {:?}: ",
                signed.start
            ));
            text.push_str(&self.wraps_on_server(version).join(", "));
        }
        for line in self.last.iter().rev().take(6) {
            text.push_str(&format!("\n    {line}"));
        }
        for (person, name) in self.people.iter().zip(NAMES) {
            text = text.replace(&format!("{:?}", person.account), name);
        }
        text
    }
}

fn refused(ends: VaultKeyEnd) -> VaultKey {
    VaultKey::Refused { ends }
}

// The creator's wrap to the Admin was signed with a key they replaced since, and the Admin still has what it opened.
#[tokio::test]
async fn a_key_an_admin_still_has_is_not_called_lost() {
    let mut world = World::new(true).await;
    let admin = 2;
    let steps = [
        Step::Confirm {
            by: CREATOR,
            who: admin,
        },
        Step::Sync(admin),
        Step::Reset(CREATOR),
        Step::Sync(CREATOR),
        Step::Sync(OWNER),
        Step::Compare {
            by: OWNER,
            who: CREATOR,
        },
    ];
    for step in steps {
        world.take(step).await;
    }

    assert_eq!(world.broken, Vec::<String>::new());
    let says = world.says().await;
    assert_eq!(
        says[&(OWNER, 0)],
        refused(VaultKeyEnd::HolderSigns {
            people: vec![world.people[admin].account],
            otherwise: VaultKeyElse::Delete,
        })
    );
    assert_eq!(stuck(true, &steps).await, None);
}

// The Owner's other computer took the key before its creator reset theirs, and this one can't check it any more.
#[tokio::test]
async fn a_key_the_owner_s_other_computer_has_is_not_called_lost() {
    let steps = [
        Step::SecondComputer(OWNER),
        Step::SyncOne(OWNER, 0),
        Step::Reset(CREATOR),
        Step::SyncOne(CREATOR, 0),
        Step::SyncOne(OWNER, 1),
        Step::Compare {
            by: OWNER,
            who: CREATOR,
        },
    ];
    let mut world = World::new(true).await;
    for step in steps {
        world.take(step).await;
    }

    assert_eq!(world.broken, Vec::<String>::new());
    let says = world.says().await;
    assert_eq!(
        says[&(OWNER, 1)],
        refused(VaultKeyEnd::HolderSigns {
            people: vec![world.people[OWNER].account],
            otherwise: VaultKeyElse::Delete,
        })
    );
    assert_eq!(stuck(true, &steps).await, None);
}

// Both founders were given a key that goes back to neither of them, so neither waits for the other.
#[tokio::test]
async fn a_key_both_founders_refuse_ends_with_a_comparison() {
    let mut world = World::new(true).await;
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
    let with = world.people[admin].account;
    assert_eq!(says[&(owner, 0)], refused(VaultKeyEnd::Compare { with }));
    let opens = VaultKeyEnd::Opens {
        people: vec![world.people[owner].account],
    };
    assert_eq!(says[&(creator, 0)], refused(opens.clone()));
    assert_eq!(
        says[&(admin, 0)],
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
        [owner, creator, admin].iter().all(|who| says[&(*who, 0)] == DONE),
        "{}",
        world.told(&says)
    );
}

// A reset leaves a wrap to the old key behind. The row asks for a new one, and not for a founder's app.
#[tokio::test]
async fn whoever_reset_their_keys_is_confirmed_again() {
    let mut world = World::new(true).await;
    let (creator, admin) = (1, 2);
    world.confirm(creator, admin).await;
    world.sync(admin).await;
    world.reset(admin).await;
    world.sync(admin).await;
    let account = world.people[admin].account;
    let says = world.says().await;
    assert!(
        matches!(&says[&(admin, 0)], VaultKey::Unconfirmed { ends: VaultKeyEnd::Confirm { account: who, .. } } if *who == account),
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
        assert_eq!(stuck(true, steps).await, None, "{steps:?}");
    }
}

// The editor was given a key only its creator founded, and recovered on a new computer before the creator reset theirs.
// A rotation is theirs to do then (0056), but their app refuses the key, so the Owner's app doesn't wait for it.
#[tokio::test]
async fn the_owner_changes_a_key_nobody_new_can_check_without_waiting_for_whoever_recovered() {
    let (creator, editor) = (1, 4);
    let steps = [
        Step::Sync(OWNER),
        Step::Confirm {
            by: creator,
            who: editor,
        },
        Step::Reset(creator),
        Step::NewComputer(editor),
    ];
    assert_eq!(stuck(true, &steps).await, None);
}

// As above, but the Admin who recovered confirmed the editor. The Owner's app leaves the editor out, and someone confirms
// them again.
#[tokio::test]
async fn the_owner_leaves_out_whoever_the_admin_who_recovered_confirmed() {
    assert_eq!(stuck(true, &recovered_after_confirming()).await, None);
}

#[tokio::test]
async fn the_owner_hands_nothing_on_to_whoever_the_admin_who_recovered_confirmed() {
    let mut world = World::new(true).await;
    for step in recovered_after_confirming() {
        world.take(step).await;
    }
    for _ in 0..2 {
        for who in 0..NAMES.len() {
            world.sync(who).await;
        }
        world.compare(OWNER, CREATOR).await;
    }
    world.sync(OWNER).await;

    assert_eq!(world.broken, Vec::<String>::new());
    let (versions, given) = world.on_server();
    assert_eq!(versions.len(), 2, "{}", world.told(&world.says().await));
    let has = |who: usize| given.iter().any(|(account, _)| *account == world.people[who].account);
    assert!(has(2) && !has(4), "{}", world.told(&world.says().await));
}

// Another Admin changed the key after the admin confirmed the editor, so the version in force says nothing of who did.
#[tokio::test]
async fn whoever_the_admin_confirmed_at_an_older_version_is_left_out_too() {
    let (admin, second, editor) = (2, 3, 4);
    let confirm = |by, who| Step::Confirm { by, who };
    let steps = [
        confirm(CREATOR, admin),
        confirm(CREATOR, second),
        Step::Sync(admin),
        confirm(admin, editor),
        Step::Sync(OWNER),
        Step::Sync(second),
        Step::Due,
        Step::Sync(second),
        Step::Sync(OWNER),
        Step::NewComputer(admin),
        Step::Reset(CREATOR),
    ];
    assert_eq!(stuck(true, &steps).await, None);

    let mut world = World::new(true).await;
    for step in steps {
        world.take(step).await;
    }
    let account = world.people[editor].account;
    let has = |world: &World| world.on_server().1.iter().any(|(who, _)| *who == account);
    let signer = |world: &World| world.on_server().0.values().last().map(|signed| world.who(signed.by));
    assert_eq!((signer(&world), has(&world)), (Some(second), true));
    for _ in 0..2 {
        for who in 0..NAMES.len() {
            world.sync(who).await;
        }
        world.compare(OWNER, CREATOR).await;
    }
    world.sync(OWNER).await;
    assert_eq!((signer(&world), has(&world)), (Some(OWNER), false));
}

// No founder signed the key any more, and the Owner took it on the admin's words. Changing it for the next person mustn't
// cost the admin and the editor theirs.
#[tokio::test]
async fn whoever_the_owner_compared_to_take_the_key_keeps_it() {
    let (admin, editor) = (2, 4);
    let confirm = |by, who| Step::Confirm { by, who };
    let steps = [
        confirm(CREATOR, admin),
        Step::Sync(admin),
        confirm(admin, editor),
        Step::Sync(CREATOR),
        Step::NewComputer(CREATOR),
        Step::Sync(CREATOR),
        Step::Reset(OWNER),
        Step::Sync(OWNER),
        Step::Role(CREATOR, None),
        Step::Sync(admin),
        confirm(admin, OWNER),
        Step::Sync(OWNER),
    ];
    let mut world = World::new(true).await;
    for step in steps {
        world.take(step).await;
    }
    assert!(world.has_second_certificate(CREATOR));
    let signer = |world: &World| world.on_server().0.values().last().map(|signed| world.who(signed.by));
    assert_eq!(signer(&world), Some(admin));

    world.compare(OWNER, admin).await;
    for _ in 0..2 {
        world.sync(OWNER).await;
    }

    assert_eq!(signer(&world), Some(OWNER));
    let given = world.on_server().1;
    for who in [OWNER, admin, editor] {
        let account = world.people[who].account;
        assert!(given.iter().any(|(to, _)| *to == account), "{} lost it", NAMES[who]);
    }
    assert_eq!(world.broken, Vec::<String>::new());
}

// The Owner compared the admin's identity key, which removing a device leaves as it was. Whom the admin let in before may
// be the lost device's doing. The creator's new computer changes no key: it waits for them to confirm the second admin
// again (0108), and they are taken out meanwhile.
#[tokio::test]
async fn whoever_the_owner_compared_keeps_the_key_after_removing_a_device() {
    let (admin, second, editor) = (2, 3, 4);
    let confirm = |by, who| Step::Confirm { by, who };
    let steps = [
        confirm(CREATOR, admin),
        Step::Sync(admin),
        confirm(admin, editor),
        Step::Due,
        Step::Sync(admin),
        Step::Sync(OWNER),
        Step::Sync(CREATOR),
        confirm(CREATOR, second),
        Step::Sync(OWNER),
        Step::Compare { by: OWNER, who: admin },
        Step::NewComputer(CREATOR),
        Step::Sync(CREATOR),
        Step::Role(CREATOR, None),
    ];
    let state = |world: &World| {
        let (versions, given) = world.on_server();
        let (newest, signed) = versions.last_key_value().unwrap();
        let mut has: Vec<(usize, u32)> = given.iter().map(|(to, av)| (world.who(*to), av.get())).collect();
        has.sort_unstable();
        (newest.get(), world.who(signed.by), has)
    };
    let mut world = World::new(true).await;
    for step in steps {
        world.take(step).await;
    }
    assert!(world.has_second_certificate(CREATOR));
    let (newest, signer, has) = state(&world);
    assert_eq!((newest, signer), (2, admin));
    for who in [second, editor] {
        assert!(has.contains(&(who, 1)), "{has:?}");
    }

    let person = &world.people[admin];
    removes_a_device(&person.computers[0].device, person.recovery.clone(), world.vault).await;
    world.current = None;
    world.sync(OWNER).await;

    assert_eq!(state(&world), (3, OWNER, vec![(OWNER, 1), (admin, 2)]));
    assert_eq!(world.broken, Vec::<String>::new());
}

fn recovered_after_confirming() -> [Step; 6] {
    let (admin, editor) = (2, 4);
    [
        Step::Confirm {
            by: CREATOR,
            who: admin,
        },
        Step::Sync(admin),
        Step::Confirm { by: admin, who: editor },
        Step::Sync(OWNER),
        Step::NewComputer(admin),
        Step::Reset(CREATOR),
    ]
}

// Nobody has a key both founders left behind.
#[tokio::test]
async fn a_key_only_founders_who_reset_had_is_lost() {
    let mut world = World::new(true).await;
    world.reset(0).await;
    world.reset(1).await;
    for who in [0, 1] {
        world.sync(who).await;
    }
    let says = world.says().await;
    assert_eq!(
        says[&(1, 0)],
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
        // Now and then only one of the Owner's two computers has the key.
        let mut steps = match seed % 8 {
            0 | 1 => vec![Step::SecondComputer(OWNER), Step::SyncOne(OWNER, 0)],
            _ => Vec::new(),
        };
        steps.extend((0..2 + random.below(9)).map(|_| random.step()));
        let met = seed % 2 == 0;
        if let Some(left) = stuck(met, &steps).await {
            failed.push((met, steps, left));
        }
    }
    failed.sort_by_key(|(_, steps, _)| steps.len());
    let count = failed.len();
    let shortest: Vec<String> = failed
        .into_iter()
        .take(12)
        .map(|(met, steps, left)| format!("met {met} {steps:?}{left}"))
        .collect();
    assert!(
        shortest.is_empty(),
        "{count} of {orders} stuck:\n{}",
        shortest.join("\n")
    );
}
