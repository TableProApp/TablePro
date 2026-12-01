# 0085: The device's own value outlives a review, a deletion it keeps and a group a pull deletes

- **Status**: Accepted; amends 0044, 0054, 0067, 0071, 0079 and 0080; a review row on iCloud and in the personal scope amended by 0114
- **Date**: 2026-11-29

## Context

Three findings were left open by [0082](0082-a-team-conflict-decides-the-members-it-contests.md), [0080](0080-team-secrets-follow-their-connection-s-conflict-and-an-edit-names-what-it-changes.md) and [0067](0067-connection-projects.md).

- [0044](0044-sync-through-one-service-run-by-us-or-on-premises.md), Fields a pull applies only with approval, has the diff leave a waiting or refused member at the base's value, so the device never pushes its old value back over the pulled one. The approval row named only the member, so a value the person set after the pull was held back too. An owner who set a team connection's port while a teammate's port waited in the review never sent it, and a refusal kept the person's next edit on the device as well.
- 0080, Consequences: a deletion pulled against an edit here deleted the envelopes the edit left unchanged, so Keep Mine brought the connection back without its password.
- 0067 has a pull never normalize, and [0071](0071-connection-projects-sync-and-keep-their-stored-order.md) leaves a synced member's project to its own record. A Local only member of a group a pull deletes has no record, so it kept the id of a group the library no longer held and read as in no project, while the device that deleted the group kept its members in the group's project.

## Decision

### A review row holds back the value it kept (0044; 0054, Rules for both providers)

- A waiting row keeps the store's value of its member as the pull held it back, as a refusal keeps the value it kept. The row holds the member back only while the store still holds that value. The diff and the merge then read the base's value, as before.
- A value the person sets after the pull is their edit: the diff sends it and the merge reads it as the device's side. The review lists the row until the server holds that value: the write the server takes ends it, and so does a pull that brings it, as when the answer to that write was lost.
- A refusal keeps the value the row held back, so a value the person set since still goes up.
- A discard puts each member a row asks about back at the value the row kept, so nothing lands unasked and the review still asks.
- A pull that asks the same value again keeps the store's value as it is then.
- Both providers.

### The state file

- The kept value goes in the approval row's third column, the one a refusal already uses. The columns and their order stay, so the digest, the MAC and schema version 2 stay, and no migration runs.
- A waiting row an earlier build wrote reads with no kept value and holds its member as before, until a pull asks it again.
- 0.89.0-beta.2 and beta.3 are the only released builds that read the state file, and neither reads a waiting row with a kept value: its pass fails on that row. Sparkle never downgrades, a beta turned off goes back to 0.88, which has no state file, and no Windows or Linux build with the file has shipped. A bump to schema 3 would make those betas refuse every state file instead of only one holding such a row.

### Keep Mine against a deletion keeps the connection's envelopes (0080)

- While a team connection waits for Keep Mine or Keep Theirs against a teammate's deletion, a pulled deletion of its envelopes still takes them out of the store, as the team did. The copies the store held go into the Team Library's own record of the team, `kept_envelopes`, sealed as the team held them. Nothing plaintext is written.
- Keep Mine puts back each kept copy that opens for the kept connection, unless the store holds one of this device's own for it, which the choice settles as before. It goes up after the connection's write is taken, sealed again under the team key's current version when the key moved on ([0079](0079-team-connection-secrets-go-up-sealed-with-a-publish-and-open-at-use.md)).
- Keep Theirs and a discard drop the kept copies, and so does a pass that leaves the connection with no open conflict against a deletion. Only the store's copies go up, so a kept one never goes over a teammate's newer password.
- A teammate's delete sends a connection's envelopes just before the connection, so a pull meets them together, in one page. An envelope deletion a pull applies before it meets the connection's deletion is not kept, since nothing then says the deletion will be contested.
- `kept_envelopes` is an optional list of `team_library.json`. A 0.89 beta drops it on its next write, and Keep Mine there brings the connection back without the password, as before.

### A pulled group deletion keeps a Local only member's project (0067; 0071)

- A pull that deletes a group moves the members no record carries, Local only connections and samples, to the top after the connections already there, in the project the group gave them. That is what the deleting device did for the members it sent.
- A member of a subgroup goes with the first deletion above it: when the subgroup's own deletion comes in a later write, the group that led to the project is gone by then.
- A synced member still takes its group and project from its own record, so nothing goes up that this device did not edit.

## Consequences

- A port set while the team's port waits in the review goes up as the person's edit, and the review item goes once the team takes it.
- A value set to exactly the pulled one sends nothing, so it stays listed until a pull of the record or a decision ends it; either answer changes nothing.
- An older beta installed by hand after this build fails its passes on such a row until a newer build runs again.
- Keep Mine against a deletion brings the connection back with the password the team held for it before the deletion.
- A Local only connection stays in its project when another device deletes its group.

## Alternatives considered

- **End the row as soon as the store's value changes.** A discard after that would put the team's value in the store unasked, which 0082 rules out.
- **Clear the review row when the team library publishes over it.** Only Team Library would be fixed; a personal connection's host edited in the app, on either provider, would still be held back.
- **Keep the team's copies in the store while the choice waits.** They would read as this device's own envelopes, so a pull that brings the teammate's new copy of the connection would send the old password over the new one.
- **Keep Mine reads the password from the app.** The connection may have been published from another device, and an editor's copy has no saved connection here.
- **Release every member of a deleted group, synced ones too.** Their own records already carry their place, and a release written before those records land would go up as an edit this device never made.
