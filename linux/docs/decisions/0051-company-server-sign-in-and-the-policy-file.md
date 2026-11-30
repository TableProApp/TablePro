# 0051: The Linux app signs in to a company server and reads the organization's policy file

- **Status**: Accepted; amends 0008 and 0038
- **Date**: 2026-11-29

## Context

Until now the Linux app signed in to tablepro.app only: `ServerSettings::Fixed`, one keyring item for the refresh token, no managed values ([core ADR 0047](../../../core/docs/decisions/0047-the-apple-apps-sign-in-through-the-core.md), Fixed servers). A self-hosted install runs its own account server ([core ADR 0044](../../../core/docs/decisions/0044-sync-through-one-service-run-by-us-or-on-premises.md)), and an organization names it, and what else the app may do, through managed values: the keys of [core ADR 0055](../../../core/docs/decisions/0055-managed-policies-for-the-sync-provider-and-tablepro-app-traffic.md), which Linux reads from `/etc/tablepro/policy.json` under 0044's ownership and mode rules, or, in the Flatpak build, from the `app.tablepro.TablePro.Policy` extension. The maintainer started Linux sync parity before `linux-v0.1.0` on 2026-11-29, as for Windows on 2026-11-26.

## Decision

### The server

- A release build passes `ServerSettings::Resolved` with the values read at launch and the release license keys, and opens the account with `Account::open`. A development build that names a local stack keeps `ServerSettings::Fixed` and gets the values through `apply_policy`.
- Preferences > Account, signed out on tablepro.app, offers **Use a Company Server…**: an `AdwAlertDialog` with one address field, Continue enabled only for an https origin (or http on this computer). The core runs discovery and keeps the choice. On a company server the page says **Sign In to &lt;host&gt;** and offers **Use TablePro's Server Instead**, unless the organization holds the app to its server; then it names the server and says the organization set it. Signed in on a company server, the page shows its license: verified, valid until, or expired.
- Each server error has its own sentence (`ui/error_text/account.rs`).

### Refresh tokens

- Each sign-in keeps its refresh token in a keyring item of its own: `kind=account_sign_in_token` and `sign_in=<SignInKey>`, the 16 hex characters the core derives from the API and the account file.
- The item every earlier build kept (`kind=account_refresh_token`, no key) becomes tablepro.app's: the first load of tablepro.app's sign-in moves it into its keyed item and deletes it, and a delete of tablepro.app's sign-in deletes both.
- The new kind keeps the two apart. The Secret Service matches any item that carries the attributes asked for, so an old-item search on `kind=account_refresh_token` alone would otherwise find the keyed items too.

### The policy file

- `tablepro_linux_platform::policy` reads `policy.json`. A FIFO in its place fails the file check, since the file opens non-blocking:
  - The host build reads `/etc/tablepro`. The folder and the file must be owned by uid 0 and writable by neither group nor others.
  - The Flatpak build reads `/app/etc/tablepro`, where Flatpak mounts the extension. The owner must not be the person's uid: a root-owned file shows as the overflow uid inside the sandbox.
  - Flatpak prefers a person's own copy under `$XDG_DATA_HOME/flatpak/extension` and hides that folder from the sandbox. A copy that links to a root-owned folder with no policy in it would pass the owner check as no policy. So the app reads where the mount came from in `/proc/self/mountinfo`: its root must be `/etc/tablepro`, the folder 0044 has the administrator link the extension to, or a system extension's own `<arch>/1` inside a `flatpak/extension/app.tablepro.TablePro.Policy/` folder, which only root can make. Any other source refuses, a folder of the extension's tree other than `<arch>/1` included, since it holds no policy. With nothing mounted, the folder is the build's own empty mount point and there is no policy, before any owner check: a person's own installation (`flatpak install --user`) owns that folder. A host whose `/etc` is a file system of its own shows a root other than `/etc/tablepro` and is refused; its administrator puts the files in the system extension folder itself.
  - The file opens with `O_NOFOLLOW` under the folder's descriptor, and both checks run on what was opened.
  - No folder or no file is no policy. A symbolic link, another owner, group or other write, a file over 64 KiB, a top level that is not an object, a duplicated key or JSON that does not parse refuses the source: the app passes `ManagedPolicy::Refused`, logs the reason under `account.policy_refused`, and the account page says the policy could not be read.
  - Of 0055's keys, Linux reads `AccountServerURL`, `AllowOtherAccountServers`, `PersonalSyncProvider`, `UsageDataAllowed` and `UpdateChecksAllowed`. A value of another type, or a list entry that is not a string, counts as absent and is logged under `account.policy_ignored`. Other members are left alone.
- `PolicyService` reads the file at launch and again on every change `GFileMonitor` reports, attributes included, since an owner or mode change can refuse the file. It watches the file, and the folder through its parent, since a file monitor does not report the folder's own owner or mode. The account applies a change off the runtime's threads, since the policy gate blocks its caller. Inside Flatpak the extension mounts at launch, so a change applies at the next one.
- What the values withhold applies at once:
  - `UsageDataAllowed=false` stops usage data and shows the Preferences switch off and locked, with the person's own setting kept.
  - Held to a company server, the AI model catalog stops refreshing from tablepro.app. The core already stops share-link reads.
  - `PersonalSyncProvider` waits for sync, which follows in its own change. `UpdateChecksAllowed` has nothing to stop: Linux makes no update checks.
- Both Flatpak manifests declare the extension (`directory: etc/tablepro`, `version: 1`, `no-autodownload`), and the Flatpak build installs the empty mount point, since `/app` is read-only at run time. `build-aux/tests/test_flatpak_policy_extension.py` holds the manifests, the mount point and the path the app reads to each other.

### Trust

- A company server's TLS goes through the system's trust, as every account call does. Under Flatpak that is the runtime's bundle, where a CA added on the host is not visible (`ARCHITECTURE.md`, Trust). An organization whose server has a private CA installs the host build, or adds the CA to the runtime the way its Flatpak setup provides. `docs/releasing.md` checks the Flatpak build against an enterprise root before release, as 0044 asks.

## Rationale

- **The core decides.** The host reads its channel and passes raw values, as 0055 has every host do; the server rules, the hold and the refused state are the core's.
- **A refused source is not absence.** A file a person could write or swap would otherwise let them drop the organization's policy.
- **A keyed item per sign-in.** One item would hand tablepro.app's token to whatever server a choice named (0047). Moving the old item keeps every signed-in person signed in across the update.

## Consequences

- An organization can hold Linux devices to its server and turn usage data off, from the same keys as the other platforms.
- A Linux device whose policy source is refused signs in nowhere until an administrator fixes it (0055).
- A build before this one ignores the policy file. An organization that relies on it requires this build.
- The manifests' `add-extensions` adds to what [0008](0008-flatpak-sandbox-permissions.md) has the Flatpak declare; it grants no permission. The account page's server rows amend [0038](0038-account-page-and-license-ask.md).

## Alternatives considered

- **`--filesystem=host-etc` for the Flatpak.** It exposes the host's whole `/etc` to read one file; 0044 rules it out.
- **Ignoring a refused file.** 0044 had that, and 0055 reversed it.
- **Keeping the old item for tablepro.app with a `sign_in` attribute added to new items only.** A search for the old item would match every keyed item, since the Secret Service matches on a subset of attributes.
