# 0082: A team conflict decides the members it contests

- **Status**: Accepted; amends 0044 and 0051
- **Date**: 2026-11-29

## Context

[0044](0044-sync-through-one-service-run-by-us-or-on-premises.md), Fields a pull applies only with approval, has a pulled change to a destination member wait for the person, and [0051](0051-sync-protocol-and-record-rules.md), Conflict rules, has a member both sides changed in a team scope wait for Keep Mine or Keep Theirs. E2E finding F37 met both at once. An owner moved a team connection's port while offline and quit. A teammate moved the port elsewhere, and the owner's next launch pulled it. The engine opened the conflict, and also put the teammate's port in the review: "Port, from 6000 to 56432". After a relaunch no publish answers with the conflict, so the review item was what the owner met. Reject kept the owner's port as a value this device keeps to itself, so it never went up, and Approve took the teammate's port while the conflict stayed open.

Keep Theirs had a second fault. The choice's copy took every member it did not contest from the store, and the store holds a member that waits for approval at its old value. The waiting row then read as settled, and the next push sent the old value back over the teammate's newer one.

## Decision

- A member an open conflict contests waits only for Keep Mine or Keep Theirs. No approval row asks about it, and a waiting row it had goes. The store keeps this device's value in it, never the pulled one unasked. A refusal kept as this device's value stays for the choice to settle.
- Keep Theirs answers for the values the conflict showed in the members it contests, so the store takes them with no review. Against a deletion it answers for the whole copy, as Keep Mine does. On a record the store lacks, the answer is kept as an approval until the rest of the record is decided.
- A discard gives the record back to the team's copy without showing it, so it answers for nothing: the contested values wait in the review as any pulled value does.
- A publish while a conflict is open makes its copy this device's side. A member that copy now contests keeps this device's value in the store and loses its waiting row, as a pull leaves it.
- The members a choice does not decide keep their approval rows. Keep Theirs reads each at the value its row waits for, so the row keeps waiting and the store's old value never goes up as an edit.
- The Mac no longer approves the shown values itself after Keep Theirs: the choice does it in the core, for every platform.

## Consequences

- After a relaunch, an unsent edit that meets a newer team value shows as the conflict alone. Keep Mine sends it, Keep Theirs takes the team's.
- Windows, which never approved after Keep Theirs, no longer leaves the chosen values waiting in the review.
- A value the teammate changed in a member this device did not change still waits in the review after either choice.

## Alternatives considered

- **Keep both and word the review item as a conflict.** The two answers would still disagree, and a rejection would still keep the person's own edit off the team.
- **Apply the pulled value of a contested member and keep the device's in the conflict row, as for other members.** A server could then move a connection's destination without the person, which 0044 rules out.
