// Who else has the query open, by what came from them in the last 45 seconds.

use std::collections::{BTreeSet, HashMap};

use sha2::{Digest, Sha256};
use tablepro_keys::encoding::{AccountId, LiveSessionId, TeamId};
use tablepro_keys::live::Sender;

use crate::live::Millis;

// Each app says so every 20 seconds, and the server goes by the same time.
const SHOWN_FOR: Millis = 45_000;
const COLORS: u8 = 8;

#[derive(Default)]
pub(super) struct People(HashMap<LiveSessionId, (AccountId, Millis)>);

impl People {
    pub(super) fn saw(&mut self, who: Sender, now: Millis) {
        self.0.insert(who.session, (who.account, now));
    }

    // A batch brings nobody in: the log has those of people who left, and one can be taken after its writer went.
    pub(super) fn wrote(&mut self, who: Sender, now: Millis) {
        if let Some((_, at)) = self.0.get_mut(&who.session) {
            *at = now;
        }
    }

    pub(super) fn left(&mut self, who: Sender) -> bool {
        self.0.remove(&who.session).is_some()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn goes_at(&self) -> Option<Millis> {
        self.0.values().map(|(_, at)| at + SHOWN_FOR).min()
    }

    pub(super) fn take_silent(&mut self, now: Millis) -> Vec<Sender> {
        let silent: Vec<Sender> = self
            .all()
            .filter(|who| self.0[&who.session].1 + SHOWN_FOR <= now)
            .collect();
        for who in &silent {
            self.0.remove(&who.session);
        }
        silent
    }

    pub(super) fn all(&self) -> impl Iterator<Item = Sender> + '_ {
        self.0.iter().map(|(session, (account, _))| Sender {
            account: *account,
            session: *session,
        })
    }
}

// One of 8 for each account, the same on every device that sees the same people. Two whose hashes meet get different
// ones while there are enough.
pub(super) fn colors(vault: TeamId, accounts: impl Iterator<Item = AccountId>) -> HashMap<AccountId, u8> {
    let mut colors = HashMap::new();
    let mut taken = BTreeSet::new();
    let in_order: BTreeSet<_> = accounts.map(|account| account.0).collect();
    for account in in_order {
        let hash = Sha256::new()
            .chain_update(vault.0.as_bytes())
            .chain_update(account.as_bytes())
            .finalize();
        let mut color = hash[0] % COLORS;
        while taken.len() < usize::from(COLORS) && taken.contains(&color) {
            color = (color + 1) % COLORS;
        }
        taken.insert(color);
        colors.insert(AccountId(account), color);
    }
    colors
}
