// The names the key sheets show beside an id: a team's from the profile, a member's from the team's member list, a
// key device's from the account's device rows.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use tablepro_account::{Account, Device, TeamMember};
use tablepro_keys::encoding::{AccountId, KeyDeviceId, TeamId};
use tablepro_sync::api::ids::parse_typeid;
use tablepro_sync::api::key_flows::{AccountDevice, ApprovalRequest, ReviewedDevice, ShownAs};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::TeamScopeRow;
use tablepro_sync::api::{DeviceRowId, ScopeName};
use tablepro_sync::http::{Binding, SignIn};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Person {
    pub name: Option<String>,
    pub email: Option<String>,
}

// Someone in a team. `role` is None when this version doesn't know it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TeamPerson {
    pub account: AccountId,
    pub role: Option<Role>,
    pub has_seat: bool,
}

// The server lists a scope's people by the team that owns it.
fn owning_team(scopes: &[TeamScopeRow], scope: TeamId) -> TeamId {
    scopes
        .iter()
        .find(|row| row.scope == ScopeName::Team(scope))
        .and_then(|row| row.team)
        .unwrap_or(scope)
}

async fn still_bound(account: &Account, binding: &Binding) -> bool {
    SignIn::signed_in_as(account)
        .await
        .is_ok_and(|signed_in| binding.holds(&signed_in))
}

#[derive(Debug, Default)]
pub struct Names {
    teams: HashMap<TeamId, String>,
    people: HashMap<(TeamId, AccountId), Person>,
    members: HashMap<TeamId, Vec<TeamPerson>>,
    compared: HashMap<AccountId, Person>,
}

impl Names {
    // A read that fails leaves its names out, as a member list the server keeps from anyone but the team's owners
    // and admins, or a profile read offline. Names are read only while the account holds the sign-in the engine is
    // bound to, and are dropped when it changed during the reads, so another server never names this one's members.
    pub async fn read(
        account: Option<&Account>,
        binding: Option<&Binding>,
        teams: &[TeamId],
        scopes: &[TeamScopeRow],
    ) -> Self {
        let (Some(account), Some(binding)) = (account, binding) else {
            return Self::default();
        };
        if !still_bound(account, binding).await {
            return Self::default();
        }
        let names = Self::read_unchecked(account, teams, scopes).await;
        if still_bound(account, binding).await {
            names
        } else {
            Self::default()
        }
    }

    // A scope the profile does not name: a second one of a team.
    fn name_scopes(&mut self, scopes: &[TeamScopeRow]) {
        for row in scopes {
            if let (ScopeName::Team(scope), Some(name)) = (row.scope, &row.name) {
                self.teams.entry(scope).or_insert_with(|| name.clone());
            }
        }
    }

    pub fn list_members(&mut self, team: TeamId, members: Vec<TeamMember>) {
        let mut listed = Vec::with_capacity(members.len());
        for member in members {
            let Some(account) = parse_typeid("acct_", &member.account_id).map(AccountId) else {
                continue;
            };
            listed.push(TeamPerson {
                account,
                role: Role::parse(&member.role),
                has_seat: member.has_seat,
            });
            let person = Person {
                name: member.name,
                email: Some(member.email),
            };
            self.people.insert((team, account), person);
        }
        self.members.insert(team, listed);
    }

    async fn read_unchecked(account: &Account, teams: &[TeamId], scopes: &[TeamScopeRow]) -> Self {
        let mut names = Self::default();
        match account.profile().await {
            Ok(profile) => {
                for membership in profile.teams {
                    if let Ok(ScopeName::Team(team)) = ScopeName::parse(&membership.team.id) {
                        names.teams.insert(team, membership.team.name);
                    }
                }
            }
            Err(error) => tracing::debug!(%error, "the profile gave no team names"),
        }
        names.name_scopes(scopes);
        let mut asked = Vec::new();
        for team in teams {
            if asked.contains(team) {
                continue;
            }
            asked.push(*team);
            match account
                .team_members(&ScopeName::Team(owning_team(scopes, *team)).wire())
                .await
            {
                Ok(members) => names.list_members(*team, members),
                Err(error) => tracing::debug!(%error, "the team's member list gave no names"),
            }
        }
        names
    }

    pub fn team(&self, team: TeamId) -> Option<String> {
        self.teams.get(&team).cloned()
    }

    pub fn person(&self, team: TeamId, account: AccountId) -> Person {
        let listed = self.people.get(&(team, account));
        listed
            .or_else(|| self.compared.get(&account))
            .cloned()
            .unwrap_or_default()
    }

    // For someone no list has any more: the name this account last compared them under here.
    pub fn fall_back_to(&mut self, compared: Vec<(AccountId, ShownAs)>) {
        self.compared = compared
            .into_iter()
            .map(|(account, shown)| {
                let person = Person {
                    name: shown.name,
                    email: shown.email,
                };
                (account, person)
            })
            .collect();
    }

    // In the order they joined. None when the list couldn't be read, which an empty team is not.
    pub fn members(&self, team: TeamId) -> Option<&[TeamPerson]> {
        self.members.get(&team).map(Vec::as_slice)
    }

    #[cfg(any(test, feature = "fakes"))]
    pub fn insert_team(&mut self, team: TeamId, name: &str) {
        self.teams.insert(team, name.to_owned());
    }

    #[cfg(any(test, feature = "fakes"))]
    pub fn insert_person(&mut self, team: TeamId, account: AccountId, person: Person) {
        self.people.insert((team, account), person);
    }
}

// The account's device rows, each naming the key device it holds, so a key device shows its row's name, platform and
// row: the server's device rows the key flows leave to the app (core ADR 0056, Removing a device). Read as `Names`
// are, only while the account holds the engine's sign-in; a list that does not load names nothing. `gone` holds the
// rows this engine was shown before that the list no longer has, which still name their key devices.
#[derive(Debug, Default)]
pub struct DeviceRows {
    rows: Vec<Device>,
    gone: Vec<Device>,
}

// Every row the engine's reads listed, by id, so a key device whose row was removed since keeps the name the Devices
// list showed it under. An engine is one sign-in's, so no name crosses to another account.
#[derive(Debug, Default)]
pub struct SeenRows(Mutex<HashMap<String, Device>>);

impl SeenRows {
    pub fn with(&self, read: DeviceRows) -> DeviceRows {
        let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for row in &read.rows {
            seen.insert(row.id.clone(), row.clone());
        }
        let gone = seen
            .values()
            .filter(|row| !read.rows.iter().any(|listed| listed.id == row.id))
            .cloned()
            .collect();
        DeviceRows { rows: read.rows, gone }
    }
}

impl DeviceRows {
    pub async fn read(account: Option<&Account>, binding: Option<&Binding>) -> Self {
        let (Some(account), Some(binding)) = (account, binding) else {
            return Self::default();
        };
        if !still_bound(account, binding).await {
            return Self::default();
        }
        let rows = match account.devices().await {
            Ok(rows) => rows,
            Err(error) => {
                tracing::debug!(%error, "the device list gave no names");
                return Self::default();
            }
        };
        if still_bound(account, binding).await {
            Self { rows, gone: Vec::new() }
        } else {
            Self::default()
        }
    }

    // None for a row of another account, which the list leaves out.
    pub fn row_name(&self, row: &DeviceRowId) -> Option<String> {
        self.rows
            .iter()
            .chain(&self.gone)
            .find(|held| held.id == row.0)
            .map(|held| held.name.clone())
    }

    // What the engine left out, from the row that holds the key device, or for this device its own row. A key device
    // no row holds any more, as after its Sign Out or once its row was removed, takes only the name and platform of
    // the row that held it or asked for it: it still waits to be removed, so that row is not its own.
    pub fn name(&self, mut device: AccountDevice) -> AccountDevice {
        let holds = |row: &&Device| {
            row.key_device
                .as_deref()
                .and_then(|text| KeyDeviceId::from_wire(text).ok())
                == Some(device.key_device)
        };
        let row = self
            .rows
            .iter()
            .find(|row| holds(row) || device.device.as_ref().is_some_and(|own| own.0 == row.id));
        if let Some(row) = row {
            device.device.get_or_insert_with(|| DeviceRowId(row.id.clone()));
        }
        let asked = |row: &&Device| device.requested_by.as_ref().is_some_and(|asked| asked.0 == row.id);
        let named = row
            .or_else(|| self.rows.iter().find(asked))
            .or_else(|| self.gone.iter().find(holds))
            .or_else(|| self.gone.iter().find(asked));
        if let Some(row) = named {
            device.name.get_or_insert_with(|| row.name.clone());
            device.platform.get_or_insert_with(|| row.platform.clone());
        }
        device
    }

    // A new device's key device is on no row until its approval applies, so its request is named by the row that
    // wrote it.
    pub fn name_request(&self, mut request: ApprovalRequest) -> ApprovalRequest {
        let row = request
            .device
            .as_ref()
            .and_then(|device| self.rows.iter().find(|row| row.id == device.0));
        if let Some(row) = row {
            request.device_name.get_or_insert_with(|| row.name.clone());
            request.platform.get_or_insert_with(|| row.platform.clone());
        }
        request
    }

    pub fn name_reviewed(&self, reviewed: ReviewedDevice) -> ReviewedDevice {
        ReviewedDevice {
            device: self.name(reviewed.device),
            ..reviewed
        }
    }

    #[cfg(test)]
    pub fn of(rows: Vec<Device>) -> Self {
        Self { rows, gone: Vec::new() }
    }
}

#[cfg(test)]
#[path = "names_tests.rs"]
mod tests;
