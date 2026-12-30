# 0108: A device new to a team joins at the version its account holds now

- **Status**: Accepted; amends 0056; a device that opens nothing of the version it holds amended by 0100; holders a recovery can't prove, the wrap that hands a rotation over and state format 7 added 2026-12-30, which amend 0056, 0100 and 0105
- **Date**: 2026-11-30

## Context

[0056](0056-end-to-end-keys-per-account-and-device.md), Teams, Joining, has a member take "the version it was confirmed with on first use" and apply Advancing from there. A device holding no version of a team, as a new device whose approver held none or a device recovered with R, took the lowest version with a wrap to its account and walked up to the newest. A device's first pull of a team is a snapshot (Rollback, Snapshots), whose certificates all go to the pins before any version is judged. So each version on the way was judged against its signer's newest `av` the device knew after the whole history, not the one in force when it was signed.

That stopped legitimate history. An admin rotates the team under its `av` 1, then removes a lost device, whose flow rotates the team again under `av` 2. A new device of the owner joined version 1, met version 2 signed under `av` 1 while it knew `av` 2, stopped there with `keys.stale`, and reported a stop no owner had a reason to clear. After a recovery the account's own `av` moved too, so the wraps the owner had made in version 1 read as stale, the admin was no holder of it, and version 2 stopped the device as `keys.not_holder`.

A stop met in a call also ended the call. A version above it that the same pull brought, a holder's rotation of the stopped version with a wrap to this account, was not tried until another key object arrived.

A third gap showed on 2026-12-30. An owner made the team, confirmed two people and recovered on a new computer. That computer counted only wraps signed under the owner's newest `av`, and the owner had signed both confirmations under the one before, so it rotated the team to itself alone. Nothing said so. Had the owner rotated the team before, their new computer stopped at that version instead, and with no other owner or admin nobody could answer.

A wrap the account signed under the keys it left can't simply count. The lost computer still holds those keys, and a wrap it signs tomorrow looks like one the person signed last year. A server can also show an old confirmation and hide the version that left the person out. A device with a record of the team knows who held the key; a recovered one has only what the server shows.

## Decision

- **Joining.** A device that holds no version of a team picks the lowest version with a wrap to its account on first use, as before. It then reads the chain above it by the holder rule: each next version a `start` 0 record that one of the holders of the version before it signed, its holders that signer and the recipients of the wraps a holder signed. A signature there counts as it did when it was made: under a certificate that verifies, a replaced IK's older ones included, and under no `av` older than one the chain names for its account below it. A wrap is also held against every other wrap of its version that verifies, which were all made while that version was current, so a wrap a removed device signs after another holder's rotation named the account's later `av` adds no one. The chain ends at a gap, a restart, or a version that does not chain.
- **The version it takes** is the newest version on that chain that Advancing takes: its record signed under its signer's newest `av` the device knows, and its own account, under its current IK, among its holders by a wrap a holder signed under the wrapper's newest `av`. One its own account signed under an `av` it left counts too: nobody signs that version again. With none, it takes the first-use version, as before. The versions below the one it takes are historical (Rollback, What a client keeps): verified only, and read down the rings. Advancing applies from that version on, so a version above it that did not chain stops the device as before.
- **A stop met in a call.** When a call stops a team by a catch-up, it tries the versions it already holds above the stop at once, under Teams, A stopped device. One that re-confirms the device clears the stop in the same commit, through the stop flow, which queues the withdrawal of a report the server may never have had.

### Who a joined device can't prove

- **Proven and unproven.** At the version it takes, a device wraps the next key only to the holders Advancing gives. Whoever else held it when each signature counts as it did when it was made is **unproven**. The device writes them down as it joins, or as it first judges a version an approval imported, and shows them as waiting for confirmation. Later, only an unproven member's own wrap, under their newest `av`, adds another.
- **It rotates at once when nobody on the roster is unproven,** and waits otherwise. It has read the whole roster by then (0100). While it waits it reads everything, and seals nothing under a key the lost computer may have, whatever the server says is due.
- **A teammate rotates in its place.** A teammate's device counted the holders itself, so its rotation needs no trust in old signatures. Every app leaves the rotation to the member whose account moved, until the version in force is wrapped to that member's newest `av`. So an owner or admin writes that wrap to themselves, and the next teammate who syncs rotates the team to everyone, apps from before this rule included. The wrap is no rotation: the account's own devices still wait. An editor or viewer may not write a wrap, so their device reports the version, as 0100 has it, and an owner's or admin's app rotates.
- **It takes that teammate's version** when an unproven member signed it, as a device with no version would. Whoever that version is wrapped to is then proven. A version signed under an `av` its own account left, or by someone only those keys confirmed after it joined, moves it nowhere and does not stop it.
- **The person can say it instead.** Confirm on an unproven member proves them, with no new wrap when one is there already. The last one rotates the team at once. A rotation by hand is refused while someone is unproven, unless it names them to be left out.
- **After a reset nothing counts.** The recovery key ties a new `av` to the identity that signed before; a reset has no such proof, and its identity may be a thief's. The account holds no team key, waits for nobody, and is confirmed again by an owner or admin (0056, Reset). A sole owner who reset makes a teammate an admin first (0106).
- **State format 7** adds `team_joins`: per team, the version and who is unproven there. It keeps the oldest reader (0105).

## Consequences

- After a recovery, teammates see no change. The person sees them as waiting for confirmation until one of them syncs, or until they confirm each. New team passwords wait that long, as for any team that is `rotation due`.
- A team where everyone else stays away waits. One Confirm each ends it, or removing them from the team.
- An app from before this rule that already rotated to the owner alone is put right the same way: one Confirm each at that version, and everything comes back.
- What a device with no record of the team accepts is unchanged, as below: a lost computer, or a removed member whose removal the server hides, can together with the server show it a version of their own. They can't get it to wrap the team's real key to anyone.
- A device of an earlier version that joins from below a handed-over version reads the owner's old wraps as left keys, stops, and is confirmed again by the owner's app.

- A new device or one recovered with R holds the team's current key after its first pull, however many times the team's signers changed `av` before it.
- A version that does not chain is judged by Advancing from the version below it, as before: one an account the server made up signed above the history, or one a removed device signed under an older `av` than its account used lower in the chain, stops the device, and another account's restart is refused or waits for the word comparison (0064).
- A device that holds a version keeps judging every version above it by Advancing, a snapshot included. A stop there that a holder's later rotation already met clears in the same pull.
- While the newest version's signer has moved to a later `av` and its team rotation has not landed, the newest version does not pass, the device takes one below it, and Advancing stops it there until that rotation arrives and clears it. The team is `rotation due` in that window, so the honest server takes no new team secrets meanwhile.
- In that same window, a removed device's key can sign a version the chain takes, since nothing lower in the chain names its account's later `av` yet, and a version above it that a fresh signer signed is then taken. This is 0056's accepted risk of a removed member signing the next team version for members who missed the removal: a device with no version of the team has missed it. A device with no version also has no record to check a server's view against, so a server can still show it a history of its own making, as 0056's threat model states for a device recovered with R. The words a person compares stay the check.

## Alternatives considered

- **Judge every version on the way by Advancing, as before.** It stops a new device on any team whose signers changed `av`, which is every team after its first device removal, recovery or replace.
- **Take the newest version wrapped to the account directly, with no chain below it.** A version an account the server made up signed above the history would then be taken, where the chain refuses it, and a device whose account held a version would take another account's restart of it without the word comparison 0064 asks for.
- **Hold a version that fails the join instead of taking one below it.** A device would wait with no key through the window above rather than stop, but a version an old account key forged would also be held silently instead of stopping the device, which reports it.
- **Count what the account signed under the `av` it left, since the recovery key proves that `av`.** It proves the keys, not when they signed: the lost computer could confirm anyone, and the server could replay a confirmation whose removal it hides.
- **Rotate at once to whoever is proven,** as before 2026-12-30. It shuts the lost computer out sooner, and everyone it can't prove with it, until the person confirms each.
