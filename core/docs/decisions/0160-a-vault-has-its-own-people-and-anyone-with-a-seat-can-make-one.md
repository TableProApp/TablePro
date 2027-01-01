# 0160: A vault has its own people, and anyone with a seat can make one

- **Status**: Accepted; amends 0051, 0056, 0152 and 0157
- **Date**: 2026-12-29

## Context

[0157](0157-a-vault-is-a-team-scope-and-queries-move-into-it.md) made a vault a team scope and left open who is in one, who can make one, and how today's teams get there. The code has part of it:

- **The core reads several scopes of one team.** It takes the optional `team` and `name` of a scope, treats an odd one as missing, keeps both across restarts and asks for people's names with the owning team's id ([0152](0152-team-library-items-go-up-sealed-under-the-team-key.md), Several scopes of one team). No release has it yet: 0.94.0-beta.1 shows a second vault as a team with no name.
- **The server has one scope per team.** It answers `team` with the scope's own id and no `name`. Its scope list, the role in a scope, both loops that ask for a rotation, stop reports and change signals all go by the team.
- **Both sides take key version 1 from the team's owner only.**

## Decision

### People and roles

Each vault has its own list of people, each with one role.

| Role | Reads | Edits, moves, restores | People and keys | Deletes the vault |
|---|---|---|---|---|
| Owner | yes | yes | yes | yes |
| Admin | yes | yes | yes | no |
| Editor | yes | yes | no | no |
| Viewer | yes | no | no | no |

- **The team owner is the Owner of every vault.** Nobody else is, and nobody can take them off. The app says so when a vault is made.
- **Viewer is `member` on the wire.** Released apps know that word, and read a role they don't know as it.
- **A role in the team is the role in the first vault only.** `editor` stays a team role until no server reads it.
- **A scope's `role` and `members` in the scopes body are the vault's.** Where 0056 and 0152 say an owner or admin of the team confirms, adds or removes someone, it is the vault's.
- **A person needs a seat in the team.** A vault costs nothing. Taking the seat away closes every vault to them and keeps their place in each.
- **When the plan ends,** vaults stay readable and take no edit, as a scope that is not `writable` does today.

### Making a vault

- **Anyone with a seat can make one,** a team Viewer too. They become an Admin of it.
- **The creator's device signs key version 1** and wraps it to its own account and the team owner's in one change set. The server refuses the set without the owner's wrap. If the device never confirmed the owner's words, it asks for that first.
- **A lost answer makes no second vault.** The app sends the same idempotency key for the same name until the vault is made or the server answers `not_found`. A refusal in between, as a 429, says nothing about the first call. It forgets that when it closes, and the vault then shows in the list.
- **The app offers it when the server says so** (`creation_open` beside the list of vaults). A server that doesn't say names a team's first vault only while it takes new ones, so the name is the sign there.
- **An owner with no account key yet doesn't hold it up.** The server then takes the set without their wrap. They are the vault's Owner and wait for its key like anyone else, until an Admin confirms them. This is a choice: a vault that waited for the owner would block people over a setup they can't do.
- **It can cost the vault's items.** If the last person who holds the key leaves or loses it before the owner gets it, the owner can only restart the key (0056, No holder left), and nobody can open the items sealed before that. That includes queries that were moved in, which have no copy in My Queries. The app warns whoever is the only holder, when they make the vault and before they leave it.
- **It starts `sealed`,** and the creator's device writes the marker.
- **Team owners and admins see the name and people of every vault.** Only people in it read its items.
- **A team has at most 20 vaults,** since a person who leaves can owe a rotation in each.

### Adding, removing and transfer

- **Adding someone this account already compared wraps the key at once,** in the pass that reads them there, while no alert is open. Pins are per account, so one comparison of words covers every vault. Anyone else goes through the words first, someone this account confirmed without comparing too: the server picked who was added under that name.
- **The device forgets whom it still had to wrap for** when the app closes, when this person takes them out or adds them again under another name, and at the first scopes body asked for after the add that doesn't list them. Whoever puts them back confirms them.
- **`KeyFollows` is said only when it is true:** this device has the key, or starts it, and someone new would take it from here. What it stored about who has the key counts only for a new role of someone the server still lists, since another Admin may have taken a person out and changed the key.
- **Taking someone out may take the key with them.** An app without the key can't tell whether they are the last who has it. The core refuses with `sync.vault_key_at_risk` until the app says the person was told, and names who can confirm this account first. It refuses the same when this account leaves as the only one with the key, and for a vault this device hasn't read yet, unless the team's list says it has no key.
- **Edits that never went up outlive the vault.** After leaving or a deletion they stay on the device, listed as refused with `sync.team_library.unknown_team`, until the person copies them to My Queries or discards them. The vault's other items go in the next pass ([0167](0167-a-lost-team-leaves-only-what-it-never-took.md)).
- **A comparison counts for the name and email the app showed with it.** The server says whom an account belongs to, so it could show one this person compared under someone else's name. The device keeps both with the pin. When it gives the key to someone added or confirmed, the app passes what it shows now. If that differs, or nothing was kept, no key goes: adding answers `Confirm`, and `confirm_member` refuses with `sync.name_changed`. The words screen then says whom the person compared before.
  - The name is compared in NFC without outer spaces, and the email without outer spaces and case. Someone who really changed one is asked about once.
  - The names stay on the device: 500 of them would take about 50 KB of the record that approves a new computer. So a new computer asks once per person, the next time it gives them a key. A pin from before state format 9 asks once too.
  - A key change doesn't ask, since those people have the key already. The screen with someone's new words says whom the person compared before, when that isn't who it shows now.
  - They go with the account's keys on sign out, with words that differ, and with new keys accepted without comparing.
- **The Owner of a new vault counts the same way.** The server names them, so `make_vault` and `request_vault_key` take the Owner as the app shows them. The key starts only when the person compared the account under that name. Otherwise, and when the app passes nobody, the vault waits with `CompareOwner`.
  - Once the words match where the vault asked for them, the app calls `request_vault_key` again with the Owner it shows. A comparison made elsewhere doesn't change whom the app showed: nothing there said that they own this vault.
  - An Owner shown with no name and no email, or a list with no Owner, waits with `OwnerUnknown`. Comparing someone nobody can name says nothing of who they are. Create Key asks again with the name shown by then.
  - The name lasts as long as the app runs. A request still open after a restart waits for the words again.
- **The key changes right after someone is taken out,** when the app that did it has the key, whatever the server says is due and whomever it still lists. It tries once. After a failure, or without the key, the next pass changes it once the vault is `rotation_due`. Two people taken out at once by two apps are such a failure: each app still wraps the key to the other's, and the server refuses it. It waits as any rotation does while someone has to be confirmed first, or another member's app still has to ask whom to leave out (0056, 0108).
- **Taking someone out of a vault marks that vault `rotation_due`.** Taking them out of the team marks each vault they were in, and so does a lost computer.
- **A new team owner becomes the Owner of every vault,** and the one before an Admin. The new Owner waits for the key in each vault where they don't hold it, and the app names who can confirm them.
- **At most 500 people hold a vault's key,** where 0056 said 5,000. One rotation wraps the key for each of them in one change set, which has to fit a 4 MiB push. About 7,500 people fit under `tp1`, and about 590 under the post-quantum `tp2` that comes next, whose wraps are that much larger. The server's limit changes only after the largest team is checked against it.

### Leaving and deleting

- **Anyone but the Owner can leave a vault, the first one too,** or be taken out of it, and stay in the team. They keep their seat, their other vaults and their role in the team. A later change of that role doesn't put them back in the first vault. Someone has to add them. For the first vault this waits for the setting below: a server that still reads people from `team_members` would let them back in, and so would a rollback to one.
- **Only the Owner deletes a vault,** and the server asks for a fresh step-up, as it does to start encryption (`step_up_required`). The app also asks for the vault's name. That is only the app's own check.
- **A deleted vault can't be restored.** Its records, keys, versions and people go in the same transaction. The row in `vaults` stays with `deleted_at`, so its id is not used again and the audit log can still name it. This is a choice: a team's deletion can be undone for 30 days, but for a vault that needs a second set of rules for keys and rotations.
- **The first vault goes only with its team.** This is a choice too: it has the team's id, and an older app would write to it again.

### Today's teams

- **The server gives each team its first vault:** the team's id, the name "Team Library", its library state, its people and their roles. The scope, the key, the marker and every record stay as they are, in a team that is `off`, `sealing` or `sealed`.
- **`vaults` and `vault_members` hold them,** and `sync_scopes.vault_id` names a scope's vault. `password_sync` stays with the team.
- **This ships before any team can have a second vault,** and shows nothing. Triggers copy what the release before writes, so a team made during a deploy has its vault too.
- **`sync_scopes` keeps one scope per team until the release after that.** The release before infers its first write from that rule, so dropping it earlier would stop new teams from syncing.
- **A second vault, and leaving the first one, wait for a server setting.** It opens once everything in the next list is done and no server runs a release that expects one scope per team or reads a vault's people from `team_members`.

### What the server does before the setting opens

- Stop reports, change signals, both rotation loops, the scope list and the library's epoch horizons go by vault.
- A vault's people and roles are read from `vault_members` only.
- The trigger that copies a role also adds the row when the new role is `owner`. Today it only updates one that is there, so a team handed to someone who left the first vault would leave that vault with no Owner.
- `unique (team_id)` on `sync_scopes` goes.

## What this changes in earlier records

| Where | Change |
|---|---|
| 0051, Scopes and records | A team scope has a `vault_id`. Its `role` and `members` are the vault's |
| 0051, Teams | A stop report is about a vault |
| 0051, Limits, and 0056, Teams, Size | 500 people per key, not 5,000 |
| 0056, Teams | Owner and admin mean the vault's. Leaving the team marks every vault the person was in |
| 0152, What the server checks, stores and serves | The library's state is kept per vault |
| 0157, Vaults | The creator wraps the key to the team owner only if the owner has an account key. The owner is in every vault, but can read one, or restart its key without losing items, only once they hold its key |

## Consequences

- The team owner can read every vault whose key they hold, which is all of them once they have an account key and were confirmed in each. A vault without them needs a second person who can restart its key, and is not in this version.
- A Viewer of the first vault can be the Admin of another, so the apps check the role in the vault and never the one in the team.
- 0.94.0-beta.1 rotates the keys of a second vault but shows it without a name. That is read from the code, and is to be run against two vaults before the setting opens.
- For a while the same people are in `team_members` and `vault_members`. The server's operations page has a query that lists what differs.

## Alternatives considered

- **Only owners and admins make vaults.** Someone who wants to share with two teammates would have to ask first, and would keep sending the SQL by chat.
- **One role per person for the whole team.** It can't say that someone edits one vault and only reads another.
- **The new server writes both tables, with no trigger.** A team made by the release before, during a deploy or after a rollback, would have no vault.
- **Nothing copied, and a team with no vault row reads as its own vault.** Every query about people would have two forms for good.
