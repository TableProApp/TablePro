# 0046: Reviewing changes that wait for approval

- **Status**: Accepted; amends 0029; the review of a person's own changes superseded by core 0114
- **Date**: 2026-11-29

## Context

A pull does not apply a connection's destination, its startup commands, a looser Safe Mode or AI policy and the other values the core holds back until the person approves them ([core 0044](../../../core/docs/decisions/0044-sync-through-one-service-run-by-us-or-on-premises.md), Fields a pull applies only with approval). The core lists them per record with a digest of what it listed, decides a record whole by that digest and signals each change of the list ([core 0066](../../../core/docs/decisions/0066-the-state-file-keeps-refused-changes-and-per-kind-refills-and-the-engine-rulings-are-settled.md)). The team scopes hold teammates' values the same way, whatever the personal provider. [0029](0029-tablepro-sync.md) showed only the count. The macOS app's review sheet is the reference.

## Decision

- **Interop.** `TableProSync.GetApprovalsAsync` gives a `RecordApproval` per record, the personal provider's first, each field with this device's value and the pulled one as JSON text. `DecideRecordApprovalAsync` sends the record's digest back. The core's approvals signal reaches `ReadChangesAsync` as `SyncChanges.Approvals` with `Status`, since the status counts them.
- **Model.** `SyncApprovals` in `TablePro.App.Model` ports the macOS app's `SyncApprovalsModel`: the count from the open service's status, the list read only while something waits, a generation so a read a decision overtook changes nothing, one decision at a time, Approve all in the order shown that leaves a record a pull changed meanwhile and stops at a choice not saved, `sync.unknown` as done and `sync.changed` as "changed again". `SyncHost.ApprovalsChanged` reads it again after the signal and when the service opens or closes. An approval reads the library again, as it writes the stores the Connections page shows.
- **Presentation.** `SyncApprovalItems` ports `SyncApprovalPresentation` and `SyncApprovalVisibility` with this app's connection form as the rule: the destination first, the form's names and choices, new records without the values they leave unset, a list of objects one line per object, a hidden character as its code point. Windows connects through the core, so it shows the values the Mac hides because its own drivers never read them (the authentication mode where the engine offers Windows authentication, the TLS host name where the engine takes one, the connection options), and hides those the core does not apply to the engine, the macOS drivers' own fields among them, except SQL Server's sign-in, which the core reads. A record type the core does not hold shows every value. A value the pull leaves as it was, by its JSON and never by its words, shows no row; an empty value reads apart from none, which the core reads otherwise; a record left with no row says that nothing this computer uses changes. The AI options this app's Settings has read in its words. This app shows no profiles, so a profile reads by name only when it waits beside the connection.
- **Page.** Review in Settings > Sync opens a page in the window, as the end-to-end encryption page does: Your library and Team Library sections, a SettingsExpander per record with Don't apply and Approve and a card per value, from this PC's value to the pulled one, and Approve all, which is never the default button and asks nothing. The page leads back to Settings once the last record is decided. Review shows beside the status while anything waits; with no status, as with sync off and Team Library values waiting, the count gets a card of its own.
- **Vaults.** Once a team has a second vault ([0065](0065-team-vaults-in-the-lists.md)), each vault has a section of its own under its name, in the lists' order, and each record says which vault it came from.

## Rationale

- **A page, not a dialog.** A new PC can pull a whole library that waits, and WinUI shows one ContentDialog at a time; the keys pages already open in the window.
- **Per record.** The core lands a new record only with all of its values, and a field decided alone could leave a connection signing in to a new host with the old user.

## Consequences

- A value the core sends here is never a secret, so no row is hidden as one.
- The UI tests run signed out, so the page is reached only signed in; its rules are covered by the model's tests.
