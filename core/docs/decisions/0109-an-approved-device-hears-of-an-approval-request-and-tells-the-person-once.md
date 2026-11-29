# 0109: An approved device hears of an approval request and tells the person once

- **Status**: Accepted; amends 0056
- **Date**: 2026-11-30

## Context

[0056](0056-end-to-end-keys-per-account-and-device.md), Approving a device: a new device asks, an approved device lists the request, and the person compares five words on both. The core keeps a request a pull brings as a session record, and `approval_requests` lists the open ones.

Nothing told the app when that list moved. `keys_changed` covered the key state, the roster and the notices, but a pull that brought, ended or purged a request raised nothing. The Mac and Windows apps read the list every 5 s only while the End-to-End Encryption page was on screen, so a request reached only someone who opened Settings, and a request lasts 10 minutes.

## Decision

- **The signal.** After each pass the service engine reads the open requests and raises `keys_changed` when their set differs from the last pass's. A launch's first pass that finds one raises it too. `SyncListener` keeps its three methods, since `keys_changed` already covers a session. The set moves on the server's poll interval, or sooner on a pass a flow asks for, so no app polls.
- **The expiry.** `ApprovalRequest` and `ApprovalRequestInfo` carry `expires_at_us`, the session's end as the server set it, so an app clears its notice then with no pass.
- **Who tells.** Only an approved device: `approval_requests` refuses any other, and a device's own request is a session it never lists. iOS opens no key flows, since it offers Off and iCloud only, so it never approves and tells nothing.
- **How.** The Mac and Windows apps tell each request once:
  - while the app is not in front and Settings > Notifications is on, a system notification: `UNUserNotificationCenter` on the Mac, an app notification through the Windows App SDK on Windows;
  - while it is in front, an alert on the Mac and a bar in the window on Windows, each with Approve… and Not Now;
  - while the End-to-End Encryption page is in front, nothing, since the page lists it;
  - with notifications off, or a notification the system did not show, the request waits and the prompt tells it once the app comes to the front;
  - one prompt at a time: a second request waits until the first is answered.
- **What it says.** The device's name, its platform and the time it asked. Never the five words: they exist only once the person picks the request, and are compared only in the approval sheet.
- **Where it leads.** Approve… or a click opens End-to-End Encryption and the request's approval sheet once the page's read lists it. A request that ended meanwhile opens nothing, and the page lists what is still open.
- **When it goes.** A request that leaves the list, as approved here or elsewhere, refused, cancelled, taken by another device or purged, or that passes its expiry, withdraws its notification and closes its prompt. A sign-in change withdraws them all. At launch the app reads the notifications an earlier run left: one whose request is still open counts as told, and the rest are withdrawn after the first read.

## Rationale

- A pass already reads the key state and the roster to signal a change. The request set is one more read of the same state in the same place, so every app hears it with no new callback and no poll.
- A new listener method would change each app's callback interface for a case `keys_changed` already names.
- Told once: a person who saw the notice and chose Not Now is not asked again, and the page keeps listing the request.
- A notification shows on the lock screen and in Notification Center. The words belong next to the other device's, in the sheet.

## Consequences

- A request reaches an approved device within a poll interval while the app runs. One made while it was closed is told after the next launch's first pass, if it has not expired.
- `keys_changed` fires a few more times, and each key page reads again then.
- Only notifications outlive a run, so a request told by a prompt alone is told again after a relaunch within its 10 minutes.
- An app hears only while its sync service runs. Until #4735, the Windows app opens it at launch only on TablePro Sync, so a PC with TablePro Sync off tells requests once a page such as End-to-end encryption or Team Library opened it.
- Linux has no keys page yet and tells nothing.
