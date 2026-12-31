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
  1. The device saves the copy in the target and a row in `moves`.
  2. A pass sends the copy.
  3. Once the target has it and both copies say what the row expects, the device deletes the source, then the row.
- **The row says what each side looked like and what the move itself wrote:** the item and its two places, the source's content, and the whole copy the move wrote, or nothing when the target already had one. It also holds a target the person edited or picked since, what a folder held at the start, and, once the move is over, why.
- **The source goes only when both copies match the row.** Otherwise the move keeps both and asks. The answer names both copies, and one that changed since asks again. A teammate's edit of the target, an edit of the source, a name or keyword that My Queries had to change, and a field that My Queries has no place for all ask. The question names the fields that differ and carries both texts.
- **The target's copy is taken back only when it is still what the move wrote** and the person can read the source here. If this device can't open the source's vault, the undo ends the move and keeps both.
- **An undo waits for the server when a send was never answered.** The copy goes from this device at once. The row stays until a pull says whether the target has it, and only then deletes it there or ends.
- **A move whose source is gone has nothing to take back.** The status says so, and a dismissal ends it with the target's copy kept. The item can also move back to where it came from.
- **In doubt, both copies stay and the app is told.**
- **Into a vault, the copy and the row are one save. Out to My Queries,** which is another file, the row is saved first, and a row whose copy never landed ends with the source as it was. A copy that can't be written ends the move with the store's own error.
- **"The target has it"** means the server took it. With personal queries turned off in TablePro Sync, My Queries has it once the device saved it. While iCloud carries My Queries, it means iCloud has the same copy (`not_in_icloud` until then). With personal sync off, the saved copy is enough. When a policy keeps TablePro Sync to the teams, nothing carries My Queries, so a move there waits (`my_queries_not_synced`). A query that would stay on this computer, because its connection isn't on the person's list or doesn't sync, never counts: the vault keeps its copy, and the move is blocked until that changes or is undone.
- **A move that can't go on is blocked, with a code:** a lapsed plan, a vault this device can't open, an open conflict, a key that has to be changed or confirmed, an account that is locked, a device not approved yet, or keys only a newer app reads. It waits without a code only for what passes by itself, as the network does. Undo still works, and an undo that is itself blocked is listed with its code. The person can dismiss it, which leaves the target as it is. A copy that never went up is deleted here only, which needs no plan or key.
- **A refusal gives the query back.** The source stays, and the copy in the target goes under the rule above. The reason is kept across restarts until the person dismisses it or moves the item again.
- **A different item already in the target under that id** is never overwritten. The move is refused.
- **A folder moves with what is in it,** parents first, and is deleted last. A query added to it meanwhile stays, and so does the folder. Undo brings back what the move took, into the same folder, and deletes the vault's folder only once it is empty.
- **Both ends need a role that writes.** A viewer copies a query to My Queries under a new id. So does someone about to leave. Of a vault they no longer reach, only their own unsent edits are there to copy.
- **A linked connection stays linked.** Someone who doesn't have that connection picks another. A copy to My Queries drops the link in that case, since no window of theirs would show it.

### When two devices move one query

Two devices can each delete the copy the other counts on, and nothing conflicts across two scopes. One moves the query on or back while the other's deletion is still on its way, which can take days for a device that is offline. So a deletion that a move or an undo made isn't the end of it:

- **The device keeps a record of the deletion** (`departed`): the text, the place it left, and the place that has the copy it counts on.
- **An unsent deletion is canceled** when the pull before it finds the query live nowhere. Nothing was lost, and the query stays where it was.
- **An accepted deletion is checked by the next pass,** which starts right after the answer. If a place that pass pulled has the query, the record goes. If none has, the device puts the text back where it was, or in My Queries when that place takes no writes or is gone, and tells the person (`came_back`).
- **A place counts only when that pass pulled it to the end and could read it.** One that is locked, hidden, in conflict or not reached is unknown, so the record waits. A team that is gone for good is empty, so the wait ends.
- **For My Queries in iCloud, the core's iCloud engine answers.** `QueryCarrier` joins it and the service. It holds what iCloud agreed on after the engine's last pass that ended well. The next pass takes that back before it writes anything, so a query the pass removes never reads as one the person deleted here. An accepted deletion needs an answer from a pass that began after it.
- **With personal sync off, this computer answers for itself.** What the last iCloud pass agreed on still counts: when iCloud is on again, its next pass applies what was deleted there meanwhile. So a deletion that relies on such a copy is watched until then. A query iCloud's zone deleted reads as gone, not as deleted here, also once My Queries are off in iCloud's categories. So does one TablePro Sync deleted before the person turned it off, whatever an older iCloud file says of it. A TablePro Sync pull notes each query it takes off before the store does (`pending_bases`), so one that was stopped before its commit counts too. The next pull that reads My Queries to the end clears the note. An iCloud file that owes a refill, or that a pass left between a store write and its commit, says nothing.
- **This rests on commit order, not on revisions.** Of the devices that deleted a copy, the one whose deletion commits last pulls after all the others, so it finds every place empty. Revisions can't say who was last: `holdScope` takes the account's row `for key share`, which doesn't block itself, so two scopes of one person can commit in another order than their revisions.
- **Putting back never writes over a copy.** If another copy of the same id arrived in My Queries first and says something else, this device's goes beside it under a new id. Two devices that both put a query back delete nothing.
- **The record holds up nothing.** A new move of the query can start, and the record then follows it. It ends when the person deletes the query on this device.
- **It lasts a restart and stays with its account.** It is in that account's own library file. Signing out deletes that file, and so does signing in to another account, which sweeps the files of all others. Both first put a query that left My Queries, and whose deletion isn't checked yet, back there. The text of a team's query isn't kept: My Queries can go up to whoever signs in next.

### Editing in place

An editor sends the copy it opened with the edited one. A field the edit left alone keeps what a teammate made of it since. A field both changed is the usual conflict ([0051](0051-sync-protocol-and-record-rules.md)).

A save can find the query gone from the vault:

- **Deleted there, and nowhere else on this device:** an edit of the content opens Keep Mine or Keep Theirs, as 0051 says for an edit against a deletion.
- **In another place this device reads,** as after a move: the save is refused with `item_gone` and writes nothing. The app still has the text and can save it as a new query. An item this device publishes, that My Queries still has and no other team does, is under one id in both by design, so its deletion asks.
- **Deleted here, and not sent yet,** or only its order or folder changed: refused the same way.
- **Saved offline and sent after the query moved:** there is nobody left to refuse, so it asks. Keep Mine saves the text in the vault under a new id, since the moved query has the old one. A published item as above keeps its id. One that My Queries no longer has keeps it too, but is no longer published, so publishing everything leaves it alone.

A device that can't read the new place, or hasn't pulled it yet, sees a deletion, so Keep Mine there brings the old id back.

While a conflict is open, an edit of a field it asks about is refused, and so is any edit of an item one side deleted. The conflict holds the only copy of what the person wrote before. Its other fields can still be edited.

A save writes its questions in the library first and in the state file after. The next save, answer or pass finishes an interrupted one before it does anything else.

### Publishing everything

The old call stays until the Mac and Windows screens use moves, and goes with its `published` and `claims` lists. Until then it leaves out every item that was moving when it was called or has begun since, and every item a move put in that vault (`moved_in`). The answer names both kinds (`left_out`), so it can name an item whose move is over, which the list of moves no longer has. A move takes its item off the `published` and `claims` lists of every vault, so no publish from that device removes it. An app with its own list of queries leaves out the ones still moving too.

## What this changes in earlier records

| Where | Change |
|---|---|
| 0051, Scopes | A team can have several scopes |
| 0056, Teams | A vault's roster and key are its own, and version 1 of a vault after the first comes from its creator |
| 0152, New teams | "Only the owner can create the keys" is for the first vault |

## Consequences

- A person with access to three vaults holds three keys, and losing a computer owes three rotations. The number of vaults per team is limited for that reason.
- A crash can leave a query in both places, never in none.
- Two devices that move one query at the same time can leave it in two places, or bring it back twice with two notices. A query that someone deleted on purpose right after a move can come back once, with a notice.
- A query is still lost when every other copy was deleted and the device whose deletion went up last never syncs again. The same goes for a query that left a vault, when the person signs out or signs in to another account before the next pass. The server could close both by refusing to delete the last copy of an id that a person can reach.
- Signing out, or signing in to another account, doesn't wait for My Queries: when a put-back fails there, as on a full disk, it's logged and the text is gone.
- An older app on another computer can remove a moved query: if it published that query before, its next publish finds the personal copy gone and deletes the team's. That ends when nobody runs a build with the old call.
- A person can end up with a query in both places and has to delete one. That is the price of never deleting a copy someone else changed.
- Moving a query out doesn't make people forget it.

## Alternatives considered

- **A row with only the source's digest.** It can't tell a copy the move wrote from one that was there, or a teammate's edit from its own, so an undo or a refusal deletes other people's work.
- **A new scope type, or a `vault_` prefix.** Shipped builds leave out a scope they can't parse, and would drop the key rotations they owe it without a word.
- **Permissions per folder under one key.** The server would have to enforce who reads what, and it can't see folders.
- **Several keys in one scope.** Every record would need a key id, and rosters would part from scopes.
- **A vault as a team under a team.** It brings billing, seats and invitations.
- **Sealed vault names.** A person without the key yet couldn't tell which vault they wait for.
- **A move made by the server.** It would have to read a sealed item to seal it under another key.
