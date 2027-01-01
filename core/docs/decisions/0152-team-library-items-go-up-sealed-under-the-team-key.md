# 0152: Team Library items go up sealed under the team key, and turning it on is one way

- **Status**: Accepted; amends 0044, 0051, 0052, 0054, 0056, 0064, 0079, 0080, 0100, 0105, 0112 and 0114; who creates a team's keys amended by 0157; the library's state per vault amended by 0160; what a restart deletes and what stays readable amended by 0161
- **Date**: 2026-12-26

## Context

- [0114](0114-personal-records-go-up-sealed-under-the-personal-key-and-only-a-team-s-changes-wait-for-approval.md) sealed personal records and left every team scope in plaintext. The server reads a team's connections, folders and queries in full. Team passwords are already sealed under the team key, TK ([0056](0056-end-to-end-keys-per-account-and-device.md), [0079](0079-team-connection-secrets-go-up-sealed-with-a-publish-and-open-at-use.md)).
- The server needs little of what it reads. It checks a folder's and a query's name and SQL and scans for secret keys. The portal's library page, the 0.88 facade and `/v1` serve the fields. Conflicts are merged by the apps.
- 0.88 Macs use the facade, older ones `/v1`, and 0.89 builds use `/v2/sync` with plaintext team records. All three are in use, so existing teams need a way over.

On 2026-12-26 the maintainer decided:

1. Any member with the server's help can forge an item, since records carry no writer signature. Accepted for now; signatures are planned separately.
2. A self-hosted install may set "Encrypt new teams" and "Require encryption". Nothing forbids encryption.
3. Monthly dumps with old plaintext expire within 366 days, and we publish that. The library data in the old site's archive and in the `manual/` backups is deleted after the release, not before.

## Decision

A team library item goes to the server as 0114's sealed record, under TK and the team scope. A deletion is a sealed write. A team is `off`, `sealing` or `sealed`; it only moves forward, and only its owner starts it, from an app. A sealed marker record tells each device that the team is sealed, and a device that opened it never again sends that team plaintext, whatever the server says. Apps that cannot read sealed items lose the team until they update. The server keeps ids, sizes, times and authors, and no field of an item.

## How it works

Where this ADR is silent, 0114's rules for a personal record hold for a sealed team record, with TK for PK and the team for the account.

### Which records

- **Sealed kinds:** every kind of a team scope but `key.*` and `secret_envelope`. Today `library_connection`, `library_folder` and `library_query`, plus `library_state` (The marker). This ADR calls the first three, and any kind added later, items.
- **Not sealed again:** `secret_envelope` is already under TK and keeps its format, rules and unsealed deletes. `key.*` are signed objects the server reads.
- **Record ids stay as they are:** the id the team stores, byte for byte and in its case ([0052](0052-synced-records-have-canonical-ids.md), Team scope). They are UUIDs that name nothing, and envelopes point at them. There is no wire id. `id_case_collision` stays.
- **Parents are sealed.** `parent_client_id`, `folder_client_id` and `connection_client_id` are fields like any other.

### The sealed record

- **Body.** `fields` holds exactly `suite` (`tp1`), `kv` (the TK version), `nonce` (12 bytes) and `ct` (ciphertext and 16-byte tag), encoded as in 0051, Key object bodies.
- **Scope bytes.** `scope = LP("team") || LP(<the team's UUID, 16 bytes>)` (0056, Encoding).
- **Subkey.** `HKDF-SHA256(salt = none, IKM = TK_kv, info = LP("tablepro/v1/record-key") || LP("tp1") || LP(origin) || scope || LP(kind) || LP(record id), L = 32)`.
- **AAD.** `LP("tablepro/v1/record") || LP("tp1") || LP(origin) || scope || LP(kind) || LP(record id) || u32(kv)`.
- **Plaintext.** `{"v": 1, "id": <record id>, "rv": <revision>, "fields": <object>}`, or `{"v": 1, "id": <record id>, "rv": <revision>, "deleted": true}`. `id` equals the record id byte for byte, else `keys.mismatch`. `rv` is 1 to 2^31-1 and counts within one `kv`; the revision is the pair (`kv`, `rv`).
- **Labels.** They are 0114's. The scope type keeps a team record apart from a personal one.
- **Size.** 1 MiB for the sealed body, so about 760 KiB of plaintext. The facade's 256 KiB no longer applies.
- **Secret keys.** The server can no longer scan for them. The writer strips them (0051, What syncs), and a reader refuses a plaintext that holds one at any depth: `keys.encoding`.
- **Unknown members** of an item go back up with it, also when the item comes back after a deletion: the floor of a deleted item keeps the last fields.

### The marker

- **Record.** Kind `library_state`, record id `state`, sealed as above, with `fields` `{"state": "sealed"}`. It is written when sealing starts and says the same from then on; how far the conversion got is the server's state, not the marker's. The kind is reserved: outside a team scope it is `kind_not_in_scope`. A marker with `deleted`, or another `state`, is `keys.encoding`.
- **The pin.** Any `sealed_floors` row of the team is the device's pin, the marker's or an item's:
  - one that holds only `sent` counts too, so a lost or refused answer to the marker leaves the device that wrote it pinned;
  - a device served sealed items but no marker is pinned by the first item it takes;
  - it is committed before any store takes what the page opened. A crash in between then leaves no opened item on a device that would send it as plaintext;
  - it survives everything that drops the team's other rows: the team leaving the scopes body, a lost seat, Sign Out, a sign-in to another account. Otherwise a server could drop the team, list it again as `off` and get plaintext.
- **What a pinned device does,** whatever the scopes body says:
  - it never sends the team an unsealed item or an item delete;
  - it takes no unsealed item. The copy is held by id as `keys.encoding`, and the store keeps what it has.
- **A device with no pin yet** follows the scopes body where that is stricter: once it says `sealing` or `sealed`, the device takes an unsealed item only when tag and fields equal the base it holds, and holds any other. No honest flow needs more, since the owner seals each item for everyone. Otherwise a server could plant items in the clear by keeping the marker back.
- **Order.** With no word from the scopes body, unsealed items at a place before the marker's in a delta are taken as today, and none after it. In a snapshot that holds a marker that opens, every unsealed item is held, wherever it stands. An honest server takes no unsealed write after the marker, so this holds back only what is not converted yet.
- **During the conversion,** a device that was up to date has every item. A new device, one that takes a snapshot, or one that missed an edit from right before the start shows each such item once it is converted. Until then the app says how many items the device waits for.
- **An edit to an item whose unsealed copy is held** waits for the sealed copy, then merges against it.
- **Who writes it:**
  - the start call (Turning it on);
  - in a team created `sealed`, the device that publishes first, as the first change of that push. A device whose role writes and that finds no marker in a `sealed` team writes it before anything else;
  - an approved device of the owner, after a team key restart (Keys over time).
- **A forged marker** can only make a team stricter, so any holder's copy counts.

### Writing

- An item is sealed at push time under the newest TK version the device holds. An edit made offline waits as today and is sealed when it goes up.
- `rv` is the floor's plus one under the floor's `kv`, and 1 under a newer version or with no floor.
- Every write sends the whole record: `patch` is the sealed body, on the stored `base_tag`, or with none for a create.
- A deletion is the sealed deletion at the next revision.
- **A connection's envelopes** live as long as the team has the connection.
  - Any device that writes the library deletes them once the team took the connection's deletion, sealed or not. That deletion is the only evidence: a connection that is held, contested or only missing on the device proves nothing. So one whose deletion the team refuses or contests keeps its passwords, and what a cut push, a lost answer or a kill left over goes with the next push of any such device.
  - The only other deletion is the person's clear of one secret, on a connection the device has.
  - A connection that comes back ends the deletions a device still owed its envelopes. The device that brings it back seals them again, so a deletion another device already sent meets a newer copy. Until the connection has gone up, a pulled deletion of an envelope leaves the device's copy, which can be the last one.
  - A publish names its connections before its first pass, and that pass ends no removal of theirs that another device left half sent. The person is asked next, and the envelopes follow the answer.
  - A publish that moves a connection the team deleted since the person saw it seals the secrets again for the new destination, from the copy the device showed, or from the earlier save the person is still asked about.
  - A device drops its copy of the password when it pulls the end of a removal. While its person is saving that connection, or is asked about it, the copy waits beside the store: Keep Mine sends it back, and Keep Theirs or a clear drops it. A password a teammate cleared before the removal leaves no copy, and a save that asks nothing drops its copies as it ends.
  - The copy also tells a password this device only brought back from one the person set. If the team got a newer password after the removal, a password that is only the old one gives way to it. When this device's person keeps the connection at another place than the team has it, the newer password is sealed for the place they keep. The copy stays until the question is answered and the team has the connection again.
  - Once a teammate brought the connection back, Keep Mine sends the password the team has at that moment, unless the person set one. If the team has none, neither does the connection. If the connection is removed a second time, the copy of the first removal goes, also when the device hears only of the second deletion: one at a later revision of the same epoch than the deletion it holds. It goes too when the first removal's deletion of the password never came here and the team wrote the password again since, which its version tells, or had none left at the second removal.
  - **A password still to go up when the place changes.** The place is what the envelope's `dest` names.
    - While a teammate's move waits for approval here, or after the person refused it, the password waits too. It stays sealed for the connection as this device has it, so it opens here, and it does not go up. One the person typed is sealed again when they approve only some of the values, or approve one while a question about another member of the connection is open.
    - A pull that replaces or clears the team's envelope while another waits here keeps the one before beside the store, as the last value both sides had. With the team's first password, that is none. The first one kept stands until the device's own went up, which a later pull tells too when the answer was lost, or until the connection is removed.
    - When a removal comes, a password here that is still the last agreed one, and that this device sees the team cleared or replaced before the removal, gives way: to the team's last, sealed for the place the person keeps, or to none.
    - Keep Mine over another member of the connection leaves a password that opens here until the move is answered. One for a tunnel a teammate turned off waits with that change and then goes, and a policy's deletion is no clear.
    - Once the place here and the team's are one, three values settle it. A value here that is still the last agreed one was not typed, so the team's wins, a clear included, and is the agreed one from then on. When the team's is still the last agreed one, or the team has none, only the place moved, so the typed one goes up. When both changed, the one sealed for that place wins, the device's first. When neither is, the device's goes up too, after either choice over another member of the connection.
    - The winner is sealed again for that place when it was not sealed for it. That happens as the person answers the review, offline too, and again before each push.
    - A device seals only for the place its own copy of the connection names, which each value of a pull reaches through approval, and only when the team's copy will name the same one. A save here that moved the connection and named no password is no word on where a waiting one goes, also once the team took the move or password sync was turned off and on, and neither is Keep Theirs over the place itself for the password of the side turned down. An envelope sealed for any other place does not go up, and neither does one for a connection or a move the server refused. One that is still the last agreed value does not go up over what the team has since, also when this device could not seal the winner.
  - A connection's removal drops every copy of its password on each device that pulls it, one a policy deleted earlier included.
  - A save writes its items, their sealed passwords and the questions it raises to the Team Library's file in one write. The questions go to the state file after it, and the next pass or answer writes those an app that died left there. A password is never sealed again afterwards from what is left of a save.
  - Removing a connection the person is still asked about answers the question as Keep Theirs does. That device then ends the removal itself, its kept copies included.
  - Once every device has dropped its copy, a connection that comes back has no password, and the app asks for it.
  - They need no encryption, so they also go up while an empty team waits for its owner to turn encryption on. While a rotation is due they wait, as every envelope write does.
- **An edit of an item the team still has in the clear** waits while the review asks about a value the server changed in it, or after the person refused one. Sealed with the edit, that value would go to everyone in the person's name. The conversion asks the owner about the item first.
- Push order stays 0075's: live writes first, then deletions of queries, folders and connections.
- Nothing goes up from a device that does not hold the current TK, or while the team is `rotation_due`. The edits stay on the device.
- `key_version_stale`: pull, merge, seal again. A lost answer is settled by the digest in the floor's `sent` (0114, Writing).

### Reading

1. **It opens** under TK at its `kv`, through the rings for an older version, and passes the checks above. A copy that does not open is held by id. One that waits only for a key is tried again when the key arrives, as an envelope is.
2. **Its key version.** This differs from 0114, since a team's writer and the person who rotates are different people:
   - in a delta, a copy counts only under the version in force at its place in the revision order (0056, Rollback, In order);
   - in a snapshot, a copy counts under any version up to the newest.
   - a copy that doesn't count is held, and the device keeps its own. An edit goes up over a held copy that never opened, that is under a version below the one in force, or that is older than the floor. Nobody loses anything they could have read, and one bad copy doesn't block the item for ever.
   - a copy that opens under a version past the one in force at its place is a teammate's newer one this device can't place yet. It is held as one that waits for its key, and stays so when the version's record arrives. An edit or a deletion of it waits, the next snapshot judges the copy, and a member both changed becomes a question.
3. **Its revision** against the floor's: above is taken, equal and the same changes nothing, below is refused as `keys.stale`.
4. **A write-back** of a refused older copy, of a record a snapshot leaves out, or over a server tombstone, needs 0114's vouching and a role that writes. Vouching: the device wrote the copy, or took it under the newest TK version it holds.
5. **Equal revision, another value.** Only a restore or a dishonest server makes this. A device that wrote its copy opens a conflict on every differing member, since taking its own would overwrite a teammate unasked. Any other device takes the served copy, and so does one whose floor has no fields (On the device).
6. **A server tombstone** (`user`) deletes a local item only when the device holds no floor for it. With a floor it deletes nothing.
7. **The first sealed copy** of an item the device holds only unsealed merges against the base the device last agreed on. Sealing proves nothing about what an item held before it.

**No resealing after a rotation.** An item stays under its version until its next edit, as team envelopes do (0056, Old data).

### Conflicts

- The server still never merges. It takes a write on the matching tag or answers `conflict` with no fields.
- The merge is 0044's team rule on the opened plaintext, with the floor's copy as the common copy. A field one side changed merges, a field both changed waits for Keep Mine or Keep Theirs. Over a connection brought back, or a save over an open question, there is no common copy. A field only one side has then waits with the ones that differ.
- An edit against a sealed deletion is a conflict too, as against a tombstone today. 0114's silent revival is for personal records only. Keep Mine writes the live record at the next revision.
- **The question stays open when a teammate adds the item back.** The team's copy then waits whole for the review, sealed or not, and until the answer only the conflict has this device's side. Each later copy or deletion merges against that side. One that differs from it in no member both have ends the question, and this device's edit goes up. Keep Theirs takes back a refusal of the waiting copy: the review asks again, since the item lands only whole.
- Approval of a changed destination ([0082](0082-a-team-conflict-decides-the-members-it-contests.md), [0085](0085-the-device-s-own-value-outlives-a-review-a-deletion-it-keeps-and-a-group-a-pull-deletes.md)) stays, and so does an envelope's wait for its connection's conflict ([0080](0080-team-secrets-follow-their-connection-s-conflict-and-an-edit-names-what-it-changes.md)).

### Keys over time

- **A member not confirmed** opens no item. The core gives the app an empty list, no approval, no conflict and no secret of the team, and the problem `sync.team_library.not_confirmed`, or `no_team_key` when the team has no key yet. The app shows "Waiting for an owner or admin to confirm you" in place of the items. Copies it took before sealing are hidden too, since they no longer update; the store keeps them and any unsent edit, and shows them again once the person is confirmed.
- **A license key sign-in** can write no key object, so it never holds TK. The app offers Sign In… ([0112](0112-a-license-key-s-sign-in-says-so-and-the-account-sign-in-replaces-it.md)).
- **A removal** marks the team `rotation_due`, which now holds items back as well as envelopes. The removed person keeps what they read. Any holder's device rotates on its next roster read (0056), unless a removal review still has to choose.
- **The owner loses their keys.** Recovery works as before. After a reset, an admin who holds TK confirms them again. If only an editor or member holds it, the owner makes that person an admin first.
- **A sole holder.** The app asks an owner who is the only holder to confirm a second admin.
- **A restart** (0056, No holder left; [0064](0064-a-team-restart-waits-for-a-word-comparison-and-the-sync-lanes-readings-are-settled.md)) has no ring when nobody holds the old key. The owner's device then writes the marker under the new version, whether the team is `sealing` or `sealed`, and after it every item its store holds, at `rv` 1. A conversion goes on under the new version. It first shows how many stored rows changed since its own copies, which are lost. Rows with no local copy cannot be opened and stay until the owner confirms removing them, as sealed deletions at `rv` 1. With no local copy the library is gone. Another computer of the owner can still hold a removed item from before the restart. It takes that deletion as a conflict, so the person keeps the item or lets it go. While a device holds the restart for comparison, it syncs no item.

### On the device

- `sealed_floors` gains rows for team scopes, with the same columns.
- **When a team leaves the scopes body,** and at Sign Out, its other rows go, but each floor stays with `kv`, `rv`, `wrote` false and `deleted`. Only `fields` and `sent` are dropped, and a row that held only `sent` stays empty, as a pin. Otherwise a server could leave the team out of one scopes body and list it again with older or deleted items. The rows keep ids and counters, and nothing an item said.
- **A sign-in to another account** leaves the last account's state file with those rows alone, once the person has chosen Move my data or Start empty. A file with no such row goes whole, as before, and so does one that does not verify.
- **A copy that does not count** never takes the place of a hold that keeps an item out of the store, as one that waits for approval. The hold's reason is what says that the item's absence is no deletion made here. A copy that waits for a key does take its place, and the base goes with it, so the item comes back as new.
- **A key that stopped or ended on the device** (0056) leaves the items it can open on screen, and edits wait. `access` says which. A stopped key clears by its cause ([0062](0062-a-stopped-scope-records-why-it-stopped.md)): its signer's device sends it again after a restore, or an owner or admin who held the version the device stopped at confirms it again. An ended one takes no new key there, so the owner creates a new team (0056, After a restore).
- **A next version behind an open alert** (0056, Pins), on its signer or on someone who confirmed them on the way, holds edits the same way, though the row stays `ok`. `access` says `restart_held` when the version starts the key over and `compare_words` for any other, to a member without the current key too. Comparing the words and accepting the key is what moves it. A record its signer didn't sign says neither. The device holds the edits back itself, since a server restored from a backup made before that version takes them again. For the same reason it doesn't rotate the team's key, confirm a member or start the key over meanwhile: such a server would take another version in that place, and the key would end on every device that has the first. The rotation after a removal waits too, and this device seals nothing under the team's key meanwhile. After a restore the wait has no end if whoever wrote the next version never comes back (0056, Teams, A version a backup missed). The items stay readable, and moving a query to a new vault works meanwhile, since that vault's key comes from the accounts in it and not from the old key. The old vault keeps its copy, as the deletion waits with the other edits. In a team that isn't encrypted its passwords wait, and so does a connection whose new password does. Such a connection also waits once the key stopped or ended, and the publish of one whose key ended says `key_ended`, since that password never goes up. It goes up once the person clears the password, if the team has none. If the team has one, the person discards the edit and makes it again without the password. A clear of the team's password with nothing else waiting sends the connection and says in `secrets_left_out` that the password stayed.
- **A pull killed between the stores' write and its commit** leaves the store ahead of the base and the floor. The page writes what it is about to agree on first, as `pending_bases` (0064), and the next pull merges against that while the store still holds it.
- **A store in refill** takes a floor's copy as it takes a served one: a changed destination waits for approval.
- **When the team comes back,** a copy above or equal to such a floor is taken with its fields, and one below is refused as always. The device cannot write back a copy it has no fields for, so a refused item is missing here until a teammate's device writes it back.
- **State file format 5,** with no new table and a migration that changes none, so a format 4 build sees a newer file.
- **The oldest reader** ([0105](0105-the-state-file-names-its-oldest-reader-and-a-slow-or-limited-link-still-syncs.md)) stays 4 until the file holds a row of `sealed_floors` for a team, and is 5 from the transaction that stores the first one. A format 4 build would ignore the pin and could send plaintext. With no such row it has nothing to lose, so going back to the version before keeps syncing.
- **It never goes back to 4:** not when the row goes, and not for a file a development build named 5 with no such row. A copy of the file carries the number its rows had.
- `team_library.json` keeps opened items as readable JSON, as today.

### What the server checks, stores and serves

- **State.** Kept with the team, not with its scope row, which exists only from the first write. A team push and every state change take the same locks, so one push is judged under one state.
- **Header.** `TablePro-Sealed-Library: 1`, on every `/v2/sync` call, says that this build follows this ADR: it reads sealed items and runs the team key steps (rotation, `key.member`, marks) for sealed teams. Every build of the core that has these rules sends it, whether or not its app has a Team Library, so iOS sends it, and Linux once it syncs. The server keeps on the device row whether the last call carried it.
- **An app with no Team Library** pulls a team's scope for its key objects and the marker, and keeps the pin. It opens, stores and sends no item. When a later version gets a Team Library, it reads the scope as a snapshot, as a kind turned on does (0054, Rules for both providers).
- **Capability.** `GET /v2/sync/scopes` lists `sealed_library`.
- **Scopes body.** A team scope gains `"library": {"state": "off" | "sealing" | "sealed"}`, plus `"required_after": <RFC 3339 time>` when the install sets one. While turning on is closed for a team by a server setting, an `off` team has no `library` member. A state a build does not know reads as `sealing`: it seals its items and writes no marker.
- **Item writes in a `sealing` or `sealed` team** need a DPoP proof from an approved device and an interactive sign-in, else 403 `device_not_approved` or `interactive_sign_in_required` for the whole push. 0051 asked only for the bearer and the seat. Pulls, and an `off` team, still do.
- **A push racing the start call.** The server cannot know before its transaction whether a push needs a proof. So it verifies a proof whenever one is sent, reads the team's state under the lock, and judges there:
  - no header and the team is not `off`: 404 `not_found` for the push;
  - else a change that is not a sealed body: `sealed_required` for that change, proof or not. The app pulls, meets the marker and seals the edit;
  - else a sealed body with no valid proof: the whole push is 403.
- **Current apps send a proof on every team push** when they hold device keys, `off` teams included.
- **Checks per change** on a sealed kind, in this order. The first four are in the order the server has today:

| Check | Code |
|---|---|
| Syntax of the kind, then of the id | `bad_kind`, `bad_record_id` |
| A reserved kind outside its scopes | `kind_not_in_scope` |
| The id form of a reserved kind; for `library_state`, anything but `state` | `bad_record_id` |
| The gates, and a role that does not write | `policy`, `role` |
| Team is `off`, and the change is a sealed body, a `library_state` write or has `convert` | `library_not_sealed` |
| Team is `off`, `required_after` has passed, and the change is not a delete | `sealed_required` |
| Team is not `off`, and the change is a delete, or its `patch` is not exactly a sealed body | `sealed_required` |
| `library_state` from a writer it does not take, or `convert` outside its rule (Turning it on) | `role` |
| `rotation_due` | `rotation_due` |
| `kv` below or above the current version | `key_version_stale`, `key_version_unknown` |
| The writer's account does not hold the current version | `role` |
| The tag, the id's case, and the depth, NUL, secret key and size rules | As in 0051 |

- **Writers of `library_state` by push:** the owner, or any role that writes while the team is `sealed` and stores no marker. Others get `role`.
- **Whole replacement.** A sealed write replaces `fields` whole. It is never patched onto a stored plaintext row or a tombstone's fields, or old names would survive in the row. The tag must still match.
- **What it reads:** `kv`. Not whether a write is a deletion.
- **Audit.** `library.changed` keeps its counts. A sealed deletion counts as an update.

### Turning it on

**Who.** The team's owner, from the Mac or Windows app: an approved device, an interactive sign-in and a fresh step-up. Never the portal, which holds no keys.

**`GET /v2/sync/scopes/{team}/library`**, owner only, with a DPoP proof:

```json
{
  "state": "off",
  "unsealed": 42,
  "blockers": ["not_holder", "rotation_due", "stopped"],
  "people": [
    {
      "account": "acct_…",
      "reasons": ["no_keys", "not_confirmed", "license_key", "old_app"],
      "devices": [{"device": "dev_…", "name": "…", "platform": "macos", "app_version": "0.88.0", "last_seen_at": "…"}]
    }
  ]
}
```

- `unsealed` counts the live rows still to convert. While `off`, that is every live item.
- **`sealed_from`** comes with `sealing` only, here and in the start call's answer: `{"state": "sealing", "sealed_from": 1234, …}`. It is the revision the team's scope was at when sealing started. A row is still to convert when it is live, its revision is at or below `sealed_from`, and its kind is an item's. Its shape does not matter: a row stored while the team was `off` can look exactly like a sealed one. The number changes when a restore leads to a second start, so the app reads it on every pass and stores it nowhere.
- `blockers` must be fixed: the caller's account does not hold the current TK, a rotation is due, or a device reports a stopped key.
- `people` lists members with a seat who would lose the library, and `reasons` why: no `key.member`, no wrap of the current TK, only license key sign-ins, or a device on an old app. Someone with no `key.member` gets `no_keys` alone. `devices` lists the old-app devices.
- A device counts as `old_app` when it is a `tablepro` device on `macos` or `windows`, not revoked, seen in the last 30 days, and its last call carried no header. iOS and Linux have no Team Library to lose and do not count.
- The app adds to `people` anyone its own roster shows as waiting for a confirmation, since the server's list may leave them out.
- The app adds what only it knows, and will not start with them: unsent edits, open conflicts, and items too large to seal. A team whose encryption a restore took back holds its unsent edits until it is on again, so there they do not count.
- An owner with no seat gets 403 `seat_required` from both paths, as from the rest of `/v2/sync`.

**`POST /v2/sync/scopes/{team}/library/seal`**, owner only, with a DPoP proof and a fresh step-up:

```json
{"marker": {"suite": "tp1", "kv": 3, "nonce": "…", "ct": "…"}, "acknowledged": ["acct_…"]}
```

- The server works the readiness out again. A blocker, a marker under another version than the team's current one, or a person with a reason who is not in `acknowledged`, is 409 `library_not_ready`. The app sends `acknowledged` for Turn On Anyway. A hard stop would let one forgotten laptop block the team.
- In one transaction it writes the marker, over a stored one when a restore left it, and sets `sealing`. The answer is 200 `{"state": "sealing", "sealed_from": …}`, or `{"state": "sealed"}` with nothing to convert. The marker's write shows in the audit log as `library.changed` with the source `sync`.
- The app pins itself only once the server took the start. After a lost answer the next pass finds the team `sealing` and the person resumes.
- It takes no `Idempotency-Key`. On a team already `sealing` or `sealed` it writes nothing and answers the state.
- The server mails the people it listed, where mail is set up. Their old apps cannot say why the team vanished.
- Both paths answer 404 `not_found` to anyone but the owner, and for an `off` team while a server setting keeps turning on closed. Closing it leaves a team that is `sealing` or `sealed` alone. On a self-hosted install it is open by default.

**Conversion.**

- **Reading.** A pinned device holds unsealed items, so the job reads them itself: a snapshot pull of its own, with no cursor, that changes neither the store nor the scope's cursor. What it reads is only sealed or shown.
- **What the server's word is worth.** `sealed_from` says which rows the server wants, never what may go up unasked. The rules below decide that, and a server that lies about the number gets nothing but questions for the owner.
- **Without asking,** it converts a row only when the owner's own library lists the item with exactly the served fields, compared as JSON values, but for the two differences below. The device also has to have taken it by an ordinary pull before its pin: tag and fields equal the base it keeps (`BaseRow`). And no value of it may wait in the owner's review or stand refused there.
- **Why the base is not enough.** The tag proves nothing: the server makes it, and could serve other SQL under the same one. A pull also leaves a base for what it keeps out of the library: a kind it does not know, one of two ids that differ only in case, a new connection or a changed destination that waits for approval or was refused.
- **Every other row still to convert** is listed for the owner with everything it sets, a secret's value left out: Keep converts it, Remove writes a sealed deletion over it. A row with the form of a sealed one that does not open is listed too, or the conversion would never end. That covers everything a pull held back, content that differs from what this device has, a member a team drops on pull such as startup commands, an edit that landed just before the start, a second device with no copy of its own, and items a server added so that the owner's app would seal them for everyone. The conversion waits for the answer, which counts only for the copy that was shown: it names the kind, id, tag and content by their digest, and a row that changed since is asked about again.
- **A row the device holds a floor for** goes up as the device's sealed copy, a deletion included, at the next revision and without `convert`, whether or not the device vouches for it, since the owner asked.
- **A floor with no fields,** left when the team left this device or at Sign Out (On the device), has no copy to send unless it is a deletion. Its row is listed for Keep or Remove.
- A converted row goes up as a sealed write with `"convert": true` on the change, on its tag. Its revision follows Writing: 1 with no floor, and the floor's next with one, or devices that hold the item would refuse it as `keys.stale`. At most 100 records or 3 MiB a push.
- **Keep** seals the fields as the server served them, which are the ones the list shows. It decides for the team alone: a value that waits for approval on the owner's device goes on waiting there, and a refused one stays refused. An approval given while the list waits settles the item instead.
- **An item of a kind this build does not know** may be kept or removed, by its members.
- **Two ids that differ only in case.** The one the owner's library already had converts as any other. The other may only be removed, which leaves the connection's envelopes alone, since those name it without case. When the library had neither, one has to be removed before the other may be kept. Once one is removed, every device takes the other, also one that held it for its id.
- `convert` is taken only from an approved device of the owner, while `sealing`, over a stored unsealed live row. The row keeps `updated_by`, `updated_device` and `updated_at`, and gets a new version, revision and tag. Only the owner may send it because it hides who wrote the ciphertext.
- A teammate's edit in between is a `conflict`. It lands above `sealed_from`, so the next read finds nothing to convert there.
- **A refusal stands until the person resumes.** An item the server or a limit refused is listed with the server's word, and nothing sends it again by itself. Resume tries it once more, since a full quota passes. An edit of the item settles it, and so does Remove. For an item with a secret under a refused name only Remove does: an edit keeps a member the app does not know, so it is refused as well.
- **Two differences don't ask.** A served `localOnly`, when it is a plain boolean at the top of a connection: Macs up to 0.92 publish it, every device drops it on pull, and it only says how the writer's own computer keeps the connection. And a member teams drop that only the owner's own copy sets, as startup commands: it never went up. A dropped member the server does serve, as startup commands from an older Mac, is asked about, since the owner's app never showed it.
- **It always ends.** A pass goes on by itself only after a push that applied a row. A row this run already sent is never sent again: when the server asks for one, or answers a row's write with `conflict` three times, or counts rows it does not serve on three reads, the job stops with `sync.team_library.conversion_stalled`, and only the person's Resume starts it again. A server that keeps raising `sealed_from` gets one more copy of a row for each time they do. A new epoch in the middle starts the count again, three times a run, since a restored server lost those rows honestly.
- **Done is what the rows say.** Once the server calls the team `sealed`, the device reads the rows once more. With one still in the clear the job fails with `sync.team_library.left_in_the_clear`, and only the person's next try looks again.
- **The app's claim comes from the state file.** In a `sealed` team each device counts the items it was served unsealed, and those it knows from before with no sealed copy since. The app says "End-to-end encrypted" only at none, for every role and after a restart too.

**Completion.** In the transaction of the start call or push that leaves no row to convert, the server:

1. clears `fields` on the team's unsealed tombstones, with no new revision;
2. removes `name` and `folder_name` from `metadata` of the team's `library.changed` audit events, and of no other action;
3. sets `sealed`.

The app role may only select and insert audit events, so step 2 needs a function that runs as the table's owner, as `forget_audit_account` does.

**Resuming.** The rows are the progress. After a quit, a crash or Pause, any approved device of the owner converts what is left, by the same rules, once the person resumes there. Keep and Remove are asked again. Two devices at once are safe: one write per row lands and the other is a `conflict`. Teammates on new apps keep working meanwhile.

**States.** `off` to `sealing` to `sealed`, or created `sealed`. There is no way back and no call for one: a server that could ask for plaintext again is the attack.

### Apps that cannot read sealed items

In a `sealing` or `sealed` team:

| Caller | Answer | What it shows |
|---|---|---|
| `/v2/sync` with no header | The team is not in the scopes body, and its paths answer 404 `not_found`, key objects included | 0.89 removes the team once nothing is unsent, and gets it back after an update |
| Facade pull | 410 `library_sealed` | 0.88 keeps its last copy, since only 403 and 404 drop it |
| Facade push | 503 `library_sealed` | 0.88 keeps its unsent edits. On a 410 it would delete them |
| `/v1` | 403 `library_sealed`, "Update TablePro to open this team's library." | The message |
| Portal item list and item delete | 409 `library_sealed` | Not called: the page shows counts, last change and state |

This replaces the single 410 in 0051, The facade, Retirement, for pushes too: a retired facade answers pushes 503.

The body of an old app's write still reaches the server before it is refused.

**Key rotations from an old app.** A device removal, a recovery or a replace rotates the account's keys, and then owes each team a rotation without the members the person marked ([0100](0100-an-account-rotation-owes-its-teams-until-each-is-rotated-without-the-members-it-marked.md)). An old app cannot see a sealed team: its step reads `not_found` as "left the team" and drops the marks, while the server has set `rotation_due`, which holds every item write. So:

- **The server refuses that rotation.** A change set with a `key.account` of kind 1, or a next version of kind 0, from a caller with no `TablePro-Sealed-Library` header is refused with `library_sealed` for the whole push, while the account holds the current key of a team that is `sealing` or `sealed`: 503 for a set with a `key.account` of kind 1, a recovery key replace, and 403 for the rest. A reset's activation, `key.account` of kind 2 or 3, is refused the same way: it marks the same teams `rotation_due`, and an old app cannot send them its new `key.member`. A genesis, a reset's proposal, a cancel and an approval are not refused.
- **It must refuse the whole request.** Released builds read a refused change as final and throw the rotation away. A whole-request error keeps a removal, a recovery or an activation, its marks included, and sends it again on each pass. After the update the same flow applies and rotates the teams. An activation stays built the same way, and has 7 days after `held_until` to apply (0056, Reset).
- **A replace needs the 503.** On a first push refused with a 4xx the app drops the new keys ([0102](0102-a-removal-reads-the-server-s-rows-and-an-unanswered-key-change-is-queued.md)), and the person would hold a recovery key that never applies. A 5xx reads as unanswered: the replace is queued, and each pass sends the same objects until they apply. Until then the old recovery key stays the account's. While it waits, the app's whole sync runs on its retry backoff, so its other changes can go up to 15 minutes late. The 503 carries no `Retry-After`.
- **The stolen computer is cut off anyway.** Removing its device row is a call of its own that comes first (0056, Removing a device, step 1). It is never refused for this, and from then on the honest server answers that computer `device_removed`. Until the rotation applies, a dishonest server could still give it what is written meanwhile, as before the recovery key is typed.
- **Telling the person.** An old app shows only that the server refused and that it will try again, or that a new recovery key takes effect later. So the server mails them "Update TablePro to finish changing your keys", once per change set, and the portal's device page says the same.
- This holds on every platform. A build from before this ADR is an old app here, on an iPhone too, although it has no Team Library to lose.

### New teams

- **Later, by a server setting,** a new team is created `sealed`. Its first publish takes two pushes, since a key change set refuses other records:
  1. the owner's app runs Create Team Keys: `key.member`, TK version 1 and its wrap. The app calls it, since a step-up needs a screen; a publish in the core creates no key;
  2. the marker, then the items. If the app stops between the two, the next device that writes sends the marker.
- **Only the owner can create the keys.** The server takes version 1 from no one else. Until then every publish waits as `sync.team_library.no_team_key`. The owner is offered Create Team Keys, anyone else reads "Ask the owner of this team to create its keys."
- **Until then, or where an install turned "Encrypt new teams" off,** a new team starts `off`. Old apps can use it unencrypted.
- **A current app never starts a plaintext library.** When the scopes body gives a team state `off` and the device's caught-up pull holds no live item, it does not publish: `sync.team_library.encryption_off`. It asks the owner to turn encryption on, which completes at once with nothing to convert.
- **Once an old app has put items in,** it is an ordinary unencrypted team. Current apps show "Not encrypted" there, and the owner can turn it on.

### Servers without it, and restores

- With a server that lists no `sealed_library`, or a team with no `library` member, an unpinned device syncs plaintext as today and shows "Not encrypted".
- **A pinned device never does.** With no capability it reports `sync.server_too_old` for the team. With no `library` member or with `off`, it sends the team no item and reports `sync.team_library.sealing_undone`. It keeps its copies.
- **A restore from before sealing** gives exactly that state. The owner's app offers to turn it on again: the start call carries the marker at the floor's next revision, so pinned devices take it. Items the device holds a floor with a copy for, or a deletion, go up as its sealed copies over what the restore brought back. One that differs from the sealed copy and was written in a later epoch, or where the epochs cannot tell, was edited since: it is asked about as `Changed`, with the served values, and Keep takes those. The sealed copy can carry a destination the owner refused on this computer, since it is what the team already had; their refusal stands here. Every other unsealed row waits for Keep or Remove, since no device can tell an old app's new item from one the server made up. The sheet says that this happens after a restore, and to ask the server's admin if there was none.
- **A restore from during sealing** resumes. One from after sealing is 0114's: floors decide.
- **Items nobody sends back.** A device sends back on its own only a copy it vouches for. After a restore that follows a rotation, a copy written by someone who has left has no such device. The app lists, to an owner or admin, the items its store holds that the server lacks or serves older and that it does not vouch for, with **Send Again**. That sends them as the person's own edit, at the next revision.

### Several scopes of one team

The server may give a team more scopes than its first. Each is a team scope of its own: its key, its holders, its items and its marker are apart from the others', and nothing in this ADR reads across two of them.

- **Two optional members** of a team scope in the scopes body (0051). `team` is the TypeID of the team that owns the scope, and `name` what the app calls it. Today's server sends `team` with the scope's own id and no `name`.
- **Missing or odd reads as missing:** a `team` that is no team's TypeID or is the scope's own id, and a `name` that is no text, is blank, holds a control character or is past 200 characters. The scope is then its own team, as before, and the rest of the body still counts.
- **Kept in the state file** in `team_scopes`, so a start offline still has them, and replaced by each scopes body. They are the server's words: no key, pin or check reads them.
- **In the app** a scope the profile does not name takes `name`, and its people's names come from the member list of `team`. The profile's name wins where it has one.

### Company servers

Under **Server > Sync**, owners and admins of the install get:

- **Encrypt new teams,** on by default. It comes with teams created `sealed`, not before. Off while computers are still being updated.
- **Require encryption,** with a date. Owners of unencrypted teams are asked to turn it on. After the date, unsealed item writes to an `off` team are refused, deletes not included: `sealed_required` on `/v2/sync`, 503 on the facade, 403 on `/v1`, both `library_sealed`. Pulls go on.
  - **An app with no `TablePro-Sealed-Library` header** gets 404 for the whole push after the date instead. Released builds keep a change's own refusal as final and would never send the edit again.
  - **An app with it** keeps the edit waiting, says `sync.team_library.encryption_off`, and sends it again on each pass: as it is once the requirement is lifted, sealed once the owner turned encryption on. A `sealed_required` or `library_not_sealed` an older build stored does not hold the edit back either. The owner's own edits that wait for this do not stop the start.

Neither setting changes a team that is `sealing` or `sealed`, and an app never lowers protection because of one. Each change is audited. There is no "forbid": it would be a downgrade switch, and an admin who must read queries already controls the endpoints.

Admins lose reading items in the database and portal, deleting one item in the portal, deleted items' names in the audit log, and any recovery of a library whose key nobody holds. They keep members, roles, team deletion, counts, who changed which kind and when, backups, and the **Saved passwords** switch.

### What stays readable

- Kind, record id, `kv`, padded size, author, device, times and version of every item, and the team's state.
- Which connections have a password, an SSH password or a TOTP secret: an envelope's id names its connection.
- Whose connection it was. A publish keeps the saved connection's id, and that person's own envelopes carry the same UUID.
- A count per kind. It includes sealed deletions, which the server cannot tell from live items, so the portal and admin show an upper bound. A 128-byte padded body hints at a deletion.
- Share links, a separate feature.

**Where old plaintext remains** after completion:

- point-in-time backups, about 5 weeks; nightly dumps, 31 days; monthly dumps, 366 days. We hold their keys;
- `manual/` dumps and the old site's archive, until they are deleted (Context, decision 3);
- members' computers, and copies old apps keep.

### What we may say

> Team Library is end-to-end encrypted. Connection names, servers and queries are locked on your computer, and only teammates you confirm can open them. We can't.

- Next to it: "We still see how many items there are, their size, when they change and who changed them. Teams from before [version] turn it on themselves."
- Only once new teams are created `sealed`, so that it is true for what people buy.
- Never: zero knowledge, audited, "we see nothing", that a removed teammate loses what they saw, or that share links are covered.

The threats are in the [sync threat model](../security/sync-threat-model.md).

### Errors

| Code | Side | When |
|---|---|---|
| `keys.open`, `keys.encoding`, `keys.mismatch`, `keys.stale` | client | As in 0114, plus: an unsealed item after the marker, a secret-named key, a bad marker (`keys.encoding`) |
| `sync.server_too_old` | client | A pinned team on a server that lists no `sealed_library` |
| `sync.team_library.sealing_undone` | client | A pinned team the server says is `off`, or gives no state for |
| `sync.team_library.encryption_off` | client | A first publish to an empty `off` team, or an edit the server takes only from an encrypted one |
| `sync.team_library.no_team_key` | client | An item write in a `sealed` team with no TK version 1 |
| `sync.team_library.not_owner` | client | A call around turning on, or a restart's preview or clean-up, by anyone but the owner |
| `sync.team_library.not_ready` | client | A start with a blocker, or the server's `library_not_ready` |
| `sync.team_library.encryption_unavailable` | client | A start on a server without encrypted libraries, or while it keeps turning on closed |
| `sync.team_library.conversion_stalled` | client | The server asks for a row this run already sealed, or a row's write never lands |
| `sync.team_library.left_in_the_clear` | client | The server calls the team `sealed` and still serves a live item in the clear |
| `sync.team_library.key_stopped`, `sync.team_library.key_ended` | client | An item write on a device whose team key stopped, waits for words to be compared (`compare_words`), or ended (0056) |
| `sync.team_library.item_unreadable` | client | An item edit on a device that holds the team key and can't open the team's copy of that item, as after a stop it came out of past the version that copy is under (0051, Account keys after a restore). The edit or deletion waits. One whose copy opens and only waits for its place (Reading, 2) has no code, since the next pass finds it |
| `sync.team_library.not_confirmed` | client | An item write from a device that does not hold TK |
| `sync.team_library.not_writable` | client | An unsent item edit of an account whose role no longer writes |
| `sync.team_library.rotation_due` | client | An item write while the team is `rotation_due`, as for envelopes today |
| `sealed_required` | server, per change | An item delete or a body that is not sealed in a `sealing` or `sealed` team, or after `required_after` |
| `library_not_sealed` | server, per change | A sealed body, marker or `convert` in an `off` team |
| `library_not_ready` | server, 409 | The start call with a blocker, a person not acknowledged, or a marker under another key version |
| `library_sealed` | server, 403, 409, 410 or 503 | The old paths, the portal's item calls, and an account rotation or a reset's activation from an app with no header: 503 for a recovery key replace, else 403 |

## Tests that pin it

- **`tablepro-keys`,** `core/crates/keys/vectors/team_records.json`: known answers for a live team record and a deletion; a wrong team, kind, id, id case or `kv` is `keys.open`; a plaintext `id` that differs is `keys.mismatch`; `records.json` does not change.
- **`tablepro-sync`:**
  - a replayed, swapped, moved or rewritten item is held and the store keeps its value;
  - a pinned device sends no plaintext when the server says `off`, lists no capability, or drops the team and lists it again;
  - a marker with a lost or refused answer, a sealed item with no marker, and a crash right after the store took a page each leave the device pinned;
  - a sign-in to another account keeps the pins and nothing an item said;
  - a connection that waits whole for approval is not deleted for the team when the server serves a copy that does not count, and a refill lands no destination that waits for approval;
  - a member not confirmed is given no item, approval, conflict or secret, and gets them back once confirmed;
  - a team left out of one scopes body and listed again with older, or deleted, items: the older copies are refused, on a device that signed out and in too;
  - a new device, or one that lags at the start, holds the unsealed items it did not have, in a snapshot and in a delta, and shows them once converted;
  - an edit made before a rotation lands after it in a delta; one slipped in after is refused; a snapshot takes older versions but nothing below a floor;
  - no item is resealed after a rotation;
  - two editors on different fields both land, on one field a conflict opens; an edit against a sealed deletion is a conflict;
  - unknown members survive an edit, and a deletion the person answers with their own copy; a lost answer is settled; an offline edit goes up under the newest key;
  - a server tombstone deletes only an item with no floor, also with no capability listed;
  - conversion asks about a row the device did not take before its pin, one of an unknown kind, one whose id differs from another's only in case, a new connection and a changed destination the owner refused or has not answered, and Keep leaves their review as it was;
  - conversion asks about one served with other fields under the same tag and one whose floor has no fields, seals the last above its floor, removes one the owner declines, resumes after a kill at each step and on a second device, and meets a teammate's edit;
  - an answer to Keep or Remove counts for no other copy; a row that only looks sealed is asked about; rows a server adds in the middle are never sealed unasked;
  - a server that raises `sealed_from` without end gets each row once and then a stop;
  - two devices of the owner converting at once leave each row sealed once;
  - a device with no pin takes no new unsealed item once the scopes body says `sealing` or `sealed`;
  - turning on again after a restore: pinned devices take the marker, floors go up, other rows wait for the owner;
  - turning on again asks about an item edited in the clear after the restore, and an item whose case twin the owner removed goes on everywhere;
  - a `sealed` team with items in the clear, of an unknown kind too, says so on every device, after a restart too;
  - a restore in the middle of a conversion sends its rows again, and a team called `sealed` with a row in the clear is not done;
  - a connection's envelopes stay while its deletion is refused, by the owner's Remove and by an ordinary one;
  - they go once it is taken, whatever is cut, lost or killed in between, though the remover never returns, and with the last item of a team that is not encrypted;
  - a connection a teammate adds again or keeps has its password on every device, also with the password's deletion on its way or pulled before the connection went up;
  - so has one a teammate publishes, or had an edit waiting for, after the remover's app died between the two deletions, moved to another server too, and neither is left when the team stands by the removal;
  - one saved again before the first save's question is answered has it too, two saves at once included;
  - one saved before the teammate's computer heard that the removal had ended has it when they pick Keep Mine, and no computer has a copy after Keep Theirs or a clear;
  - one a teammate set after the removal stays when this device picks Keep Mine, unless the person set one in that save;
  - one the person set goes to no teammate's later one where this device knew of none of the team's;
  - Keep Mine over a connection added back sends the password the team has then, also one set, cleared or moved after it came back, and after a second removal the team's last;
  - a question over a removed connection the teammate added back outlives their next rename, move, password, removal and return, and a refill, with the edit and its password;
  - one a cut push left behind goes over none a teammate set for a later move;
  - one typed before a teammate's move opens here while the move waits and after a refusal, goes up with none of them, and follows the move to the approved place, offline too, only once every value of it is answered, and whichever of the move and a question about the name is answered first;
  - a new one whose push is cut follows the place a teammate's Keep Mine gave the connection, once its person approves that;
  - a move that leaves the password alone puts no old one over a teammate's new one, their next one or their clear, also when a removal follows the clear, and two moves at once leave one that opens at the place both make, whichever of the review and a question about the name is answered first;
  - one typed again after a push whose answer was lost goes over the one that push sent, and one for a move the server refuses waits here;
  - after a removal, a return and a second removal pulled as one, Keep Mine sends none but what the person set, also when the first removal was only half sent;
  - no device has a copy after a removal made while password sync was off;
  - one whose app died in a save that moved the connection opens for the new server, whether the save asked anything or not;
  - a password a teammate cleared before the removal does not come back with Keep Mine, and a save that asks nothing leaves no copy;
  - one removed while its question is open leaves no password and no copy, though no other computer returns;
  - an edit never seals a value of the server's that the owner refused or was not asked about yet;
  - a removal after a restart is a conflict on the owner's other computer that holds the item;
  - a pull killed before its commit opens no conflict with the next edit, leaves nothing listed as unsent, and ends the open conflicts it settled and no other;
  - Send Again after a restore that follows a rotation;
  - an edit, a new item and a new connection the server takes only encrypted wait, and go up once the requirement is lifted or the owner turned encryption on, after a restart too and after a refusal an older build stored;
  - a plaintext edit that races the start call comes back `sealed_required` and goes up sealed;
  - a restart with and without a local copy, and during a conversion;
  - a format 4 file opens in format 5 with its rows, and names 4 as its oldest reader until a team's first row in `sealed_floors`, then 5: after a restart, after the row is gone and in a copy put back;
  - a pass, a publish and every other kind of row leave it at 4.
- **Server,** in tablepro-cloud:
  - every row of the check table, and that no old key survives a sealed write;
  - each readiness reason, with iOS and Linux devices not counted; only the owner starts and converts; a conversion keeps author and time;
  - completion clears tombstone fields and audit names, and leaves another action's `name`;
  - an account rotation, and a reset's activation, with no header is refused whole while the account holds a sealed team's key, a replace with 503 and the rest with 403, and applies when sent again with it; the device row removal before it applies;
  - `required_after` refuses plaintext writes and takes deletes;
  - the recorded 0.88 and `/v1` answers; `off` teams unchanged; a setting never changes a sealed team.

## What changes elsewhere

| Where | Now |
|---|---|
| 0044, Consequences and Conflict rules | The operator cannot read a sealed team's items. The field merge is unchanged |
| 0051, What the server reads | Of an item in a `sealing` or `sealed` team, `kv` only |
| 0051, Keys on the wire, "Team scopes" | Item writes in a sealed team need DPoP, an approved device and an interactive sign-in |
| 0051, The facade, Retirement | Pulls 410, pushes 503 |
| 0052, Team scope | The kind `library_state` with the one id `state` |
| 0054, the state file | Team rows in `sealed_floors`, format 5, oldest reader 5 from the first of them |
| 0056, Teams | `rotation_due` holds items too; a member not confirmed reads none |
| 0064, A restart is held | "Plaintext team records still sync" is for `off` teams only |
| 0079 | In a sealed team nothing is published without TK, where a publish left only the secrets out |
| 0100, A team step is done | `not_found` no longer hides a sealed team: the server refuses the rotation that would owe it |
| 0112 | A license key sign-in gets no items of a sealed team |
| 0114, Which records; The floor and the mark | Team scopes are sealed by this ADR, and write floors |

Their Status lines say so.

## Consequences

- Everyone in a team needs a recovery key and a confirmation before they see anything.
- The portal can no longer show, search or delete items.
- A key nobody holds means a lost library, apart from the owner's local copy.
- A removed member with the server's help can plant an item in a forced snapshot, under any version they held. It can replace an item that was not edited since the rotation, also on a device that holds it, since nothing is resealed. A changed destination waits for approval; changed SQL does not.
- "Last changed by" is the server's word.
- Someone on an old app who removes a computer has to update before the keys change. The computer loses access at once.
- Someone who replaces their recovery key on an old app has to update before the new one works. They keep the old one until then.
- An old app can still owe a team a rotation from before the team was sealed, when someone else rotated it since. It drops those marks.
- A device that comes back to a team misses an item the server serves older, until a teammate's device writes it back.
- Turning "Encrypt new teams" off helps teams on old apps only, since a current app starts no plaintext library.

## Alternatives considered

- **A second key for items.** It would need a second confirmation per person, for the same readers.
- **Reseal after a rotation.** It hides nothing already read, and every rotation would rewrite the library.
- **Keyed record ids, as 0114's.** Team ids name nothing, and envelopes and stored libraries point at them.
- **Decrypt in the portal.** The server would send the code that handles the keys.
- **Turn it on for every team at once.** Members with no confirmed key would lose the library with no warning.
- **A way to turn it off.** It is the downgrade the marker exists to stop.
- **Keep old apps on a frozen copy.** An old host is worse than a missing one, where we can choose.
- **Writer signatures now.** They would close the forging gap. A signature can come later as a kind of its own (0114, Signed team changes).
