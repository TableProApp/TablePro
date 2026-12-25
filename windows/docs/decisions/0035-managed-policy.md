# 0035: Managed policy from the registry, and the policy and grace notices

- **Status**: Accepted; amends [0029](0029-tablepro-sync.md) and [0036](0036-signing-in-to-a-company-server.md); amended by [0062](0062-usage-data.md), where `UsageDataAllowed` turns usage data off
- **Date**: 2026-11-29

## Context

[Core 0055](../../../core/docs/decisions/0055-managed-policies-for-the-sync-provider-and-tablepro-app-traffic.md) gives Windows five keys, `AccountServerURL`, `AllowOtherAccountServers`, `PersonalSyncProvider`, `UsageDataAllowed` and `UpdateChecksAllowed`, as values under `SOFTWARE\Policies\TablePro\TablePro`, read from HKLM, then HKCU, a list as a subkey of `REG_SZ` values named 1, 2, and so on. The host passes the raw values and the core applies them. Until now the app passed none, so a company server and a required provider could not be set by an organization. The macOS app reads its profile keys in `ManagedPolicy.swift`, holds the provider to them in `SyncProviderPolicy.swift`, and its Sync pane states the policy, the uploads paused and a company server's grace.

## Decision

- **Templates.** `windows/policy/TablePro.admx` with `en-US/TablePro.adml`: a text box for the server, an enabled or disabled policy for each boolean, a list box for the providers, every policy for the machine and the user.
- **Reading.** `ManagedPolicyReader` in `TablePro.App.Model` takes each key from the first hive that has it. A `REG_SZ` is a string, a `REG_DWORD` of 1 or 0 a boolean, and anything else is absent and logged by its key's name. A list comes whole from one hive, and an entry that is not `REG_SZ` is skipped and logged.
- **An emptied list is no list.** Group Policy empties the subkey when the policy is disabled, so an empty subkey reads as absent rather than as no provider. `off` alone forbids every provider.
- **A key the app may not read** refuses the whole policy (`ManagedPolicyArg::Refused`), so a denied read never drops the organization's values; so does a read that keeps failing after three tries. Only a value deleted between listing and reading it counts as absent.
- **When it applies.** The values are read before the account opens and go in its configuration. `RegisterGPNotification` signals each time Group Policy applies machine or user policy, after its writes are done; the values are read again then and a change goes to `TableProAccount.ApplyPolicy`. A value an MDM or a script writes some other way applies at the next launch, as core 0055 allows for a change the OS does not report.
- **The provider.** `ManagedPolicy.SyncChoices` and `SettledProvider` call the core's `personal_sync_choices` and `settled_sync_provider`. One choice or none locks the Sync box with "Managed by your organization", or says the policy could not be read. A provider taken away is turned off at once, keeping the data, and an upload to it is refused. A required TablePro Sync never starts by itself: while signed in with the plan, the section asks the person to review the first upload, and otherwise shows the plan gate.
- **The server.** The core resolves it from the values, so the Server card and the company-server dialog of 0036 follow them with no change of their own.
- **Updates.** `UpdateChecksAllowed=false` puts the updater in a managed state: no check at launch, daily or when asked, the channel box disabled, and Settings says the organization manages updates.
- **Usage data.** The value goes to the core with the others; this app sends no usage data.
- **Notices.** The Sync section adds a company server's grace with its end date, and words uploads paused by a company server's license apart from a lapsed plan, as the macOS pane does. It names the Team Library conflicts that wait after the approvals, in place of Up to date or under a pass, with Resolve... beside Review..., as the macOS pane does since #4722.

## Rationale

- **The core decides.** The choices, the forced provider and the server come from one rule in the core, so a profile and a GPO give the same result on every app.
- **The registry, read whole.** Both Group Policy and an MDM's ADMX ingestion write there, and each hive is read at once.
- **Group Policy's own event.** It fires once a refresh is written, so no half-written list can force a provider for a moment. Watching the keys themselves needs a watch that follows each key's creation, deletion and ACL, with a race at each step.

## Consequences

- An organization deploys the templates from `windows/policy`; the docs say where.
- A policy an MDM delivers without Group Policy takes effect when TablePro next starts.
- A new account server takes effect at the next launch, as core 0047 has it.
- The interop tests check the policy against the real core; the reader and the Sync section's rules run against fakes in `TablePro.App.Model.Tests`. A real GPO on a Windows VM is checked by hand.
