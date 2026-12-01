# 0107: The approval queue meets the store's copy, and four other adapter rules are settled

- **Status**: Accepted; amends 0051, 0054, 0056 and 0076; the handover where the Core keeps profile secrets amended by 0111; a record held whole and a Local only record's waiting values in the personal scope amended by 0114
- **Date**: 2026-11-30

## Context

A review of the engine's adapters found five places where what an adapter does and what an ADR or the app says part ways.

- [0054](0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md), Rules for both providers, holds a record new to the device whole while one of its members waits for the person. On a new Mac, a settings category another device changed, such as AI with the assistant on, waits whole. The Mac writes the whole category the first time the person changes one of its options, so the store then holds a copy under the held id. Approve wrote the pulled copy over it, and the person's change was lost. Reject kept the record held, and a push leaves a held record out, so the change never left the Mac.
- 0054 has a Local only connection take nothing a pull brings. A value that waited for the connection before it was made Local only stayed in the review and the count for good, and Approve wrote it into the connection.
- [0076](0076-personal-envelopes-go-up-from-the-device-secret-store-and-land-on-the-record-they-were-sealed-for.md) deletes a secret from the device when a pull deletes its envelope. A pull that deletes an SSH or credential profile deletes its envelopes with it, so the Mac's Keychain items were gone before the Mac handed the profile's settings and secrets to the connections here still using it, as the device that deleted the profile did for its own. Those connections lost their SSH password, key passphrase, TOTP secret or password.
- [0056](0056-end-to-end-keys-per-account-and-device.md), Erasing, erases device keys "when another account signs in on that row". A device row belongs to one account, so no other account ever signs in on it, and nothing erased them. After Sign Out Anyway, which keeps the keys when the erase fails, the alert said they stay "until another account signs in here". They stayed for good, the account keys with them.
- [0051](0051-sync-protocol-and-record-rules.md), History, has every run become an entry. The history adapter keeps a run on the device unless the core has its engine's rules for statements that carry a password, since an Apple app records runs with no driver to read them. Runs on the engines the core has no rules for, most of the Mac's, never synced, and the app said nothing.

## Decision

- **A copy made under a held record's id is the device's record.** When the store holds a readable copy under the id of a record held whole, the queue takes it up, at the start of a pass and before a decision on it. The held row goes, each value the person approved while it waited lands on the copy, and each value still waiting or refused holds back the copy's own value, as a pull leaves the rows of a record the store holds ([0085](0085-the-device-s-own-value-outlives-a-review-a-deletion-it-keeps-and-a-group-a-pull-deletes.md)). A value the copy already holds leaves nothing to ask. A decision then lands as on any stored record, and the copy's other changes go up as the person's edits. A copy the store cannot read stays held until it reads.
- **A record kept on the device drops what waited for it.** At the start of a pass, and on a decision, the rows of a record whose store copy is Local only go, with a wait whole and the downgrade mirror's copy from before the wait. The review neither lists nor counts them, and no decision writes into the record.
- **A pulled profile deletion leaves its secrets to the app.** An envelope removal of an SSH or credential profile whose record the store no longer holds, readable or not, leaves the secret in the device's store. A pull writes a profile's deletion before its envelopes, so the app finds the profile gone, hands its settings and secrets to the connections still using it, and then deletes them. A removal while the profile stays deletes the secret as before.
- **Another account's sign-in erases the keys the last one left.** When the service engine starts for another account or server than the one whose state file the device used last, it erases that sign-in's key items and key tables as Sign Out does, with no revoke, since the new sign-in proves nothing for that row, as [0081](0081-a-sign-in-on-a-new-device-row-takes-over-the-state-file-its-last-row-left.md) does for a replaced row. The file keeps its sync tables for the count and the person's choice of Move my data or Start empty. 0056's "on that row" reads as "on that device".
- **History the core cannot read stays, and the app says so.** A run leaves the device only when the core has its engine's rules and they keep it in the history; any other run stays, as a Local only connection's do. On TablePro Sync, the Mac's What Syncs section names Query History, which has no switch, and says which runs stay.

## Consequences

- A settings category changed on a new Mac before its review goes up whole from the Mac, so an option the person never set there goes up at the Mac's default over the other devices' value. The values the review asks about stay at the other devices' until decided.
- A connection made Local only and later synced again sends its own value for each member that waited, and the other devices' reviews ask about it.
- A platform that keeps a profile's secrets through the engine hands them over or deletes them once the profile is gone, as the Mac does. A crash between the pull and the handover leaves them in the device's store. Windows keeps none through the engine today.
- An account whose keys another sign-in erased needs its recovery key or an approval to read its encrypted data on this device again, as after Sign Out. Its key device stays on the server until another device removes it.
- The last sign-in is the one whose file the device used last, which stays the one before until the person answers Move my data or Start empty. A sign-in left before that answer is not the one the next sign-in follows, so its keys stay until it signs in here again and signs out.
- Runs on Oracle, Snowflake, Redshift and every other engine the core has no rules for stay on the Mac they ran on until the core gains their rules.

## Alternatives considered

- **Keep the copy held until the person decides.** The change waits on a review the person may never open, and Reject still keeps it off the other devices.
- **Keep a Local only record's rows and hide them.** The count is read from the state file alone, which does not know a record's standing, and a later Approve still has a value to write into the record.
- **Erase the last account's keys only after Sign Out Anyway.** The device would need a record of the failed Sign Out kept outside the keys it could not erase, and a sign-out the server caused leaves the same keys behind.
- **Change Sign Out Anyway's words.** The keys of an account no one signs in to again would stay on the device for good.
- **Sync every run.** A run on an engine the core cannot read may hold a password, which would then reach every device.
