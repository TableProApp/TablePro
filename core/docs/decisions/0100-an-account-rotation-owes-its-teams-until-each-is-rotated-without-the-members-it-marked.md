# 0100: An account rotation owes its teams until each is rotated without the members it marked

- **Status**: Accepted; amends 0054, 0056 and 0081; a team the app cannot see because it is sealed amended by 0152
- **Date**: 2026-11-29

## Context

[0056](0056-end-to-end-keys-per-account-and-device.md), Removing a device, step 4, rotates each team without the members the review marked, and keeps the choices in the state file until every team rotation is written ([0054](0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md), `key_pending`). A review of the core found five ways the choices or the steps were lost:

- A replace on the same Mac wrote its own flow with no marks, and its adoption ended the removal's flow. A replace or removal on another Mac of the account rotated the team with the marked member kept, and the removal's step then took that version as its own rotation. Either way the marked member got the next team key.
- The step judged the account's teams from the key tables when it ran. A stopped or held team, or every team after a recovery on a file with no anchor, which drops those rows, counted as not held and was marked done unrotated. The server keeps the team `rotation due`, and every other holder leaves the rotation to this account's flow, so the team waited for good, new team envelopes were refused, and the lost device's old account key still opened the team key.
- Sign Out and the 0081 takeover erased `key_pending` with the other key tables, and the marks with it.
- A step that waited asked for a pass at once, so a device that could not finish one passed in a tight loop, past backoff and the server's `Retry-After`.
- A recovery cut off between switching its device keys and the commit that settles the anchor left a Mac with no anchor locked: the resume judged a recovery by the pending keys, which were gone. Accepting a member's new key also left the team objects signed under it waiting until another object arrived.

## Decision

- **The flow names its teams when it begins.** A removal, a recovery and a replace record the teams where the account holds the team key just then: rows that are `ok` or stopped and name the account among the holders. A recovery on a file with no anchor drops the pins, team rows and envelopes it does not trust only in the commit that adopts it, so one that never applies leaves the rows that name its teams for the next try. A state an earlier build wrote names none, and the rows at step time stand in.
- **A team step is done only when one of these holds:**
  - the team's version in force is one this account signed at the flow's `av` or later, and no member the review marked holds it, among the holders the device counted when it took that version or as it judges them now;
  - the account left the team (`seat_required`, `not_found`);
  - the team ended on this device, or its row is `ok` and the account no longer holds its key, so nothing of it is this device's to rotate.

  A team whose row is missing or stopped waits. A team the account did not hold when the flow began is done.
- **A recovery on a new device names no team,** since it has judged none before it holds the account's keys. So a team the flow did not name also counts when its row says the account holds the key, unless a holder already wrapped the version in force to the account's new `av`. A team whose key objects are on the device with no row yet waits until they are judged.
- **The account's only device rotates with no flow.** When it is the one device certified at the account's `av`, it is the one that rotated to it, so no other device holds a review's marks. With no flow left for the team, it rotates a team due because of its own account, as any holder does. This covers a person who recovered while they had no seat in the team, and one whose flow an earlier build ended.
- **A later rotation carries what earlier ones owe.** A removal, a recovery and a replace of this device take on the marks and held teams that its earlier rotations, once applied, have not written, so the adoption that ends those flows loses nothing. A team rotation a step writes also leaves out every member a flow of this device owes that team a rotation without at that moment, and a flow a later one ended writes nothing back.
- **A rotation by hand leaves the marks out.** Rotate on a team also leaves out every member a flow of this device still owes that team a rotation without.
- **Sign Out and the takeover keep what is owed.** They erase every key and key table as before, then keep, in the same commit, each rotation's owed steps as an `owed` row of `key_pending` under the flow's `av`: the marks and held teams it has not written, nothing that names a key. A state this build cannot read is not kept. 0056 still holds: nothing rotates at Sign Out. The next device approved on this file, after a new sign-in or a takeover, runs the steps once it holds the account's keys and has read the teams. The file moves to a new row while `key_pending` holds only `owed` rows (0081, step 3).
- **A step that waits asks for no pass.** A team that waits, or teams not read yet, wait for the next pass the poll or a push brings. A call that fails on the network ends the steps with that error once the flow's row is written. The pass resumes every flow, pushes the person's records, and then ends with the failure a later pass gets past, the longest `Retry-After` first, so the scheduler backs off (0054, Scheduling). When the records' push fails too, the pass ends with the push's failure, unless both pass by themselves and the flow's server named the longer wait. Right after the person's own removal or recovery, one pass is still asked for.
- **A recovery settles the anchor before it switches keys.** The commit that adopts a recovery settles the anchor, and the device keys it drew become current only after that commit, so a cut-off between the two leaves them pending and the resume adopts the recovery again. Only the device store tells a recovery, by those pending keys; the file never does, since a file with no anchor is not trusted. A device the account left out after its own rotation applied does not adopt that rotation again on every pass, unless a recovery's drawn keys still wait.
- **Accepting a key change judges the teams again.** The commit that accepts a member's new key judges every team on what it holds, as an arrival with nothing new would, so a restart under that key is held for the person's words and a version it signed is taken. A stale file judges its teams when its rebuild ends.

## Consequences

- A removal's marks reach every team the account held a key in, whatever rotates the team after it: a replace, a removal or recovery on another Mac, or a rotation by hand.
- A device that first meets another device's rotation of the team only after its account moved past the `av` that rotation was written under stops on it, as 0108 has Advancing do, and the step waits until a later rotation re-confirms the team; the version it then takes counts the marked members its wraps name.
- A team stopped, held or not pulled yet keeps its step until this device can rotate it; until then the server keeps it `rotation due` and refuses new team envelopes, as for any team owed a rotation.
- After Sign Out the marks wait in the state file. An approval gives the device only the account's current keys (0056, Approving a device), so a team still wrapped to the older account key waits until a device that holds it, another of the person's or an admin's, rotates the team; the device then rotates it again without the marked members. If no device of the account signs in on this file again, the marks wait for good, and whoever rotates the team decides whom it keeps.
- Accepting a key change costs one judgement of each team the device holds objects of.
- A device that waits on a team step syncs at the poll interval, not in a loop; a network failure in a step reads as that failure in the sync status until a pass gets past it.
