# 0117: A secret a landing took out stays marked until it goes back where it belongs

- **Status**: Accepted; amends 0114; a mark's end at the write it waited for and its bound by the envelope's copy amended by 0121
- **Date**: 2026-12-03

## Context

[0114](0114-personal-records-go-up-sealed-under-the-personal-key-and-only-a-team-s-changes-wait-for-approval.md), A pulled destination does not take a stored secret, takes a record's synced secrets out of the device's store before a pull moves its destination, and the envelope's base keeps the old secret sealed for the old destination, so the diff reads the missing secret as held back. A pull that moves the record back lands it again.

The mark a landing writes in the state file before it takes a secret out (`<envelope id>#landing`, a held row) ended once the record landed. A record that came back to where its envelope was sealed for without a pull then found the store empty with nothing to say why, and the diff read that as the person's removal. Two ways did that:

- The person edits the destination back on this device.
- The library is restored from a backup taken while the record pointed there, after another device moved it back. The refill finds the store's copy equal to the server's and writes nothing, so no landing runs.

Either way the envelope's deletion went up, and every device lost the password.

## Decision

- **The mark outlives the landing.** A mark for a secret the landing took out stays while that secret stays out, after the record lands elsewhere too. It keeps where the record pointed and the envelope's copy the landing found. A move back that took nothing out keeps no mark once it is settled, as before.
- **While it stays, a missing secret is held back.** The diff reads the envelope as the copy the server holds, never as a removal, wherever the record points.
- **The secret goes back where it belongs.** Once the record points where the secret was taken from or where its envelope was sealed for, by a pull, an edit here or a restore, the next read of the store puts the envelope's secret back from the copy the landing found, and the mark ends.
- **A mark ends with nothing put back** when the store holds that secret again, because the person saved one or an envelope landed; when the envelope's base is no longer the copy the landing found, because a newer copy landed or a pull deleted it; or when the record is gone. A removal after that is the person's and goes up.
- **Putting it back is no landing.** It restores the value the landing took out, which equalled that copy's secret, never a copy pulled since. So it also runs while the record's kind or password sync is off, as a secret kept on the device stays with its record (0114, An envelope follows its record's category; Secrets kept only on the device).
- **The mark is no held record.** The status count and the held list leave it out.

## Consequences

- A connection a pull moved, that the person or a restore points back where its password was sealed for, gets its password back with no prompt, and its envelope stays on every device.
- A password the person types and clears again between two reads of the store, while a mark stays, reads as no change: the secret the landing took out still goes back when the record points there. One cleared after a read saw it goes up as a removal.
- The state file keeps one row per secret a landing took out until it goes back or its mark ends.

## What changes elsewhere

| Where | Now |
|---|---|
| 0114, A pulled destination does not take a stored secret, the third bullet | A record that points there again, by a pull, an edit here or a restore, gets the secret back; the landing's mark stays until then |
| 0114, Tests that pin it | A destination edited back here and a restore equal to the server's copy put the password back and keep the envelope, with SSH profiles off too; a password removed after it came back, or after a newer envelope landed, still deletes it |

0114's Status line gains "a secret a landing took out, kept marked until its record points there again, amended by 0117".

## Tests that pin it

- `core/crates/sync/tests/engine/destinations.rs`, through the engine and the fake server:
  - `a_destination_edited_back_here_after_a_pulled_move_gets_its_password_back_and_keeps_its_envelope`, which also checks that the mark is neither counted nor listed as held;
  - `a_restore_equal_to_the_server_s_copy_puts_back_the_password_a_pulled_move_took_out`;
  - `a_password_the_person_removes_after_it_came_back_deletes_its_envelope`, `a_password_another_device_sent_for_the_new_destination_and_removed_here_deletes_its_envelope` and `a_password_typed_here_for_the_new_destination_and_removed_deletes_its_envelope`;
  - `with_ssh_profiles_off_a_password_a_pulled_move_took_out_goes_back_when_the_profile_points_there_again`, which also checks that nothing goes up while they are off.
