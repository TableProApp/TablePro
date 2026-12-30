# 0119: A team pull that could not place its version in force reads the team again once it can

- **Status**: Accepted; amends 0054, 0056 and 0118
- **Date**: 2026-12-03

## Context

[0056](0056-end-to-end-keys-per-account-and-device.md), Rollback, In order: a pulled envelope counts only under the version in force at its place, the newest version record applied at or before it. [0054](0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md), A pass: the `scopes` row keeps that position with the cursor, and only applying a pull moves it. The pull moves it over the version records each page serves, one version at a time, each verified under its signer's certificate.

A device that asks for approval pulls each team while it waits. Before its approval it holds no pin of its own account, so a version record its account signed, as when another device of the account made or rotated the team's key, does not verify and the position stays where it was: none for a team whose first version the account signed. The approval brings the pin, and [0118](0118-an-approved-device-reads-who-holds-a-team-key-from-what-it-already-pulled.md) makes the device hold the team key at once, but nothing moves the position: the team serves that version record only once. Each envelope the team serves after it in order is then judged with no version in force and held as unreadable, and a pull never takes a refused envelope again, so the team's passwords never open there (E2E W12b). A relaunch read them only when the open found the state file stale and refilled every scope, as on Windows until the quit closed TablePro Sync (E2E F2, #4844).

## Decision

- **The team flow replays what was served.** `TeamFlows::team_replay` replays the team's version records this device holds as the server served them, from a given position. A record a pull met while its signer could not be verified counts once it can be. A record this device wrote counts only once a pull served it back, so a device's own creation or rotation reads nothing again.
- **A short position reads the team again.** Before a team's delta pull, on a device that can open envelopes and holds the team's key, a replay that reaches past the position the `scopes` row keeps means a pull left it short. The scope then pulls a snapshot, whose key objects are judged as one set and whose envelopes after them (0056, Snapshots), as envelopes kept while the device could not check them are read again (0051, Pull). An envelope held as unreadable is served again, and one that opens leaves `held`.
- **Past a refused version.** The replay also goes on from the version the device holds as current, when the server served the very record the device verified for it (0056, Rollback, In order). That jump is never taken inside a page's order, so the snapshot takes up what was held apart below it.
- **Never moved in place.** The pull does not set the stored position to the replay's: a page's key objects commit before its cursor does, so after a stop between the two the replay can reach past records the server serves again before that version record, which would be judged under a version not yet in force at their place.
- **Once per change of the keys.** A snapshot that still leaves the position short, as when the server no longer serves a record the device holds, is not taken again until the key rows, key objects or pins change, the mark envelopes kept waiting already use.

## Consequences

- A device approved after another device of its account made or rotated a team's key opens the team's passwords published after its approval, with no relaunch. One an earlier build left with such a password held as unreadable reads the team again at its next pass and opens it.
- Such a device pulls each affected team whole once after its approval.
- The macOS and Windows apps both reach team scopes through this engine; the Linux app runs no sync yet.

## What changes elsewhere

| Where | Now |
|---|---|
| 0054, A pass | A team's version in force that the version records the server served place past the one the `scopes` row keeps is placed by a snapshot of the team, never moved in place |
| 0056, Rollback, In order | A version record a pull met before its signer could be verified places the version in force through that snapshot |
| 0118, Consequences | The team's secrets published after the approval open once the team's version in force is placed, at the approved device's next pass |

The Status lines of 0054, 0056 and 0118 gain "a team's version in force a pull could not place amended by 0119".

## Tests that pin it

- `core/crates/sync/tests/core_engine/approval.rs`, `a_team_password_published_after_a_device_was_approved_opens_on_it`: through the approval by words and the fake server, a password published after the approval opens on the approved device, its team's version in force is 1, and the pass after pulls nothing.
- `core/crates/sync/tests/core_engine/approval.rs`, `a_team_password_an_earlier_build_held_as_unreadable_opens_after_a_relaunch`: a device with no version in force and the password held as unreadable, as the rig's PC was left, opens it after a relaunch and holds no envelope.
