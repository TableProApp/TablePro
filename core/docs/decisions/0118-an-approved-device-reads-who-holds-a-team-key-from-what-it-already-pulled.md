# 0118: An approved device reads who holds a team key from what it already pulled, and starts no key over before it has

- **Status**: Accepted; amends 0056; a team's version in force a pull could not place amended by 0119; the restart's refusal before the holders are read amended by 0120
- **Date**: 2026-12-03

## Context

[0056](0056-end-to-end-keys-per-account-and-device.md), Approving a device, step 7: a team scope new to the device takes the approver's version and record, and builds its holders from the wraps it then accepts under Advancing. The device judged a team only when a pull brought that team a key object. A device that asks for approval after another device of its account made a team's key pulls that team's version record and wraps while it waits, before it holds the account's pin. Once approved it held the version with no holders, and the team often sends nothing new for a long time.

So the device read as holding no team key (E2E W12): opening a team connection asked for the password, Team keys said "No one on this team holds the current team key" and offered Start over to the owner, and its own account showed as waiting for confirmation, while the account's other device held the key. A restart then would have replaced a key the account holds: the restart's check, that no member on the roster holds the version, reads the holders the device recorded, and it recorded none. A relaunch seemed to fix it only when the state file refilled and the team was pulled again from a snapshot.

## Decision

- **The merge judges the teams.** The commit that merges an approval judges every team the key tables name on the key objects the device already holds, as accepting a pin and the end of a stale file's rebuild do. A version the approval brought takes its signer and the holders its held wraps add at once. A stale file still judges its teams when its rebuild ends.
- **A caught-up pull reads holders left unread.** Each time a team's pull catches up, a version of that team with no holders read is judged on the key objects the device holds, so a device an earlier build approved, or one whose objects arrived in a pull that judged nothing, reads them at its next pass.
- **Holders not read yet are no holders left.** A version's holders always include its signer once they are read, so a team row with none is one the device has not judged yet, as when the approval brings a version before the team's key objects arrive. Team keys say so (`holders_known` false), and the apps then offer no restart and say the device is still reading the team's keys.
- **No restart before the holders are read.** A restart from a device whose row names no holder is refused with `sync.not_allowed`, whatever the roster says.

## Consequences

- A device approved after its account made a team's key opens the team's secrets and shows its account as a holder in the approval's own commit, with no restart and no new key object from the team.
- Until a team's pull brings the key objects a version needs, the owner sees that the device is reading the team's keys, not Start over. The pull after the approval ends it.
- The FFI's `TeamKeysInfo` gains `holders_known`. An app that does not read it still shows Start over in that window, and the core refuses the restart.

## What changes elsewhere

| Where | Now |
|---|---|
| 0056, Approving a device, step 7, a team scope new to the device | Builds its holders in the merge's commit from the wraps it already holds, then from those it accepts after |
| 0056, Teams, No holder left | An owner's device restarts only once it read who holds the current version |

0056's Status line gains "the holders of a team version an approval brings, and no restart before they are read, amended by 0118".

## Tests that pin it

- `core/crates/sync/tests/core_engine/approval.rs`, `a_device_approved_after_its_account_made_a_team_key_holds_that_key_at_once`: through the engine and the fake server, the approved device holds the team key and lists its account as a holder after the pass that takes the approval.
- `core/crates/sync/tests/core_engine/approval.rs`, `a_team_version_left_with_no_holders_read_is_read_at_the_next_pass`: a device left with the version and no holders, as an earlier build left it, holds the key after its next pass.
- `core/crates/sync/tests/device_flows/team_join.rs`, `a_device_that_has_not_read_who_holds_a_team_key_starts_none_over`: before the team's pull the device reads `holders_known` false and its restart is refused, no version 2 reaches the server, and the pull makes it a holder.
- `windows/tests/TablePro.App.Model.Tests/TeamKeysTests.cs`, `AnOwnerWhoseComputerHasNotReadWhoHoldsTheKeyIsOfferedNoRestart`.
