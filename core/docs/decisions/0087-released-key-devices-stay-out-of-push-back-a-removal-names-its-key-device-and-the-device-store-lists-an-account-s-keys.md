# 0087: Released key devices stay out of push-back, a removal names its key device, and the device store lists an account's keys

- **Status**: Accepted; amends 0051, 0056, 0064 and 0081
- **Date**: 2026-11-29

## Context

- **The server's kept-device check.** E2E F32 found that a rotation could keep a key device whose row had signed out. tablepro-cloud #114 made the server refuse that. [0051](0051-sync-protocol-and-record-rules.md) and [0056](0056-end-to-end-keys-per-account-and-device.md) do not list the check.
- **Push-back.** The server cannot tell a rotation pushed back after a restore from a new one, so the same check meets push-back. A key device released between a restore and push-back gets the rotation that kept it refused, and 0051, What cannot go back, then ends the account on the pushing device. [0064](0064-a-team-restart-waits-for-a-word-comparison-and-the-sync-lanes-readings-are-settled.md) already leaves approvals out of an account's set.
- **Removing a row.** Since E2E F38 the apps read the key device a row holds right before `DELETE /v2/devices/{id}` and run the key change for it. A device approved in the moment between the read and the removal was removed without the key change.
- **Keys no file names.** [0081](0081-a-sign-in-on-a-new-device-row-takes-over-the-state-file-its-last-row-left.md) left open that Sign Out erases only the account and reset keys its key tables name. A file put back from an older copy loses `key_pending`, so a reset that row proposed keeps its keys in the device store, and its DSK never proves the revoke that ends the reset.

## Decision

### The server keeps no released key device in a set

- A genesis or rotation change set may not keep a key device, other than the one whose DSK proved the push, that a row of the account took and no row of it that was not removed holds now: the row signed out, was removed or took another key device. That device's `key.device` and its `account` wraps answer `bad_statement`, and the rest of the set `change_set`.
- The server keeps every key device a row took until the account is deleted, and reads the rows in the push's transaction, under the personal scope's lock that Sign Out and a removal also take. A retry of a set that applied answers `applied` before the check.
- A restore takes rows back with their key devices, so a key device whose binding the restore lost is not refused.
- Clients keep to the same rule. A removal's review and a replace keep only key devices a row holds, from `GET /v2/devices`, and push-back now does too.

### Push-back leaves out a key device no row holds

- Before it plans, the device reads `GET /v2/devices`. An account set keeps a device's `key.device` and `account` wrap only while a row holds that key device. The pushing device's own always goes. A device left out finds no certificate of its own at that `av`, locks, and is approved again with a new key device, as a lost approval is (0064). A row the restore left without its key device does not make that device approved anyway (0056, What the server stores and checks).
- A row can release a key device after the read and before the push. A refused account set whose only refusals are `bad_statement` on kept devices' `key.device` and `account` wraps, each of a key device that a fresh `GET /v2/devices` shows on no row, is not final. Nothing applied, so the device plans the push-back again without them, in the same pass. It leaves those key devices out of every later plan in that epoch, whatever a listing says: within an epoch no row takes a released key device again, so planning again ends. Another restore can give a row its key device back, so a new epoch reads the rows afresh.
- Any other refusal, or one for a key device a row still holds, stays final as 0051 says.

### A removal names the key device it read

- The apps' `DELETE /v2/devices/{id}` carries `If-Key-Device`: the key device the app read the row holding, as key objects name it, or `none`.
- The server answers 204 with `Key-Device`, the key device it cleared, read under the row's lock in the removal's transaction, or `none`. The app runs the key change for that key device.
- A row that holds another key device answers 412 `key_device_changed` and nothing changes. The app reads the row again and sends the removal once more with the new read. A second 412 shows as `sync.key_device_changed`.
- `use_dpop_nonce`, `step_up_required`, `device_not_approved`, `device_removed`, `not_found` and `offline_file_active` come before 412.
- A server from before this change, self-hosted 0.3.0 and older, sends no `Key-Device` and ignores `If-Key-Device`. On a 204 without it, the read right before the removal stands, as before.

### The device store lists an account's keys

- `HostDeviceStore::account_items(origin, account)` returns every item of the keys' class the store holds for that origin and account: the device keys of any row, the account keys of any `av`, the reset keys of any reset. It comes from the platform store's own listing, never from an index the core keeps:
  - **Mac and iPhone:** Keychain `SecItemCopyMatching` on the store's service in the data protection keychain, not synchronizable, in the app's access group, with `kSecMatchLimitAll` and `kSecReturnAttributes`. Each item's account name is read back as the item it names. No data is read, so the listing shows no prompt and loads no secret.
  - **Windows:** Credential Manager `CredEnumerateW` with each kind's prefix and `*`, the filter form it documents. Each target is read back as its item, and the later parts of a split item are skipped. The listing hands back every blob decrypted, so each is wiped before `CredFree`.
  - **Linux:** Secret Service `SearchItems` matches attributes exactly. The Linux app has no sync device store yet. When it gets one, each key item carries `xdg:schema`, `origin`, `account` and `kind` attributes, so one search by origin and account lists them.
- Sign Out and 0081's takeover erase every account key and reset key the store lists for the account, whatever the key tables still name. This replaces 0081's list of `av`s. Sign Out's revoke also proves with each listed reset's DSK, so a reset the row proposed ends even when `key_pending` lost it. The device keys of another row of the account are left to that row.

## Consequences

- A key device that signs out, is removed or is approved again under a new key device between a restore and push-back costs that device one approval. It no longer ends the account on the device that pushes back.
- An approval at the moment of a removal goes through the key change on a server with `Key-Device`. On 0.3.0 the moment stays open, as before.
- A restored or repaired state file leaves no account or reset keys in the device store after Sign Out or a takeover. 0081's last consequence no longer holds.
- `account_items` reads every item of the store's service on the Mac, a handful of names per account, once per Sign Out.

## Alternatives considered

- **Push back exactly as held and let the refusal end the account.** 0051's rule for forks, but no fork happened: a teammate's ordinary Sign Out would cost the person their recovery key.
- **Have the server skip the check for push-back.** The server cannot tell a set pushed back from a new one, so skipping it would skip it for both.
- **Retry a removal until its read holds.** Without the server's answer the read can always be stale.
- **Keep an index of the items the core wrote.** In the state file it has the file's gap, since a restore puts the index back with it. In a store item it stands in for the listing every store already has.
