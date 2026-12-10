# 0121: A landing's mark ends at the write it waited for, and never outlives its envelope's copy

- **Status**: Accepted; amends 0077 and 0117
- **Date**: 2026-12-03

## Context

[0117](0117-a-secret-a-landing-took-out-stays-marked-until-it-goes-back-where-it-belongs.md) keeps a landing's mark (`<envelope id>#landing`) while the secret it took out stays out, and ends it once the store holds the secret again, the envelope's base is another copy or gone, or the record is gone. Three things were left:

- The store was read only at a read of the device's secrets. A password the person typed and cleared again between two reads read as no change, so the secret the landing took out still went back once the record pointed there. 0117 listed that as a consequence. Comparing values cannot see it: the store holds nothing at both reads.
- A mark ended only at the next read that settled it, in `records` or in a pull's envelope write. A pass that pulls and does not push makes none: past grace, before an approval, while a key flow locks, or while the app waits for Move my data or Start empty. A Windows test device kept the mark of a password after the newer envelope had landed in the same pull and the store held the secret again.
- A mark stays while its record points elsewhere, which can be for good. Each read settled the marks one record at a time, each with a read of the record's whole store, so a pull that moved many records made every later read cost that many reads of the library. A mark whose kind no store here keeps was never settled at all.

## Decision

- **The store counts its writes.** `DeviceSecrets::writes` gives how many times the store has written or removed a secret, the app's own saves and the core's calls alike, never going back, or none from a store that does not count. A landing's mark keeps the count once the landing is done with the secret.
- **A higher count is the person's change.** A read that finds the secret missing and its count higher than the mark's ends the mark with nothing put back, as a read between the save and the clear would have. A removal after that is the person's and goes up, as in 0117. A pull that moves the record back still lands the envelope's secret, as after such a read (0114), since the clear never reached the envelope. A mark with no count, and a count lower than the mark's, which was lost, read only what the store holds, as before.
- **Where the count lives.** `HostSyncedSecrets::writes` carries it from the app. The Mac counts in its Keychain wrapper, one defaults entry per item beside the Keychain, since a removed item keeps nothing, under one lock for every helper: each write that lands and each removal that took an item, so saving an empty field over nothing changes no count. The core's own vault and Windows' Credential Manager count none. Windows' connection form keeps a stored password when its field is left empty, so it clears none there.
- **A newer copy or a deletion ends the mark in the pull that brings it.** The envelope write that lands a newer copy in the store, or applies a pulled deletion, ends that envelope's mark in the same write, so no later read is needed.
- **A mark never outlives the copy it was taken under.** Every read first ends each mark whose envelope base is gone or another copy, whatever its kind and whether a store here keeps it. So the state file holds at most one mark per held-back envelope copy, and it goes with that copy.
- **A read settles every mark at once.** It reads each parent's store once for all its marked records, not once per record.

## Consequences

- A password typed and cleared again on this Mac, while a mark stays, is the person's removal whenever a read comes: pointing the connection back puts nothing back, and its envelope's deletion goes up.
- On a store that counts none, the 0117 consequence stands: such a password still reads as no change between two reads.
- A pull-only or held device keeps no mark past the pull that ended it.
- A pull that moves many records costs each later read one read of each parent's store, whatever the number of marks.
- The Mac's defaults keep one count per Keychain item ever written, a number each; they never go back, so they are not removed with the item.

## What changes elsewhere

| Where | Now |
|---|---|
| 0117, Consequences, the second bullet | A password typed and cleared again between two reads is the person's removal where the store counts its writes; on a store that does not, it still reads as no change |
| 0117, Consequences, the third bullet | The state file keeps at most one mark per held-back envelope copy, which goes with that copy |
| 0077, the calls `HostSyncedSecrets` makes | It also gives `writes`, the count of the item's writes and removals, or none |

0117's Status line gains "a mark's end at the write it waited for and its bound by the envelope's copy amended by 0121", and 0077's "the count of an item's writes amended by 0121".

## Tests that pin it

- `core/crates/sync/tests/engine/destinations.rs`, through the engine and the fake server:
  - `a_password_typed_and_cleared_again_between_two_reads_is_the_person_s_removal` and `a_pulled_move_back_after_a_password_typed_and_cleared_lands_the_envelope_s_password`;
  - `a_newer_envelope_that_lands_in_the_same_pull_ends_the_mark_with_no_push_after_it`, on a server past grace;
  - `a_pass_reads_the_connections_store_as_often_with_many_open_marks_as_with_one`.
- `core/crates/ffi/src/sync/secrets_tests.rs`: `a_connection_secret_the_app_names_goes_through_the_app_and_never_this_core_s_store` also checks that the app's count crosses the FFI and the Core's own store counts none.
- `apple/TableProTests/Core/Storage/KeychainSyncedSecretsTests.swift`: `writesCountEachChangeOfTheItem`.
