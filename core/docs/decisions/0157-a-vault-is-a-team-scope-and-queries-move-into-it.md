# 0157: A vault is a team scope, and a query moves into it as one copy

- **Status**: Accepted; amends 0051, 0056 and 0152
- **Date**: 2026-12-28

## Context

- A team has one library, which everyone in the team reads. People asked for several, each with its own people.
- The only way into a library is to publish every query of a connection. That leaves two copies, one in My Queries and one in the team. The next publish overwrites what an editor changed, and removes what that computer published before and no longer holds.
- The code already treats a team scope as one UUID with one key and one roster. Scope bytes are a type and a UUID ([0056](0056-end-to-end-keys-per-account-and-device.md)), pins are per account, and the local store is keyed by the scope's wire id.

## Decision

### Vaults

- **A vault is a team scope with its own UUID,** on the wire `team_<uuid>`. A team can own several. Everything 0056 and [0152](0152-team-library-items-go-up-sealed-under-the-team-key.md) say of a team scope holds for each: its key, its people and roles, its marker and its items are apart from the others'.
- **The first vault keeps the team's id and key.** Today's library becomes a vault with no record moved or sealed again.
- **The server names the team that owns a scope, and the vault.** Both are readable, because a person waiting for a key has to know which vault it is for. The field where a vault is named says so.
- **An `off` first vault stays unencrypted until its owner turns encryption on.** Every other vault starts `sealed`.
- **A vault's creator makes its first key** and wraps it to themselves and to the team owner. The first vault's key still comes from the owner alone.
- **The team owner is in every vault** and cannot be taken off, so someone can always restart a lost key.

### Moving

- **There is one copy of a query, under one id.** It moves between My Queries and a vault, or between two vaults, and an editor changes it where it is. An id can be in several places at once, so every lookup is by place and id.
- **A move is a write, a confirmation, then a delete.** The two places are two scopes, so the server cannot do both in one step:
  1. The device saves the copy in the target and an `arrivals` row: the item, where it came from, where it goes and a digest of its content.
  2. A pass sends the copy.
  3. Once the target has it and the source still matches the digest, the device deletes the source, then the row.
- **Into a vault, the copy and the row are one save. Out to My Queries,** which is another file, the row is saved first, and a row whose copy never landed ends with the source as it was.
- **"The target has it"** means the server took it. My Queries on a device where personal queries don't use TablePro Sync has it once the device saved it.
- **A source changed during the move keeps both copies** until the person picks one. The answer names the source they saw, and a later change asks again.
- **A refusal gives the query back.** The source stays, and the copy in the target goes unless someone edited it there. The app is told the code.
- **A different item already in the target under that id** is never overwritten. The move is refused.
- **A folder moves with what is in it,** parents first, and is deleted last. A query added to it meanwhile stays, and so does the folder.
- **Both ends need a role that writes.** A viewer copies a query to My Queries under a new id. So does someone about to leave. Of a vault they no longer reach, only their own unsent edits are there to copy.
- **A linked connection stays linked.** Someone who doesn't have that connection picks another.

### Publishing everything

The old call stays until the Mac and Windows screens use moves, and goes with its `published` and `claims` lists. Until then a query that moved in is no longer on the lists of the device that moved it, so that device's publish doesn't remove it.

## What this changes in earlier records

| Where | Change |
|---|---|
| 0051, Scopes | A team can have several scopes |
| 0056, Teams | A vault's roster and key are its own, and version 1 of a vault after the first comes from its creator |
| 0152, New teams | "Only the owner can create the keys" is for the first vault |

## Consequences

- A person with access to three vaults holds three keys, and losing a computer owes three rotations. The number of vaults per team is limited for that reason.
- A crash can leave a query in both places, never in none.
- An older app on another computer can remove a moved query: if it published that query before, its next publish finds the personal copy gone and deletes the team's. That ends when nobody runs a build with the old call.
- My Queries has no place for a field it doesn't know, so one that a newer app added to a team's query is lost when the query moves out.
- Moving a query out doesn't make people forget it.

## Alternatives considered

- **A new scope type, or a `vault_` prefix.** Shipped builds leave out a scope they can't parse, and would drop the key rotations they owe it without a word.
- **Permissions per folder under one key.** The server would have to enforce who reads what, and it can't see folders.
- **Several keys in one scope.** Every record would need a key id, and rosters would part from scopes.
- **A vault as a team under a team.** It brings billing, seats and invitations.
- **Sealed vault names.** A person without the key yet couldn't tell which vault they wait for.
- **A move made by the server.** It would have to read a sealed item to seal it under another key.
