# 0112: A license key's sign-in says so, and the account sign-in replaces it

- **Status**: Accepted; amends 0016, 0047 and 0051; the Team Library records a license key's sign-in gets amended by 0152
- **Date**: 2026-12-01

## Context

A Mac that updated from the license key era signs in by trading its stored key ([0047](0047-the-apple-apps-sign-in-through-the-core.md), The Mac's flows). tablepro-cloud marks that refresh token family `license_key` and names it in every access token's `auth_method` (its api.md, OAuth). [0051](0051-sync-protocol-and-record-rules.md), Interactive sign-in, keeps such a sign-in out of the personal and history scopes and refuses its key objects, envelopes and team operations with 403 `interactive_sign_in_required`.

The 0.89.0 betas got this wrong on every surface. Nothing in the account read `auth_method`, so no app knew how it was signed in.

- The scopes body lists no personal scope for a license key's sign-in. The key service read that as [0016](0016-tablepro-accounts.md)'s plan without keys, `KeyState::NotIncluded`, and the Mac said "Your plan doesn't include TablePro Sync." to people whose plan includes it. Check Again could never pass.
- The End-to-End Encryption page said the same. A Team Library publish left passwords out "until an owner or admin confirms your keys", which no one can do. A team's keys page listed every member as unknown, since the member list is a team call.
- The Mac refused any sign-in over a sign-in, and offered none, so the person had no way out but Sign Out, which deletes the Team Library data and sets the key aside.

No earlier decision said what an app shows for this sign-in or how it becomes the account's own.

## Decision

### The method

- `SignInMethod` (`Interactive`, `LicenseKey`, `DeviceCode`) is read from each access token's `auth_method` claim, unchecked, as the account reads `aud` and `sub`: the token came from the token endpoint over TLS and the API checks it. Any other value, or none, is unknown.
- `SignedIn::method` holds the last token's. A restore has none until the first refresh, which `run` makes at launch, so a sign-in made by any older build is read the same way. The account file does not keep it: the server says it on every token, and a launch with no network syncs nothing either way.
- A refresh, a renewal or a step-up keeps the session and publishes nothing else, so a method it changes is set on the status the account holds, in place. The FFI's `AccountStatusInfo::sign_in_method` carries it.

### What the core says

- **Key state.** A device whose last scopes body was served to a license key's sign-in, and that holds no pin of its account, reads `KeyState::InteractiveSignInRequired` in place of `NotIncluded`, `NoKeys` or `NeedsApproval`: a genesis, an approval and a recovery all write key objects. The transport reads the method from the token the body came back for (`ScopesAnswer::Body::served_to`), so the state is the server's answer to that sign-in and never an earlier one's. `NotIncluded` keeps its meaning, a plan without keys. A device that holds a pin keeps its state.
- **Team secrets.** A seal the keys refuse under such a body is `SecretsLeftOut::InteractiveSignInRequired`, `sync.team_library.interactive_sign_in_required`, not `NotConfirmed`.
- **The renewal.** `Account::renew_sign_in` is the step-up's flow with no challenge: the sign-in page for the account signed in, whose tokens replace this sign-in's only for the same account. Another account in the browser is `account.step_up_other_account` with its tokens revoked. The session id, account and entitlement stay, the license key's family is revoked, and the device registers again, which binds the new family to the same row and keeps its slot (tablepro-cloud's api.md, `POST /v2/devices`). A page left open until the wait ends is `account.sign_in_timed_out`. A registration that fails after the tokens are taken leaves the sign-in bound to no row, so the status carries it as a failed refresh and the next refresh, an hour on, registers again; the step-up does the same. The renewal never goes through `commit_sign_in`, which drops the entitlement and the device until the new one registers and takes any account.

### What the apps do

- Only the Mac can hold a license key's sign-in: no other app calls the exchange, and none passes a legacy entitlement file. Linux and Windows take the new fields and state and show nothing for them. Windows reads the key state through its default arm as unknown.
- The Mac gates TablePro Sync on the method: with `service_sync` in the entitlement and a license key's sign-in, the gate says "This Mac signed in with a license key" and offers Sign In…, which runs the renewal. Choosing TablePro Sync asks this way and opens the move once it went through. iCloud and Team Library records stay open: the server takes both from such a sign-in.
- Every surface the sign-in stops says the same and offers the same Sign In…: the move sheet's keys step, which moves on once signed in; Settings > Account, whose identity row says "Signed in with a license key"; the End-to-End Encryption page; a team's keys page, which shows no roster it cannot read; a Team Library publish that left passwords out; a device removal the server refused for want of keys; and `sync.interactive_sign_in_required` wherever an app words sync codes.
- A renewal whose tokens were taken stands, whatever failed after: the Mac refreshes at once to register the row, and the status says if that failed too.
- After a renewal the Mac announces an interactive sign-in, so the sync service opens again and its next pass reads the scopes the new sign-in gets, and sets a stored key aside as Sign Out does, so no later launch trades it again. A move sheet open under the same session stays open.
- A license key signs in only a Mac that is signed out: Use License Key… is unavailable while signed in. A stored key's exchange waits while the person signs in with the account, so it never takes that sign-in's place.

## Consequences

- A person on a license key's sign-in reaches TablePro Sync with one sign-in, keeps the Mac's data, its iCloud sync and its slot, and leaves no `license_key` family behind.
- An offline launch shows a license key's sign-in as the account's until the first refresh. Nothing it offers then needs the server.
- The step-up and the renewal share one flow, so a fix to one is a fix to both.

## Alternatives considered

- **Keep the method in `account.json`.** An offline launch would know it sooner, but the file would hold a second copy of what every token says, and nothing gated on it works offline.
- **The core's feature gate answers for `service_sync`.** The account knows feature codes only as strings. Which feature needs the personal scope is the app's product knowledge, and only the Mac can hold this sign-in.
- **Each app reads `NotIncluded` with the method.** The core would still say the plan has no keys, and every app would have to know to doubt it.
- **Sign Out, then the account sign-in.** Sign Out deletes the Team Library data and unsent edits, and asks about them first. A same-account renewal needs neither.
