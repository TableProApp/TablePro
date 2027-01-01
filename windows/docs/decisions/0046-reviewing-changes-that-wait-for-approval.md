# 0046: Reviewing changes that wait for approval

- **Status**: Accepted; amends 0029; the review of a person's own changes superseded by core 0114
- **Date**: 2026-11-29

## Context

A pull does not apply a connection's destination, its startup commands, a looser Safe Mode or AI policy and the other values the core holds back until the person approves them ([core 0044](../../../core/docs/decisions/0044-sync-through-one-service-run-by-us-or-on-premises.md), Fields a pull applies only with approval). The core lists them per record with a digest of what it listed, decides a record whole by that digest and signals each change of the list ([core 0066](../../../core/docs/decisions/0066-the-state-file-keeps-refused-changes-and-per-kind-refills-and-the-engine-rulings-are-settled.md)). The team scopes hold teammates' values the same way, whatever the personal provider. [0029](0029-tablepro-sync.md) showed only the count. The macOS app's review sheet is the reference.

## Decision

- **Interop.** `TableProSync.GetApprovalsAsync` gives a `RecordApproval` per record, the personal provider's first, each field with this device's value and the pulled one as JSON text. `DecideRecordApprovalAsync` sends the record's digest back. The core's approvals signal reaches `ReadChangesAsync` as `SyncChanges.Approvals` with `Status`, since the status counts them.
- **Model.** `SyncApprovals` in `TablePro.App.Model` ports the macOS app's `SyncApprovalsModel`: the count from the open service's status, the list read only while something waits, a generation so a read a decision overtook changes nothing, one decision at a time, Approve all in the order shown that leaves a record a pull changed meanwhile and stops at a choice not saved, `sync.unknown` as done and `sync.changed` as "changed again". `SyncHost.ApprovalsChanged` reads it again after the signal and when the service opens or closes. An approval reads the library again, as it writes the stores the Connections page shows.
- **Presentation.** `SyncApprovalItems` ports `SyncApprovalPresentation`: the destination first, the form's names and choices, a list of objects one line per object, a hidden character as its code point. Every value that waits shows, by its key where the form has no name for it. The form's rules for hiding a row don't apply here, since approving applies the value all the same and the core can connect with one the form has no row for. A new record leaves out the values it doesn't set. A value the pull leaves as it was, by its JSON and never by its words, shows no row. An empty value reads apart from none, which the core reads otherwise. Two values that read alike because they differ in a part never shown say so. A new connection that goes without SSL/TLS gets a row for it, since a team's copy leaves SSL/TLS out while it is off. A new connection whose SSH settings don't turn the tunnel on gets a row that says it is off. A new connection to a database server without a host gets a row that says localhost, which the core opens then; libSQL takes its host from its URL and gets none. A value the core doesn't read from a team's copy, by its `team_copy_reads`, an encryption mode for a database without one and a member another kind of tunnel reads say that nothing uses them, since approving still keeps them in the record. A record with nothing to show can't be approved. The AI options this app's Settings has read in its words. This app shows no profiles, so a profile reads by name only when it waits beside the connection.
- **Page.** Review in Settings > Sync opens a page in the window, as the end-to-end encryption page does: Your library and Team Library sections, a SettingsExpander per record with Don't apply and Approve and a card per value, from this PC's value to the pulled one, and Approve all, which is never the default button and asks nothing. The page leads back to Settings once the last record is decided. Review shows beside the status while anything waits; with no status, as with sync off and Team Library values waiting, the count gets a card of its own.
- **Vaults.** Once a team has a second vault ([0065](0065-team-vaults-in-the-lists.md)), each vault has a section of its own under its name, in the lists' order, and each record says which vault it came from.

## Rationale

- **A page, not a dialog.** A new PC can pull a whole library that waits, and WinUI shows one ContentDialog at a time; the keys pages already open in the window.
- **Per record.** The core lands a new record only with all of its values, and a field decided alone could leave a connection signing in to a new host with the old user.

## Consequences

- A value the core sends here is never a secret, so no row is hidden as one.
- The review lists only the values that wait. When a conflict choice already settled the SSH tunnel's switch or the encryption mode of a connection new to this PC, its added row says Off although the connection will use it. When one already settled the tunnel's target kind (`awsTargetKind`) as a tag, the tag key and value read "not used by this tunnel" although they are used.
- The UI tests run signed out, so the page is reached only signed in; its rules are covered by the model's tests.
