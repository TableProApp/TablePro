# 0120: A device reads a team before it acts on the team's key, and says so while it has not

- **Status**: Accepted; amends 0056 and 0118
- **Date**: 2026-12-03

## Context

[0051](0051-sync-protocol-and-record-rules.md), `members`: a device decides on a team's roster only after its pull of that team is caught up, in the epoch it syncs the team in. Creating, confirming, rotating and restarting a team key ([0056](0056-end-to-end-keys-per-account-and-device.md), Teams) all start from that roster, and the device refused each one before it with `sync.not_allowed`.

The apps list a person's teams from the account's profile, which knows a team as soon as the web portal makes it. The device knows it only after a pass pulled it. In between, Team keys read as a team with no key and no members, so an owner was offered Create Team Keys, and the create failed with "This Mac can't do that right now" (E2E O5). One Sync Now fixed it. A team whose key another device of the account made looked the same.

## Decision

- **Team keys say whether the roster is read.** `TeamKeys` and the FFI's `TeamKeysInfo` gain `roster_known`, true once the device read the team's roster in the epoch it syncs the team in. While it is false, no version says nothing about whether the team has a key.
- **The apps offer no key action before it.** While `roster_known` is false, the Mac and Windows show that the device is still reading the team's keys, as for `holders_known` false (0118), and offer no Create, Confirm, Rotate or Start Over. A Team keys page that shows such a team runs one pass of the engine that holds the keys (the FFI's `sync_keys_now`, which a key screen asks for as it opens) and reads the team again after it; on Windows, where one page shows every team, the teams share that pass. A pass that fails says why, with Try Again.
- **A call before it says why.** Creating, confirming, rotating and restarting a team key before the roster is read answer `sync.team_not_read`, as does a restart before the device read who holds the version (0118). The apps word it as the device still reading the team from the server.

## Consequences

- An owner who makes a team on the web portal and opens Team keys at once sees the team being read for the length of one pass, then Create Team Keys, which works at the first press.
- A team whose key another device of the account made shows that key after the pass, never Create.
- A rotation an account rotation owes a team whose roster is not read stays recorded and goes up on a later pass, as before.
- `sync.team_not_read` is a new code each app words. `sync.not_allowed` stays for the other refusals.

## What changes elsewhere

| Where | Now |
|---|---|
| 0056, Teams, Creating a team, Confirming a member, Rotating a team key, No holder left | Each starts only once the device read the team's roster, and answers `sync.team_not_read` before it |
| 0118, No restart before the holders are read | The refusal is `sync.team_not_read`, not `sync.not_allowed` |

0056's Status line gains "a team key action before the team's roster is read amended by 0120". 0118's Status line gains "the restart's refusal before the holders are read amended by 0120".

## Tests that pin it

- `core/crates/sync/tests/core_engine/team_keys.rs`, `an_owner_creates_a_new_team_s_keys_once_a_pass_read_the_team`: through the engine and the fake server, a team added after the device's last pass reads `roster_known` false, its create answers `sync.team_not_read`, and after one pass the team reads with no key and the create works.
- `core/crates/sync/tests/device_flows/team_join.rs`, `a_device_that_has_not_read_who_holds_a_team_key_starts_none_over`: the restart before the holders are read answers `sync.team_not_read`.
- `apple/TableProTests/Views/Sync/Keys/TeamKeysPresentationTests.swift`, `unreadRosterOffersNoCreate`, and `TeamKeysModelTests.swift`, `openingAnUnreadTeamRunsAPass`, `openingAReadTeamRunsNoPass`, `failedPassForAnUnreadTeamSaysWhy`.
- `windows/tests/TablePro.App.Model.Tests/TeamKeysTests.cs`, `AnOwnerWhoseComputerHasNotReadTheTeamIsOfferedNoCreate`, `ShowingATeamThisComputerHasNotReadRunsOnePassThenOffersCreate`, `TeamsAPageShowsUnreadShareOnePass`, `ShowingATeamThisComputerHasReadRunsNoPass`, `APassThatFailsWhileTheTeamIsUnreadSaysWhyAndOffersNoKeyAction`.
