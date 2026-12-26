# 0114: Personal records go up sealed whole under the personal key, and only a team's changes wait for approval

- **Status**: Accepted; supersedes the approval of a person's own changes in 0044 and 0054; amends 0044, 0051, 0052, 0054, 0056, 0061, 0075, 0076, 0085, 0091 and 0107; the Mac's check of an editor's read secrets and of the published SSH route amended by 0116; a secret a landing took out, kept marked until its record points there again, amended by 0117; a password kept off sync, when its connection changes between a server and a file, amended by 0150; team scopes, sealed and with floors, amended by 0152
- **Date**: 2026-12-02

## Context

- TablePro Sync keeps every personal record but secrets and history as plaintext JSON in `sync_records.fields` ([0051](0051-sync-protocol-and-record-rules.md):53). The operator can read and write it (threat model, What is protected). Nothing seals or signs it, and the server checks no field of it (0051:99-103).
- [0044](0044-sync-through-one-service-run-by-us-or-on-premises.md) answered that with approval: an approval-required change waits for the person on each device, "their own edits included" (0044:155, :341), and on iCloud too ([0054](0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md):67, :311). The check compares values only, so a server can write the same values a device would, and "Your other devices changed these" is a claim the core cannot back.
- The prompt asks a person to approve their own work on every device. The hold also leaks: iOS and the previous stable apply iCloud pulls with no approval ([0075](0075-the-downgrade-mirror-record-rules-and-team-library-readings-are-settled.md)).
- 1Password, Bitwarden's `DataEnvelope`, WhatsApp's app state and Standard Notes seal the whole item under a key only the person's devices hold, and apply changes from those devices with no prompt. Scarlata et al. (ePrint 2026/058) list what goes wrong when sealing is partial: ciphertext moved between fields or items, no binding of a ciphertext to its record, old ciphertext served again, deletions the server makes, and conflicts the server settles.

On 2026-12-02 the maintainer decided:

1. On TablePro Sync every personal record is end-to-end encrypted whole under the account's personal key (PK, [0056](0056-end-to-end-keys-per-account-and-device.md)). The server cannot read or change any field. A change from the person's own devices applies with no approval.
2. On iCloud a pulled change applies on pull again, as 0.88 did. The Apple ID is the boundary.
3. Team Library keeps per-device approval of approval-required fields. Naming who changed a team record goes to 0.90.
4. No compatibility for TablePro Sync personal data, which only betas use: no plaintext path, no migration of server rows, no prompt for old apps. Team Library, which 0.88 and 0.89 Macs use through the facade, does not change.

Later the same day, on the review's open questions, he decided:

5. Residual risk 6 widened to records is accepted.
6. Personal record ids on TablePro Sync's wire are keyed in this release, so the server can neither read nor guess a name, `columnLayout` ids and favourite hashes included.
7. Secrets that never sync follow a pulled host or endpoint change, as on 0.88, accepted.
8. A fork stays part of the split-view risk.

## Decision

Every record of a personal data kind goes to the server as one AES-256-GCM ciphertext under PK, with a subkey and an AAD that bind it to its origin, account, kind, record id and key version, and a plaintext that holds the record's fields or a deletion and a revision the writing device sets. On the wire the record goes under a keyed id that names nothing. The server stores the sealed body, refuses anything else for those kinds, a delete included, and serves them only to clients that ask for sealed records. Each device keeps, per record, the key version and revision of the copy it holds, refuses an older copy, merges concurrent edits on the plaintext by 0051's field rules, and deletes a record only on a sealed deletion. Approval-required fields then wait only in a team scope; in the personal scope and on iCloud a pulled change applies on pull. The server drops the existing personal rows and devices upload again.

## How it works

### Which records

- **Sealed:** every kind of the personal scope that 0051 does not reserve. Today `connection`, `group`, `tag`, `ssh_profile`, `credential_profile`, `saved_query`, `saved_query_folder`, `favourite_table`, `favourite_database`, `table_folder`, `table_folder_item`, `connection_project` and the four `<platform>_settings` kinds, and any kind added later. This ADR calls them personal data kinds.
- **Not sealed:**
  - `key.*`: signed objects the server reads and checks (0056, What the server stores and checks). In tablepro-cloud the certificate, request and reset queries, the key rules and the device removal's released key devices read them.
  - `secret_envelope` and `history_entry`: already sealed under PK and HK (Secrets and history).
  - Every team scope: plaintext, as today (decision 3).
- **Visible on every row:** the scope, the kind and the record id, which the server needs to address, check and page a record. For a personal data kind that id is the wire id (Record ids on the wire), which names nothing.

### The sealed record

- **Body.** `fields` holds exactly `suite`, `kv`, `nonce` and `ct`, as an envelope's and a history entry's do (0051, Key object bodies): `kv` the PK version, `nonce` 12 random bytes, `ct` the ciphertext followed by its 16-byte tag.
- **Labels.** `tablepro/v1/record-key` and `tablepro/v1/record` join 0056's table.
- **Subkey.** `HKDF-SHA256(salt = none, IKM = PK_kv, info = LP("tablepro/v1/record-key") || LP("tp1") || LP(origin) || scope || LP(kind) || LP(wire id), L = 32)`, with `scope` the personal scope and its account (0056, Encoding), `kind` the wire name and `wire id` its text.
- **AAD.** `LP("tablepro/v1/record") || LP("tp1") || LP(origin) || scope || LP(kind) || LP(wire id) || u32(kv)`.
- **Plaintext.** `{"v": 1, "id": <local id>, "rv": <revision>, "fields": <object>}` for a live record, and `{"v": 1, "id": <local id>, "rv": <revision>, "deleted": true}` for a deletion. `id` is the record's 0052 id, which a reader checks against the wire id (Record ids on the wire). `fields` is the record as its wire schema in `tablepro-records` writes it, its move marker included (Moves). `rv` is a JSON integer from 1 to 2^31-1. It is padded on 0056's scale. A reader refuses what 0056's JSON plaintext rule refuses, a plaintext with both or neither of `fields` and `deleted`, and `deleted` other than `true`.
- **The revision is the pair (`kv`, `rv`),** ordered by `kv` first. `rv` counts from 1 within each PK version, so a copy under a newer version is newer than any copy under an older one.
- **`rv` sits in the plaintext.** The tag covers the plaintext as it covers the AAD, so a server can change `rv` in neither place. Outside the clear body it keeps the four-member body the server already parses for envelopes and history, and it tells the server nothing its own `version` does not.
- **What each part stops.**
  - The subkey and the AAD: a ciphertext moved to another record, kind, account, install or key version (ePrint 2026/058's field swapping; Trail of Bits' TOB-OBSYNC-10). The `id` check: a body sealed for one local id served under another's wire id.
  - The tag: an edit of any field.
  - The revision and the floor (Reading): an older copy served again (ePrint 2026/058's transaction replay).
  - The deletion inside the plaintext: a deletion the server makes.
- **What the server sees:** the kind, the wire id, `kv`, the padded size, and when and from which device row each write came (0051, `updated_by`, `updated_device`), so how many records of each kind there are. Not the fields, the local id, `rv` or whether a write is a deletion, though a 64-byte padded body hints at one.
- **Size.** 0051's 1 MiB limit holds for the sealed body as the server measures it. Base64 and the padding put the largest record that fits at about 760 KiB of plaintext; a larger one stays on the device with 0051's notice.
- **Nonce budget.** Each subkey encrypts one record under one PK version, once per edit or re-seal on any device, far below SP 800-38D's 2^32 (0056, Keys).

### Record ids on the wire

- **Two ids.** A personal record keeps the id [0052](0052-synced-records-have-canonical-ids.md) gives it, its local id, everywhere on the device: its store, iCloud's record names, the ids of its envelopes and the state file's rows. Only TablePro Sync's wire carries another, its wire id, for a personal data kind.
- **The id key.** `NK = HKDF-SHA256(salt = none, IKM = PK_root, info = LP("tablepro/v1/record-id") || LP("tp1") || LP(origin) || scope, L = 32)`. `PK_root` is the PK version with `start` 1 that the current version descends from through the rings: version 1, or the first version after a kind 3 reset (0056, Version record). Every device that holds the current PK reaches it by walking the rings down (0056, Ring), so the id key needs no key object, wrap or server rule of its own.
- **The wire id.** `~` followed by the 52 Base32 symbols (0056, Encoding) of `HMAC-SHA256(NK, LP(kind) || LP(local id))`, 53 bytes. Two devices that hold one local id, as two that favourite the same table do, compute one wire id and meet on one record, as they meet on one local id today. No 0052 id of a personal data kind starts with `~`, so a wire id never equals a local id.
- **Stable across rotations.** A removal, a recovery, a replace and a kind 2 reset move PK on with a ring and keep its root, so no record changes its wire id. A kind 3 reset starts a new root and so new wire ids, when the server has deleted the personal records and the resetting device creates each again (Keys over time).
- **Bound to the ciphertext.** The subkey and the AAD take the wire id, and the plaintext holds the local id as `id`. A reader refuses, as `keys.mismatch`, a copy whose `id` does not give its wire id under NK.
- **The mapping.** The engine keeps local ids in its rows, as today. The service transport sends each personal data kind under its wire id and maps a pulled copy back through its opened `id`. `sealed_ids`, a sync table in the standard shape, maps each wire id this device computed or opened to its kind and local id, with the root it was computed under, so a tombstone, a push answer or a held copy that names only a wire id finds its record. A new root drops the rows of the old one. A copy that does not open is held under its wire id.
- **What keeps a readable id.** The key kinds, which the server's key rules read by id; `secret_envelope`, whose id the server checks and which names its parent by local id: a UUID for every parent kind that syncs a secret today, and the `ai` category for an AI key, which no app syncs yet (0076); `history_entry`, whose id is a random UUID; and every team scope (decision 3).
- **What a removed device keeps.** A device that ever held PK can derive NK, so a removed one, with the server's help, can name the wire ids of the records it knew and test guessed names for later ones, until a kind 3 reset. That falls in the class of Residual risk 6, accepted on 2026-12-02.

### Writing

- A device seals at push time under the newest PK version it holds, as history does (0056, Writing). No ciphertext is kept.
- A sealed write is built from the store's copy, with each member the store cannot hold (0054, Rules for both providers) taken from the floor row's fields (The floor and the mark). So an absence the server shows, a snapshot that leaves the record out, a conflict with no stored copy or a policy tombstone, never drops a field from what the device seals next.
- `rv` is the floor's `rv` plus one when the write is under the floor's `kv`, and 1 under a newer version or for a record with no floor. A record at `rv` 2^31-1 under the newest version takes no write until the next PK version; only a device that holds the current PK can bring it there.
- A deletion is a write: the sealed deletion at the next revision, as a patch on the stored tag. The client never sends a delete of a personal data kind, and the record stays a live sealed row on the server, as tombstones stay (0051, Tombstones).
- A content edit against a sealed deletion revives the record at the next revision. A placement-only edit lets the deletion stand (0051, Conflict rules).
- A retry seals again under a new nonce, as history pushes do ([0105](0105-the-state-file-names-its-oldest-reader-and-a-slow-or-limited-link-still-syncs.md)). A write refused as `key_version_stale` seals again once the pull has brought the new version, as an envelope does (0051, Conflict rules).
- The `applied` answer writes the base and the floor, at the `kv` and `rv` sent, in one commit. Before a write goes up, its floor row records it as sent: its `kv`, `rv` and the SHA-256 of its plaintext, in the commit that writes the outbox row. When the answer is lost, a pulled copy at that revision whose plaintext has that digest is this device's write, so the floor takes it with `wrote` set, as 0054 settles a lost answer by the next pull; nothing the server says about the writer counts.
- Nothing personal goes up from a device that cannot seal: locked, not approved, or stopped on its personal key. Its records wait, as history entries do.

### Reading

A pulled copy of a personal data kind is opened before it settles, as a history entry is. In order:

1. **It opens.** It opens under PK at its `kv`, through the rings for an older version (0056, Ring), and its `id` gives its wire id (Record ids on the wire). A copy that does not open, whose `id` does not match, or whose `fields` is not a sealed body, is held under its wire id as unreadable and never applied (0054, Rules for both providers). A device that cannot open yet holds it as it holds an envelope.
2. **Its key version.**
   - For a record the device holds a floor for, it counts only under the newest PK version the device holds, unless it is the device's own copy: the floor's revision and the same copy, or the write the floor records as sent (Writing), at its revision and digest. That holds in a delta page and in a snapshot, so once a device has taken a rotation, a removed device's older key cannot replace a record it holds, wherever the server puts the copy in the order.
   - For a record with no floor, it counts in a delta page only under the PK version in force at its place in the revision order, as an envelope does (0056, Rollback, In order), and in a snapshot, once the snapshot's key objects apply (0054, A pass), under any version up to the newest.
   - A copy refused here is held by id until the server serves another. While it is held the device does not re-seal that record. A change the person makes to it goes up on the served tag at a revision above the held copy's, and drops it.
3. **Its revision,** (`kv`, `rv`) against the floor's (`kv_f`, `rv_f`):
   - above: taken. It settles by the field merge (0051, Conflict rules) against the floor's copy, the device's last authenticated copy, which stays when an absence the server shows drops the base, and the floor moves to it. A device that missed revisions takes the newest it is served and needs none of those between.
   - equal, and the same as the floor's copy (both deletions, or equal fields compared as JSON values): no change. The device keeps the served tag.
   - equal, with another value: two writes over the same copy, which only a restore or a server that took both makes. Neither is the common copy, so they do not merge, and 0051's rules on an edit against a deletion cannot apply, since no common copy says which fields changed. The device keeps its own copy, and when it vouches for that copy (The floor and the mark) it writes it at its next revision on the served tag.
   - below: refused and held by id. When the device vouches for its own copy, it writes it back at its next revision on the served tag, as a refill pushes a write the server lost (0051, Restore), which also refills a restore nothing detected.
4. **A deletion.** A taken copy whose plaintext is a deletion deletes the store's record under the conflict rules. The floor stays, so an older live copy never brings the record back.

- **Two devices at once,** on an honest server: the second push meets `conflict` on its tag, pulls the first, merges against the base both started from and goes up at the next revision. A field only one side changed keeps that side's value, and a field both changed keeps the merging device's (0051:353), except in 0104's pass back from Off, which asks. The server orders the two pushes, so it decides which of two edits the person made at about the same time is merged last.
- **A fork.** A server that takes two writes over one copy, or shows one device a later write of a branch it never saw, decides which branch stands. The floor only tells a later copy from an older one, not a successor from a sibling, so a device that takes the other branch's later copy merges it against a base that branch never had: edits made on its own branch since the fork can be lost, a field only that branch changed included, and a value it replaced can come back from the other branch. No value comes in that a device of the person did not write. This is Residual risk 2's split view, per record; an honest server serializes every write on its change tag and makes none.
- **A store in refill.** A store whose generation or write sequence says it was restored (0054, Store identity) takes a copy that passed steps 1 to 3 as the refill's rule has it, the pull winning: an equal copy repairs the store, and a newer one lands without merging the restored values as local edits. When no copy passes or none comes, the store takes the floor's copy before anything goes up, so a restored value never goes up as an edit or a write-back. The floor only decides which copies may count.
- **After a restore of the server.** For personal data kinds the floor decides, not the epoch: a refill merges a snapshot copy above the floor and writes the device's copy over one below it when the device vouches for its copy, whatever the cut says of the base. The cut only tells the device to take the snapshot (0051, Restore).
- **Server tombstones.** A `policy` tombstone keeps the device's copy, as 0051 has it. A `user` tombstone of a personal data kind, which no honest server writes since it refuses the delete, deletes nothing: the device keeps its copy, and writes it back at its next revision on the tombstone's tag when it vouches for that copy.
- **A record a snapshot leaves out** loses its base, as today. When the device vouches for its copy, it goes up again as a create, built as every sealed write is; otherwise it stays on the device. The floor row stays either way. A device deletes a personal record only on a sealed deletion that opens.

### Moves

- The floor row's fields keep a sealed record's move marker, which the store never holds, and every sealed write of the record carries it again inside the plaintext. 0051's rule that clients patch around the marker becomes, for personal data kinds, that they seal it again.
- A move to TablePro Sync sends each record under the wire id of its local id, so two devices that move meet on one record, and reads the marker from the opened plaintext. A move back to iCloud names each CloudKit record by the local id its opened copy carries.
- A move back to iCloud (0054, Back to iCloud) deletes on iCloud what a sealed deletion this device took names, where it read a `user` tombstone, and still asks the person to confirm the count.

### The floor and the mark

- **`sealed_floors`,** a sync table in 0105's standard shape. Its key is the scope, the kind and the record id; its columns are `kv` and `rv`, the revision of the copy the device last took or wrote, `wrote`, true when that copy is this device's own applied write, `deleted`, true when that copy is a deletion, `sent`, the revision and plaintext digest of a write that went up with no answer yet (Writing), and `fields`, the opened fields of the last live copy, its move marker included, which a deletion keeps so a content edit that revives the record still carries them. It is the device's last authenticated copy of the record and the ancestor every merge of it uses: written in the commit that writes the record's base, kept when a base is dropped or replaced, and never set from anything the server says outside a sealed copy that opens.
- **What a device resends on its own.** A device vouches for a copy it wrote (`wrote`), and for one it took under the newest PK version it holds. Writing a copy back, a fork, a server tombstone, a record a snapshot leaves out, a refill after a restore and a policy turned back on (0051, Restore and Policies) send only a copy the device vouches for, and re-sealing only one it wrote. Any copy goes up inside a change the person makes. A kind 3 reset and the clean break send every copy the device holds, trusting its store. This narrows how a removed device's copy travels (Keys over time); it does not stop it.
- **`sealed_ids`,** a sync table in the same shape: the wire id to kind, local id and root map (Record ids on the wire).
- **`sealed_marks`,** a sync table in the same shape, one row per scope: the personal scope started over for sealed records (The clean break). Its column is the server epoch it started in.
- **Where.** The personal scope of TablePro Sync files only. iCloud files and team scopes write neither.
- **Format.** Schema 4 adds the three tables and raises the oldest reader to 4 (0105), although standard-shape tables alone would keep it: an older build that opened the file would drop the floors and, with no header, upload records written after the clean break as plaintext creates that the server reads before it refuses them. A build before this one refuses the file with `sync.state.newer_format` and asks the person to update. 0.88 reads no state file (0054, The downgrade mirror).
- **Under the MAC, not the anchor.** The three tables are in the sync digest. A row per record in the anchor's checkpoint would grow it with the library (0054, Freshness). A stale file refills with the pull winning (0054, A stale file) and, with no floors, judges copies as a new device does. A restored file that lost its floors also loses which copies it wrote, so its start-over uploads what its store holds, a copy a removed device planted there included. That needs the planting and the lost file together.
- **Re-sealing.** A record whose floor's `kv` is below the newest PK version goes up again under the newest at `rv` 1, as [0076](0076-personal-envelopes-go-up-from-the-device-secret-store-and-land-on-the-record-they-were-sealed-for.md) seals secrets again after a rotation, only when the device wrote that copy itself and no copy refused for its key version is held for it. A kind the device does not know, or another platform's settings, is opened and sealed again as it is. A copy a device took stays under its version until its writer re-seals it or someone edits it; the rings keep it readable.

### Keys over time

- **Genesis first.** Nothing personal goes up before the account has PK (D6). The server answers a sealed write while the account has no personal version with `key_version_unknown` (0051).
- **Approval.** A device not approved reads no personal data kind (D8; 0051, Before approval). From its approval on, it opens what it is served.
- **Rotation,** after a removal, a recovery, a replace or a kind 2 reset: PK moves to its next version with a ring, so every copy stays readable, and each device re-seals the copies it wrote (The floor and the mark). From the rotation on, an honest server refuses writes under the old version (`key_version_stale`), a pull counts none at a place after it, and a device that took the rotation counts none for a record it holds.
- **What a rotation costs.** A write another device made under the older version just before the rotation, which this device meets only after it took the rotation, is held here until that device re-seals it. If the person edits the record here first, or that device never comes back, it does not land here.
- **A removed device** holds the older PK versions. With the server's help it can still put a copy under one of them into a snapshot for a record the receiving device holds no floor for, every record on a new device included. That is 0056's snapshot gap (threat model, Residual risk 6), which now covers records, and so a host, startup SQL or an AI setting, as well as secrets. A device that has not taken the rotation yet also takes what the server places before the rotation in its delta, as it does for envelopes (0056, Rollback): older state shown to a device that never saw newer.
  - Once taken, the copy is that device's data. It can reach the person's other devices through that device's writes: an edit the person makes, a change the device derives from it, such as 0107's handover of a deleted profile's settings to its connections, a kind 3 reset or a start-over. The resend rule (The floor and the mark) keeps the device from sending it back on its own, which narrows the path and does not close it.
  - It cannot directly replace a record on a device that holds it and has taken the rotation, and a `rv` it chooses ends at the next PK version.
- **Kind 3 reset.** The server deletes the personal records (0056, Reset). The resetting device keeps its store and creates each record it holds again under the new PK and the new root's wire ids, trusting its store as the clean break does. A device approved again afterwards takes those copies, which are under a newer version than any it holds, and merges its own.
- **Sign Out** erases the keys and leaves the floors and the mark with the file's other sync tables ([0107](0107-the-approval-queue-meets-the-store-s-copy-and-four-adapter-rules-are-settled.md)).

### What the server checks, stores and serves

- **Personal data kinds** take the check envelopes and history entries take (`sealedChanges` in tablepro-cloud), under the `personal` purpose:
  - a delete, or merged fields that are not exactly `suite` `tp1`, an integer `kv`, a 12-byte `nonce` and a `ct` whose length is a padded length plus the tag, all in canonical base64url, answers the new code `sealed_required`;
  - a `kv` other than the current personal version answers `key_version_stale` or `key_version_unknown`, as for envelopes (0051:42);
  - a record id other than `~` and 52 Base32 symbols answers `bad_record_id`, as an honest-server control;
  - every other rule of 0051 holds: the change tag, the 1 MiB limit, writers, policies and gates.
- **It stores** the sealed body in `fields`, with 0051's other columns as they are.
- **Clients ask for sealed records.** This build sends `TablePro-Sealed-Records: 1` on every `/v2/sync` call. From an approved device without it:
  - a personal scope pull serves every kind but the personal data kinds, so key objects and `secret_envelope` as before, and its cursor records that it was served without them. A later pull with the header on that cursor, or on one from before this release, gets `cursor_expired` and takes a snapshot (0051, Pull);
  - a push of a personal data kind answers `sealed_required`;
  - history and team scopes are served and taken as before.

  A device not approved reads the key kinds only, with or without it (0051, Before approval).
- **Rows that are not sealed.** A pull with the header serves no live personal data row whose `fields` is not a sealed body (tombstones, which carry no fields, are served as before), and a sealed create over such a row applies as over an absent record. So a plaintext row a task of the previous release writes during an upgrade, before or after the purge (The clean break), never reaches or blocks this build.
- **Capability.** `GET /v2/sync/scopes` lists `sealed_records` in `capabilities`. A client syncs personal data kinds only with a server that lists it. With another it sends none, takes none, and reports `sync.server_too_old` for the personal scope (0044, Version skew); key objects, history and team scopes sync as before.
- **What it reads** of a personal data kind: `kv`, as for envelopes. "No other field of any kind" (0051:103) holds for the rest.
- **What loses access: nothing.** In tablepro-cloud at main 4eeeeee6, nothing outside `/v2/sync` reads a personal record's fields. The portal shows only the sync switches, admin counts team rows by kind, `/v1`, the facade and the legacy import are team-only, and mail, search, audit and analytics read no sync record. The policy jobs, account deletion, the member purge and a kind 3 reset work on kinds and scopes, never on fields.

### Secrets and history stay as they are

- **Envelopes stay separate records.**
  - One envelope format serves the personal and team scopes, so 0076, [0077](0077-the-app-lands-every-synced-secret-it-names.md) and [0079](0079-team-connection-secrets-go-up-sealed-with-a-publish-and-open-at-use.md) stand except where this section says.
  - A secret never enters the record store, a base or the state file in the clear.
  - `passwordSync` turns secrets off apart from records (0051, Policies), which a secret inside the record could not.
- **A pulled destination does not take a stored secret.** The sealed destination (0056, At use) still binds a secret to where it may go. In the personal scope a destination change no longer waits for the person, so:
  - a pull that moves a record's destination away from the one its synced secrets were sealed for takes those secrets out of the device's store before the store takes the new destination. If the removal fails, the record does not land and the pull holds it, as a store refusal does. An envelope sealed for the new destination then lands after the record, as 0076 orders them;
  - a crash between the removal and the record's write leaves the old destination with no secret, which the next pull repairs from the envelope base; no moment shows the new destination with the old secret, so a connect at any point either uses a secret sealed for its destination or asks;
  - the envelope base still holds the old secret sealed for the old destination, so the diff reads it as held back, not deleted, and a pull that moves the destination back lands it again;
  - the adapter never seals a stored secret for a destination other than its base's unless the person changed the secret or the destination on this device;
  - a connection whose secret is held back asks for the password at connect, and an envelope for the new destination, or the person saving the secret here, ends the hold;
  - where the core resolves a synced secret for a connect, it checks the secret's sealed destination against the destination that connect dials (0056, At use), so a connect that read the old destination before a pull and asks for the secret after it gets nothing and asks.
- **Secrets kept only on the device** (an AI key, or a password while password sync is off) have no sealed destination and stay with their record, as on 0.88 with iCloud: a destination change from the person's own devices takes them along. On a device that holds no floor for such a record, a removed device's copy (Keys over time) can do the same.
- **An envelope that does not match** its record's destination waits as `awaiting_store` (0076) until a record and an envelope agree, never as an approval.
- **An envelope's floor moves when the server takes this device's copy.** The copy held (0056, Rollback, Per envelope) is one the device took from a pull or one it sent that the server applied, written in the commit that takes the answer. Sealing a copy moves nothing, so a re-seal that never goes up, as when the app quits after a rotation, leaves the server's copy opening, and a stored secret can still be compared with it.
- **A secret missing beside a restored record is no removal.** While a record's store holds a copy a restore left that the refill could not replace (`RefusedInRefill`), a secret its store does not hold and a record the store lost leave the envelope as the server holds it, neither sealed again nor deleted. Only a secret that differs from its envelope's goes up, sealed for where the record points. A kind that only owes its refill (0066, Per-kind refills) tells nothing, since a store the state never saw owes one too, and the refill runs in the pull before anything goes up.
- **An envelope follows its record's category.** A kind the person turns off keeps its records on the device (0054, Rules for both providers), and their secrets stay with them: while connections, SSH profiles or credential profiles are off, their envelopes neither go up, land nor read as deleted, with passwords on too. Turning the kind on reads them again in the snapshot that follows, as it reads the kind.
- **Envelope deletions stay unsealed.** A `user` tombstone of a personal envelope still deletes the device's copy of that secret, so a server can still make a device ask for a password again. It cannot redirect one.
- **History stays.** It is sealed under HK in its own scope and created once, so an older copy of an entry is the same entry. A deletion stays a server tombstone, so a server can still delete entries. Sealed history deletions need entries that can be written over, a change of their own.

### Approvals

- **Where a change waits.** An approval-required member (0044) waits only in a team scope. In the personal scope, on TablePro Sync and on iCloud, a pulled change applies on pull.
- **One switch.** A member's approval class waits only when its record's scope is a team: `Rule::of` in `core/crates/sync/src/adapters/fields.rs`, and the rule for a member no schema names in the same file. The service pull and the CloudKit fetch reach it through the same `approval::split_under` and `approval::gate`, so both change together. The field classes stay in `tablepro-records`, where the team schema and the device-only and dropped classes use them.
- **Team scopes** keep 0044, [0082](0082-a-team-conflict-decides-the-members-it-contests.md) and [0085](0085-the-device-s-own-value-outlives-a-review-a-deletion-it-keeps-and-a-group-a-pull-deletes.md) as they are: the review, its counts and the `NeedsApproval` phase.
- **Rows an earlier build left.** This build writes no personal approval row, so any it finds came from before. At the start of a pass, in one commit:
  - an iCloud file lands each personal value that waits and each record held whole for approval, as Approve does, and drops each refusal, so the value it kept goes up as the person's edit, as 0107 does for a Local only record set to sync again;
  - a TablePro Sync file drops its personal approval rows and held-whole rows and lands nothing, since a server that could write those values wrote them. The start-over sends the device's own (The clean break).
- **Kept on the Mac:** the connect-time consents for environment variable references and local credentials (`ConnectionApprovalStore`), which predate the engine (0054:68), and the per-device approval of a credential profile's password for a connection's destination (0056, Envelopes and history). They guard what a connection reads on this Mac, not what a pull brings.
- **The downgrade mirror** writes what the engine applied. Nothing waits on iCloud, so no record goes into `changes_held_for_unreadable` for approval, no type leaves `readable_record_types` for it, and no `prior/` copy is written (0075, items 1 and 2). The previous stable, which applies every pull, and the engine agree.

### The clean break

- **Server.** One migration deletes every record of every personal scope whose kind does not start with `key.`: the data kinds, `secret_envelope` and their tombstones, raising `purged_revision` so the horizon holds, as `DeleteRecords` does. History and team scopes stay. It ships in the server release that adds `sealed_required`, the header and the capability, before self-hosted v0.6.0. It opens no epoch, since a new epoch would refill every team and send the facade's Macs a new snapshot.
- **Devices start over.** On a TablePro Sync file, a pass that reads `sealed_records` while the personal scope has no `sealed_marks` row starts that scope over before it pushes, in one commit:
  - it drops the scope's `bases`, `pending_bases`, `held`, `deferred`, `refused`, `approvals` and `conflicts` rows of every kind but the key kinds, its `outbox` row and its cursor, so a refusal an earlier build kept holds nothing back;
  - it keeps the key tables, the key objects' bases, `standing` and the history scope;
  - it writes the mark.

  The pass then takes a snapshot, merges each sealed copy it finds with the store's copy by the conflict rules with no common copy, and sends the rest as creates, secrets sealed again from the device's store (0076).
- **Macs that moved to TablePro Sync on a beta** upload their library again. The first to upload creates each record, and the next merges against it field by field. Move markers go with the deleted rows, so a device that moves from iCloud later meets these copies with no marker ([0104](0104-a-move-with-no-zone-listing-meets-this-device-s-own-copy-and-a-stopped-move-back-can-be-kept.md)).
- **A build before this one** sends no header, so it pulls the personal scope's key objects and envelopes and no personal record, and leaves its local records and their bases as they are. Each personal data write and delete it sends answers `sealed_required`, which it keeps as refused (0066). The body still reaches the server: an edit made on such a build goes up in the clear and is refused, so the confidentiality this ADR gives covers what devices of this build write. Such a build never opens a state file this build wrote (The floor and the mark, Format). Its key objects, envelopes, history and team scopes keep working. 0.88 and older never reach the personal scope.
- **A server before this release** lists no `sealed_records`, and a device of this build syncs no personal data with it (Capability).
- **During an upgrade** with tasks of both releases serving, a task of the previous release serves any sealed row to an older build, which then reads it with its fields missing. Sealed rows exist only once a device of this build uploads. On the SaaS the deploy ends before this build ships; a self-hosted install that runs one app container has no overlap, and one that runs several replaces them all before its people update.

### Signed team changes, later (0.90)

- Not in this ADR's scope: team records stay plaintext and keep their approval.
- The format needs nothing now. A writer's signature can go up as a team kind of its own, which this build holds by id and sends back unchanged (0054, Rules for both providers). It cannot be a new member of a team record: a member no schema names waits for approval (0044), so this build would ask about it on every write.

### Errors

| Code | Side | When |
|---|---|---|
| `keys.open` | client | A sealed record whose tag fails: a changed field, or a body moved to another record, kind, account, origin or version |
| `keys.encoding` | client | A sealed body or plaintext that breaks the rules above |
| `keys.mismatch` | client | A plaintext `id` that does not give the copy's wire id |
| `keys.stale` | client | A copy under a key version it may not count under (Reading, 2), or below the floor |
| `sealed_required` | server, per change | A delete of a personal data kind, fields that are not a sealed body, or a push without `TablePro-Sealed-Records` |
| `sync.server_too_old` | client | For the personal scope, a server whose scopes body lists no `sealed_records` |

Each client code holds the copy by id and ends nothing else in the pass.

## Tests that pin it

- **`tablepro-keys`**, `core/crates/keys/vectors/records.json`:
  - known answers for the subkey, the AAD and the body of a live record and a deletion, with `rv` 1 and 2^31-1, on each side of every padding step 0056 lists;
  - known answers for NK and wire ids: a UUID id, a derived favourite id, a `columnLayout` id with percent-encoded names and an SQLite path, and a theme id, under a root at version 1 and one after a kind 3 reset;
  - each subkey and AAD input changed (origin, account, kind, record id, `kv`) and one byte of `ct` changed: `keys.open`. These are the server forging a field and swapping record ids;
  - `rv` 0 or 2^31, a missing `id`, both or neither of `fields` and `deleted`, `deleted: false`, an unknown `v`: `keys.encoding`; an `id` that does not give the wire id: `keys.mismatch`; a member the reader does not know: taken.
- **`tablepro-sync`**, a new `core/crates/sync/tests/engine/sealed.rs`, with the fake server in `core/crates/sync/testing` following the server's rules above:
  - a host the server rewrites in a sealed connection, and a sealed body moved to another record id or kind, do not open and are held, and the store keeps its value;
  - an older revision served again is refused and the device writes its own copy back at its next revision;
  - after a rotation this device took, a copy under the older version is held for a record it holds, in a delta page before the rotation and in a snapshot; for a record it does not hold, it counts in a delta page before the rotation and not after it;
  - a removed device's copy at `rv` 2^31-1 under an older version, taken by a new device, gives way to the next write under the newest version;
  - a device that missed revisions takes the newest;
  - two devices editing different fields both land; a field both changed keeps the merging device's value; at one revision, or with no base to compare, the device keeps its own copy and writes it at the next revision;
  - a copy a device took under a version below its newest is never written back or sent by a fork, a tombstone, a refill or a policy turned back on, and only a copy it wrote is re-sealed; an edit the person makes sends any copy;
  - a member the store cannot hold survives a snapshot that leaves the record out, a conflict with no stored copy, a policy tombstone and a content edit that revives a sealed deletion, in the next sealed write;
  - after a snapshot left a record out, another device's later revision merges against the floor's copy and lands, and the device's unchanged copy does not go up over it;
  - a store restored from a backup takes the server's equal or newer copy as a refill, not as a merge with the restored values;
  - a write whose answer was lost, then a crash, then a pull that brings it, before and after a rotation the same pull applies: the floor marks it as this device's, and a rotation re-seals it;
  - a store restored from a backup while the server serves an older copy or none takes the floor's copy, and sends nothing; a record a snapshot leaves out goes up again only when the device vouches for its copy;
  - after a policy cycle, a policy tombstone reaches a device with the header and its revival goes up on the tombstone's tag;
  - a connect that read a destination before a pull moved it gets no secret sealed for the new one;
  - a restore whose cut calls the base lost still merges a snapshot copy above the floor;
  - a deletion goes up sealed, never as a delete; a `user` tombstone of a personal record deletes nothing and the copy goes back; a record a snapshot leaves out goes up again; a content edit revives a sealed deletion and a placement edit does not;
  - a move marker survives an edit, a re-seal and a snapshot that leaves the record out;
  - a pulled destination change with no matching envelope takes the stored password out before the record lands, sends no deletion, and lands it again when the destination moves back; a secret store that refuses the removal holds the record; a crash after the removal leaves the old destination with no secret; a password the person types here for the new destination goes up sealed for it;
  - a re-seal after a rotation that never went up moves no envelope floor, and a write the server takes does, with or without a change tag; a restored record still takes the synced copy with its password; a password a pulled move took out, and a record a restore lost, delete no envelope while the store refuses the refill's copy; with SSH profiles off and passwords on, a profile's password neither goes up, lands nor reads as deleted until they are on;
  - nothing personal goes up before genesis or approval; a rotation re-seals every record under the new version at `rv` 1 and keeps every wire id; a kind 3 reset gives new wire ids, and a device approved again after it meets the resetting device's copies;
  - two devices that favourite the same table meet on one wire id; a policy tombstone and a push answer that name only a wire id find their record through `sealed_ids`; a move to TablePro Sync and back maps ids both ways; no request body or record id the server receives holds a table, schema, database or theme name;
  - in one pass, a personal host change applies with no approval while a team connection's host change waits;
  - without `sealed_records`, the personal scope sends nothing, takes nothing and reports `sync.server_too_old`, and team scopes sync;
  - a file from before sealing starts the personal scope over and uploads again, including when an earlier build's snapshot already dropped its bases and kept `sealed_required` refusals; so does one whose mark an older build dropped; its personal approval rows go and nothing they held lands.
- **State file,** `core/crates/sync/tests/state_integrity`: schema 4 adds `sealed_floors`, `sealed_ids` and `sealed_marks` and raises the oldest reader to 4, so a build with format 3 refuses it with `sync.state.newer_format`; the digest vectors gain a row of each.
- **iCloud,** `core/crates/sync/tests/cloudkit/approval.rs` rewritten: a pulled host applies on pull; a connection new to the device lands whole; rows an earlier build left land what waited and send what was refused. `cloudkit/legacy/mirror.rs`: the previous stable gets the value the engine applied.
- **Changed on purpose,** named in the PR: the personal cases of `core/crates/sync/tests/engine/approvals.rs` (:164 to :516) move to a team scope; `cloudkit/approval.rs` :14, :71 and :103 and `cloudkit/legacy/mirror.rs:438` change as above; `account_keys/personal.rs:76` (`a_rewritten_destination_is_the_approval_case`) becomes a destination that differs holding the envelope; `core/crates/sync-host/src/service_tests.rs:32` counts team rows only. The class tests in `core/crates/records/src/schema/tests.rs` stay.
- **Server,** tablepro-cloud: a plaintext personal push, a delete, an extra member, a short `nonce`, a `ct` off the scale and a push without the header answer `sealed_required`; an approved pull without the header serves key objects and envelopes but no personal data kind, and its cursor, like one from before the release, expires once the header comes; a pull with the header skips a plaintext personal row, and a sealed create over one applies; a sealed write under a stale and an unknown `kv`; a personal data record id that is not a wire id answers `bad_record_id`; team library and team ordinary kinds stay plaintext; the scopes body lists `sealed_records`; the migration deletes personal data rows, envelopes and tombstones and keeps key objects, history and team rows, with the horizon held.
- **Apps:** the Mac's and Windows' approval tests build team items only.

## What changes elsewhere

| Where | Now |
|---|---|
| 0044:155, :165 | An approval-required change waits only in a team scope |
| 0044:167 | Moot: nothing in the personal scope waits |
| 0044:341 | Superseded: the person's own edits apply on every device with no approval |
| 0044:345 | Superseded: on the SaaS we read a personal record's kind, id, size, key version and write metadata, not its fields; team records stay readable |
| 0044:363 | Startup SQL syncs sealed in the personal scope; a team drops it, as before |
| 0051:42, :71, :85, :124 | Personal data kinds are sealed bodies under the current personal version, written and deleted by sealed writes |
| 0051:99-103 | The server also reads a personal data kind's `kv` |
| 0051:149 | `capabilities` lists `sealed_records` |
| 0051:156-161 | An approved personal pull without `TablePro-Sealed-Records` serves every kind but the personal data kinds, and its cursor records that |
| 0051:186-209 | Adds `sealed_required` |
| 0051:360-366 | A personal deletion is a sealed write; a `user` tombstone of a personal data kind deletes nothing on a device |
| 0051:387-391 | For personal data kinds the floor, not the cut, decides what a refill merges and what it writes back, and a refill sends only a copy the device vouches for |
| 0051:411 | Back on, a device sends only the personal copies it vouches for |
| 0051:440 | A personal record's move marker is sealed again with every write, not patched around |
| 0052, the table of kinds | A personal data kind's id on TablePro Sync's wire is its wire id; 0052's id stays its local id on the device, on iCloud and in envelope ids; no personal id starts with `~` |
| 0054:53 | The diff leaves out waiting and refused fields in team scopes only |
| 0054:67-70, :311 | Superseded: no approval on iCloud or in the personal scope; rows an earlier build left land on iCloud |
| 0054:62 | An envelope also waits while its record's kind is off |
| 0054:171 | `approvals` holds team rows only |
| 0054, The state file | Adds `sealed_floors`, `sealed_ids` and `sealed_marks`, schema 4, oldest reader 4 |
| 0056:72-91 | Adds `tablepro/v1/record-key`, `tablepro/v1/record` and `tablepro/v1/record-id` |
| 0056:179, :416 | In the personal scope a destination that differs holds the secret back; in a team it stays the approval case |
| 0056:353, :363 | Personal data kinds: written by approved devices under the current personal version; the server reads their `kv` |
| 0056:373-380 | Adds the per-record floor for sealed records |
| 0056:377 | The copy held is one the device took or one the server applied from it; a copy only sealed moves no floor |
| 0056:536 | A malicious server alone reads no personal record either |
| 0061:13, :15 | The AI options of item 2 and the credential profile link of item 4 wait only in a team scope |
| 0075:16-17, :48 | Superseded: nothing waits on iCloud |
| 0076:18 | A secret missing beside a record a restore left, or a record a restore lost, deletes no envelope |
| 0076:23, Landing a pulled envelope | A record new to the device no longer waits in the personal scope; a pulled destination change holds the record's stored secrets back; an envelope that differs waits as `awaiting_store` |
| 0085:23 | "Both providers" becomes team scopes |
| 0091:14 | Windows' and Linux' AI provider and server address apply on pull; the key stays on each device |
| 0107, the first two rules | Team scopes only: no personal record waits |

The Status lines gain:

- 0044: "the approval of a person's own changes superseded, and what the SaaS reads of personal records amended, by 0114"
- 0051: "personal data kinds as sealed records, `sealed_required`, the `TablePro-Sealed-Records` header and the `sealed_records` capability amended by 0114"
- 0052: "a personal data kind's id on TablePro Sync's wire amended by 0114"
- 0054: "approvals on iCloud and in the personal scope superseded by 0114, and `sealed_floors`, `sealed_ids` and `sealed_marks`, and an envelope whose record's kind is off, amended by it"
- 0056: "sealed personal records, their labels, the server's check and their floors, the destination check in the personal scope, and when an envelope's floor moves, amended by 0114"
- 0061: "the approval of item 2's AI options and item 4's credential profile link in the personal scope amended by 0114"
- 0075: "the downgrade mirror's approval readings superseded by 0114"
- 0076: "a pulled envelope's wait on its record's approval, a stored secret on a pulled destination change, and a secret missing beside a restored record, amended by 0114"
- 0085: "a review row on iCloud and in the personal scope amended by 0114"
- 0091: "the approval of an AI provider and server address amended by 0114"
- 0107: "a record held whole and a Local only record's waiting values in the personal scope amended by 0114"

### Threat model

This change updates `core/docs/security/sync-threat-model.md` as follows, and adds risk 17 for secrets that never sync:

| Line | Now |
|---|---|
| :12, :223 | iCloud stays out of scope; a change that reaches the zone applies on pull, under Apple's model |
| :30 | Personal records: sealed whole under PK, confidential against the operator, and bound to their kind, id, account and key version |
| :46, :47 | Personal records join what is protected; team plaintext records and metadata are not |
| :66-90 | New attacks: change a sealed field (the tag), move a sealed body (the subkey and AAD), serve an older copy (the floor), delete a personal record (sealed deletions), settle a conflict (the field merge on plaintext; the server only orders concurrent writes), pair a secret with a pulled destination (the secret is held back) |
| :82 | A personal record's host cannot change; a team connection's destination change still waits on each device |
| :94, :193, :211 | Every team plaintext record in full, not every plaintext record |
| :99 | `user` tombstones: team records, history entries and envelopes only |
| :202 | Split views include a fork of one personal record, which decides which device's edits stand |
| :206 | Risk 6 covers records: a removed device's copy lands on a device that holds no floor for it or has not taken the rotation, can take a device-only secret along, and can travel on through that device's writes |
| :163, :164 | Rollback within a version stays for envelopes and history; records have floors. The snapshot gap covers records the receiving device does not hold |
| :189-191 | Shape: each personal record's kind, an opaque wire id, padded size and edit timing, so a count per kind; envelope ids name their parent's UUID |

## Consequences

- The server reads no personal field and no name in a personal record's id. Our SaaS and a customer's install hold the person's library as ciphertext under ids that name nothing; 0044's "connection definitions and settings ids are readable by us" ends.
- No prompt for the person's own changes, on TablePro Sync or iCloud. The review shows Team Library only.
- A change from a stolen unlocked device applies on every device until the person removes it, as every vault product has it (threat model, A lost or stolen device).
- Residual risk 6 now covers records, as the maintainer accepted on 2026-12-02: a removed device with the server's help can put a whole record, host and startup SQL included, on a device that holds no floor for it or has not taken the rotation. It applies there with no approval, can take a device-only secret along, and can reach the person's other devices through that device's writes. With the server's help it can also test names against wire ids until a kind 3 reset. 1Password and Bitwarden, which rotate nothing on a removal, leave more.
- A secret that never syncs, an AI key or a password while password sync is off, follows a pulled host or endpoint change, as on 0.88; the maintainer accepted that on 2026-12-02.
- A fork stays part of Residual risk 2's split views (2026-12-02).
- After a rotation, a refill or a policy turned back on restores to the server only the copies some device vouches for; a record whose last writer is gone comes back with the person's next edit of it.
- Withholding and split views stay (Residual risk 2). A dropped write looks like no change, and a server can still delete a synced secret or a history entry.
- A pulled destination change can leave a connection asking for its password until its envelope arrives.
- A password changed here and not sent before the library was restored goes up for where the restored copy points, as any password changed here does. The core cannot tell it from one typed after the restore, so it keeps the flow of a changed password.
- Each rotation costs every device one re-seal push of its library, 500 records a push.
- A record over about 760 KiB stays on the device with a notice.
- Beta Macs on TablePro Sync upload again, and two of them merge with no common copy.
- Builds before this one stop syncing personal data on TablePro Sync and keep their local records; Team Library keeps working on them. After a downgrade they refuse this build's state file, iCloud's included, until the person updates.
- A self-hosted install syncs personal data with this build from the release that lists `sealed_records` on.
- Docs: the threat model, the docs site's end-to-end encryption page, the apps' strings that say the server reads connections, saved queries and settings, and tablepro-cloud's `SECURITY.md` and design docs.

## Alternatives considered

- **Plaintext records with a device signature,** as WhatsApp's device list and Keybase's links. The server would still read every host and query, and a signature needs a device list the person signs, which 0056 dropped. Sealing under PK gives integrity and confidentiality with a key every device already holds.
- **Sealing only approval-required fields.** Partial sealing is what ePrint 2026/058 found broken: swapped fields and metadata nothing authenticates. The server would still read saved queries.
- **Approval beside sealing.** Every change it could ask about comes from a device holding PK, so it would only ask the person about their own work.
- **`rv` in the clear body and the AAD.** The same guarantee, with a new server parser for every sealed kind.
- **One `rv` across key versions.** A removed device could plant a copy at the largest `rv` under an old version, and no later write could pass it.
- **Merging two copies at one revision against the base.** Neither is the common copy, so a deletion beside an edit would win and a field only one side changed could be lost.
- **A parent digest or a version vector in each copy,** to tell a successor from a sibling. Telling them apart still leaves one branch to give way, since merging two branches needs their common copy, which no device keeps; version vectors per field are the CRDTs 0044 leaves out. A fork stays a split view.
- **Re-sealing and writing back every copy a device holds.** A device that took a removed device's copy would re-seal it under the newest version and carry it to every device holding that record.
- **Binding every stored secret to a destination on the device,** AI keys and unsynced passwords included. Each destination change from the person's own devices would then ask for the secret again on every other device, which 0.88 never did.
- **A wire id key that rotates with PK.** Every rotation would rename every record, a create and a deletion each, on every device.
- **A wire id key from IK.** IK is never on a device (0056, Keys).
- **A separate wire id key wrapped like PK.** A new purpose in every key flow, the trust plaintext and the server's key rules, for the stability the root of the PK chain already gives.
- **Random wire ids kept in a synced map.** Two devices that favourite the same table would make two records, and the map would be one more sealed kind to keep in step.
- **Keyed ids for envelopes too.** The server checks an envelope id's form, and its parent is a UUID or a category that names nothing.
- **A key per record wrapped under PK,** as Proton Pass and Bitwarden's item keys. A rotation would not re-seal records, but every write would carry a wrap, and the rings already keep old versions readable.
- **The secret inside its record.** `passwordSync` could no longer turn secrets off apart from records, and secrets would sit in the bases and the store.
- **A device clock or a ciphertext hash to settle a field both devices changed.** Device clocks are out of scope (0044). A hash would throw away one device's whole write, where the field merge keeps what only one side changed.
- **A whole-library MAC,** as WhatsApp's LtHash snapshot MAC, to catch a dropped record. More state, and a server-built snapshot to check, for withholding the vault model accepts (0056).
- **Floors in the anchor.** The checkpoint would grow with the library, and a key table would change the anchor's checks.
- **Keeping the oldest reader at 2.** An older build could open a file this build wrote and send its records in the clear.
- **A base with no change tag** to keep carried fields across an absence. The base's encoding requires a tag; the floor row already holds the authenticated copy.
- **A new epoch for the break.** Every device would refill every team, and the facade's Macs would take a new snapshot.
- **Migrating rows on the server.** It holds no PK.
- **Serving sealed rows to every client.** An older build reads a sealed body as a record with its fields missing and clears them in its store.
- **A start-over keyed on bases with no floor.** An older build's snapshot can drop those bases first, so nothing would trigger it.

## Sources

- 1Password Security Design, items and their encryption: https://agilebits.github.io/security-design/secureItems.html
- Bitwarden SDK `DataEnvelope`: https://sdk-api-docs.bitwarden.com/src/bitwarden_crypto/safe/data_envelope.rs.html ; security state: https://sdk-api-docs.bitwarden.com/src/bitwarden_core/key_management/security_state.rs.html
- Scarlata, Torrisi, Backendal, Paterson, "Zero Knowledge (About) Encryption", USENIX Security 2026 prepublication: https://www.usenix.org/system/files/conference/usenixsecurity26/sec26_prepub_scarlata.pdf ; ePrint 2026/058: https://eprint.iacr.org/2026/058
- WhatsApp Security Whitepaper, App State Syncing: https://www.whatsapp.com/security/WhatsApp-Security-Whitepaper.pdf
- Standard Notes, encryption: https://standardnotes.com/help/security/encryption
- Obsidian, Cure53 and Trail of Bits audits, TOB-OBSYNC-10: https://obsidian.md/blog/cure53-tob-sync-audits/
- The Update Framework specification, rollback: https://theupdateframework.github.io/specification/latest/
- NIST SP 800-38D (GCM)
