# Releasing

The macOS app, its registry plugins, the static libraries and the manual iOS flow. Linux: `linux/docs/releasing.md`. Windows: `windows/RELEASING.md`. Commands run from the repository root; a path in prose is relative to `apple/`. An agent runs them when the maintainer says to release. The maintainer decides what ships and whether it is critical.

## Channels

- One EdDSA-signed appcast, `https://updates.tablepro.app/appcast.xml`, carries stable and beta items. The app takes betas only while Settings > General > Get beta updates is on.
- Each version ships per arch: `TablePro-<ver>-arm64` and `-x86_64`, each a `.dmg`, a `.tar.xz` and a `-dSYMs.zip`. Earlier versions from 0.82.0 shipped one universal app as one item.
- The feed carries two items per version: arm64 first, gated by `sparkle:hardwareRequirements`, then x86_64 ungated. Sparkle takes the first of two equal versions, and an Intel Mac skips the gated one. `generate_appcast` refuses two archives of one version, so `feed.py` runs it once per arch and puts the arm64 item before the x86_64 one.
- `build.sh`/`package.sh` take an arch (none builds both) and `release.yml`'s App job is an `arm64`/`x86_64` matrix.
- A stable rolls out in phases of 21600 s. A beta is not phased and is a GitHub prerelease.
- Critical means a security fix or data loss, nothing else: ` [CRITICAL]` on the version's `CHANGELOG.md` heading, never on a beta. Later stables carry it forward.
- The legacy `appcast.xml` on `main`, the feed of apps up to 0.81, ends at 0.82.0. No release writes it.

## Storage check

Sparkle never downgrades, so a release never writes storage the previous stable cannot read, apart from the one exception in `.claude/rules/storage.md`. Before beta.1, before every stable, and on a pick that touches the paths of `.claude/rules/storage.md` or `.claude/rules/sync.md`, list the commits on those paths and read each for a changed storage or sync format:

```bash
awk -F'"' '/^  - "/ {print ":(glob)" $2}' .claude/rules/storage.md .claude/rules/sync.md \
  | xargs git log --oneline --no-merges v<previous stable>..<commit> --
```

Such a change stops the release until a fix lands on `main`.

## Versions

- A tag is `vX.Y.Z` or `vX.Y.0-beta.N`, N from 1 to 98, MINOR at most 999, PATCH at most 99. There is no `-rc`.
- The build is `((MAJOR*1000+MINOR)*100+PATCH)*100+R`, R being N for a beta and 99 for a stable: `v0.83.0-beta.1` is 830001. A local build is `0.0.0-dev`, build 1.
- `python3 apple/scripts/release/version.py parse <tag>` prints the version, build, channel and line. `version.py check <tag>` is the gate `verify` runs; read it for the rules.

## Branches

- `release/X.Y` is cut from `main` at beta.1 and closes when X.(Y+1).0 ships. A later security or data-loss fix for its users ships as a critical patch on the current line.
- Every fix lands on `main` first. A pick is one fix per PR, never a `feat` or a PluginKit bump. A patch takes only a regression from the previous stable, a crash, a plugin that fails to load, a security fix or data loss.
- `release/0.82` predates the move into `apple/` and follows the `RELEASING.md` on that branch: paths at the root, no `ci.yml`, and a `verify` that waits up to 240 min for green macOS Tests, iOS and Package Tests and Release Build push runs covering the tag. A pick from `main` relies on rename detection.
- A line push runs the suites whose paths changed since the line's last green CI push run; the first push of a line runs them all. A release PR's merge changes only the changelog, so it runs Lint only.
- `version.py check` accepts a test job the tag's run left out when the job passed at an ancestor on the line and its suite has not changed since.
- `release/0.86` and older lines run every suite on every push, so a tag had its own test runs (#3584). That re-ran 77 to 114 min of tests after each release PR, so later lines filter like `main`.

```bash
git fetch origin && git switch -c backport/<PR>-X.Y origin/release/X.Y
git cherry-pick -x <merge commit> && git push -u origin HEAD
gh pr create --base release/X.Y --title "$(git log -1 --format=%s <merge commit>)" --body "Pick of #<PR>."
gh pr merge --auto --squash
```

## Train

- Monday: promote the newest beta if it is at least 72 h old with no open regression issue, then cut the next beta.1.
- Patches Tuesday to Thursday.
- Friday to Sunday: critical fixes only.
- Triage a regression within one working day.

## Tagging

A tag goes on a line commit once that commit's CI push run is green. Tags never move, so the tag is checked before it leaves the machine: `version.py check` runs the same gate as `verify`.

```bash
apple/scripts/release/tag.sh <tag> <commit>
```

- It waits for the line's CI push run on the commit, signs the tag, runs `version.py check`, pushes the tag and watches its Release run. A failed check deletes the local tag: fix the cause and run it again.
- Release jobs get no priority on hosted runners: they queue behind every macOS job already waiting. Run it when no other CI run is in flight (`gh run list --workflow ci.yml --status in_progress`, then `--status queued`). Merge nothing and push to no pull request until the tag's App and Plugins jobs have started.

## Cutting a beta

1. beta.1 only: `main` has the last stable's forward-port, which needs its release PR merged, not published (Forward-port). Cut the line at the newest `main` commit with a green CI push run, after the storage check up to it:

   ```bash
   git fetch origin
   sha="$(gh run list --workflow ci.yml --branch main --event push --status success --limit 1 --json headSha -q '.[0].headSha')"
   # Storage check: v<previous stable>..$sha
   git push origin "$sha:refs/heads/release/X.Y"
   ```

2. Tag `origin/release/X.Y` as `vX.Y.0-beta.N` (Tagging).

A beta gets no `CHANGELOG.md` section: its notes are a towncrier draft of the fragments at the tag.

## Cutting a stable or patch

1. Run the storage check from the previous stable to `origin/release/X.Y`.
2. X.Y.0 only: no shipped source landed on the line after the newest beta, so this prints `false`. On `true`, tag beta.N+1 first.

   ```bash
   scripts/ci/detect-changed-paths.sh --base vX.Y.0-beta.N --head origin/release/X.Y shipped
   ```

3. Ask the maintainer whether it is critical.
4. Open the release PR. Curate on its branch: add a missing fragment, reword one that says more than its PR did (`.claude/rules/changelog.md`).

   ```bash
   git fetch origin && git switch -c prep/vX.Y.Z origin/release/X.Y
   # Curate apple/changelog.d/ here.
   .venv/bin/python apple/scripts/release/notes.py assemble X.Y.Z
   # X.Y.0: type the lead under the heading. Critical: append ' [CRITICAL]' to the heading.
   git add apple/CHANGELOG.md && git commit -m "chore(release): vX.Y.Z" && git push -u origin HEAD
   gh pr create --base release/X.Y --title "chore(release): vX.Y.Z" --body "Release notes for vX.Y.Z."
   gh pr merge --auto --squash
   ```

5. Tag its merge commit, `gh pr view <PR> --json mergeCommit -q .mergeCommit.oid`, as `vX.Y.Z` (Tagging).
6. Forward-port it (Forward-port).

### Notes

- `assemble` builds the section from `changelog.d/`, credits outside authors and deletes the fragments. It needs the towncrier venv (root `RELEASING.md`, Notes).
- The lead, X.Y.0 only, is at most 6 lines, naming what a reader would change their behavior over. What's New, the Sparkle notes and the Telegram post then show only the lead.
- Each lead line is a row in What's New: `**SQL editor.** Find uses the macOS find bar. <!-- symbol: magnifyingglass -->`. The bold title ends with a period, one short sentence follows, and the comment names an SF Symbol that macOS 13 has. `notes.py` leaves the comment out everywhere else.

## Forward-port

Once the release PR of a stable or patch merges and its tag's App and Plugins jobs have started, cherry-pick its release commit to `main`, and to a newer open line when one exists. It does not wait for the release to publish. The next tag refuses to build without its heading.

```bash
git fetch origin && git switch -c forward/vX.Y.Z origin/main
git cherry-pick -x <release commit> && git push -u origin HEAD
gh pr create --base main --title "chore(release): vX.Y.Z" --body "Forward-port of #<PR>."
gh pr merge --auto --squash
```

- A newer open line gets the same PR from `origin/release/<line>`, with `--base release/<line>`.
- A conflict on a fragment: `git rm` it. On `CHANGELOG.md`: keep both sections, in version order.
- Once the release publishes, `python3 apple/scripts/release/notes.py docs X.Y.Z --ref vX.Y.Z --mdx ../tablepro-docs/changelog.mdx` goes into a `docs(changelog): vX.Y.Z` PR in TableProApp/docs, merged by hand once green. A version without a lead gets one to three sentences above its **All changes** link, written by hand.

## Homebrew

- The `tablepro` cask is `Casks/t/tablepro.rb` in Homebrew/homebrew-cask. BrewTestBot bumps its `version` and `sha256` a few hours after a stable publishes. Betas never reach it.
- The bump keeps the DMG name. The cask fetches the universal `TablePro-#{version}.dmg`, which no stable from a line whose `feed.py` has `ARCHES` ships, so the bump stops there until the cask names a DMG per arch.
- Once such a stable publishes, this prints 0 while the change is still needed:

  ```bash
  gh api -H 'Accept: application/vnd.github.raw' repos/Homebrew/homebrew-cask/contents/Casks/t/tablepro.rb | grep -c '#{arch}'
  gh release view vX.Y.Z --json assets -q '.assets[] | select(.name | endswith(".dmg")) | "\(.name) \(.digest)"'
  ```

- The change replaces the cask's `version`, `sha256` and `url` lines with these, taking each `sha256` from the second command without its `sha256:` prefix. The rest stays:

  ```ruby
    arch arm: "arm64", intel: "x86_64"

    version "X.Y.Z"
    sha256 arm:   "<TablePro-X.Y.Z-arm64.dmg>",
           intel: "<TablePro-X.Y.Z-x86_64.dmg>"

    url "https://github.com/TableProApp/TablePro/releases/download/v#{version}/TablePro-#{version}-#{arch}.dmg"
  ```

- Edit it in `"$(brew --repository homebrew/cask)"` with `HOMEBREW_NO_INSTALL_FROM_API=1`, run `brew style --fix tablepro`, `brew audit --cask --online --strict --arch=all tablepro` and `brew livecheck --cask tablepro` (prints X.Y.Z), and open a `tablepro X.Y.Z` PR with homebrew-cask's template. The template has its author answer review comments without AI, so the maintainer opens it. Later stables bump on their own, as they did up to 0.81.0.

## When a run fails

Nothing reaches users before the `github-release` job of `release.yml`.

- Tags never move, with no bypass. A burned number stays burned; the fix ships as the next number.
- `verify` names the broken rule, or the CI run that is still going, red or missing. Once that run is green: `gh run rerun <release run> --failed`.
- An infrastructure failure (runner, network, notary service) is the same re-run, before or after publishing: each step skips what is done. A code failure is fixed on `main`, picked, and ships as the next number.
- A stable that never published: the next release PR runs `git revert <its release commit>` before `assemble`, and its forward-port takes the revert to `main` and the newer line with the new section. `gh release delete vX.Y.Z --yes` removes a leftover draft.
- A stable builds only on a GA Xcode (`setup-xcode` `require-release`). With none on the runner image, `app` and `plugins` fail, and a PR points `.github/actions/setup-xcode` at an image that has one. Betas still ship.
- Only `pages` failed: `gh run rerun <release run> --failed`, which deploys the newest `gh-pages` and runs `notify` again. Then check that `https://updates.tablepro.app/appcast.xml` lists the version. A tag whose `pages.yml` names its artifact `github-pages` on every attempt can't be re-run, since `deploy-pages` refuses two of one name: run `gh workflow run pages.yml --ref <tag>` there, and post the Telegram message by hand, since `notify` stays skipped.
- `feed` fails with "no signature vouches for the published plugins/v3.json" on the first release that signs the manifest, or after a release line without signing published it. Check `plugins/v3.json` on `gh-pages`, run `gh variable set PLUGIN_MANIFEST_RESIGN --body true`, then `gh run rerun <release run> --failed`, then `gh variable delete PLUGIN_MANIFEST_RESIGN`.

## Withdrawing a release

```bash
gh workflow run withdraw.yml --ref v<newest tag> -f version=X.Y.Z
```

- Only when a build loses data, fails to launch or breaks connecting, and the fix is more than minutes away.
- It removes the version's feed items and plugin releases, re-signs the feed, marks the highest stable left as Latest and redeploys. It refuses to leave the feed with no stable item. The `--ref` is a tag: the `release` environment allows only `v*`. The GitHub release stays. The fix ships as the next number, critical when data was lost.

## Keys

- The `signing` and `release` environments hold the secrets `release.yml` names. They and `github-pages` allow only `v*` tags and have no reviewer: only admins create those tags.
- `.github/actions/apple-signing` stores the App Store Connect key as the `TablePro` notarytool profile, and warns when the Developer ID certificate expires within 60 days.
- The maintainer holds an offline backup of the Sparkle EdDSA key. It never rotates without a signed transition, since every app from 0.82 verifies the feed with it.
- `plugins/v3.json` has its own EdDSA key: the `release` secret `PLUGIN_REGISTRY_ED_PRIVATE_KEY` (a `generate_keys -x` export; backup in the login Keychain, account `tablepro-plugin-registry`). The app checks the signature against `TableProPluginRegistryPublicEDKey` in its `Info.plist` before it reads the manifest, and `feed.py` refuses a secret that does not match that key. `SUPublicEDKey` and `SPARKLE_PRIVATE_KEY` sign app updates only.
- `feed.py` refuses an `appcast.xml` whose signature does not verify, so a hand edit to `gh-pages` is re-signed with `sign_update`.

## Plugins

- One tag builds every registry plugin in `.github/plugin-registry.json`. The zips are assets of the app's release, at its version and build. There are no plugin tags.
- `plugins/v3.json` carries a `serial`: one past the last, and never below the current Unix time. `feed.py` signs the manifest into `plugins/v3.json.sig` and refuses a published one whose signature is missing or does not verify. The app refuses a manifest with no valid signature or with a lower `serial` than it has seen.
- Every live `release/X.Y` branch carries the manifest signing (`feed.py`, `registry.py`, `release.yml`, `withdraw.yml`) before its next tag. A tag without it publishes an unsigned manifest, and apps that check refuse it.
- The repository variable `PLUGIN_MANIFEST_RESIGN=true` makes `feed.py` sign a published `v3.json` it cannot verify, or a missing one. Set it for one run only, after checking `plugins/v3.json` by hand (When a run fails), and unset it right after.
- Retention per channel, kit and `minimumSystemVersion`: the two highest builds stay, a beta goes once a stable with the same key has a higher build, and a kit below `retainFromPluginKit` goes.
- Check `retainFromPluginKit` only when `TABLEPRO_PLUGINKIT_VERSION` changes. It is the kit of the oldest app version still on at least 1% of the machines seen in the last 30 days (license dashboard, App Versions), raised with a normal PR. The manifest keeps the higher of its own value and the tag's, so an older line never lowers it. ABI: `.claude/rules/plugin-system.md`.

## Static libraries

`Libs/` comes from the `libs-<n>` release that `Libs/release` names. A rebuilt, added or removed library ships as the next `<n>`: `apple/scripts/publish-libs.sh <lib.a | Name.xcframework>...` names each one, checks the rest against `HEAD`, publishes, and rewrites `Libs/release` and both checksum files, which a `build(libs): publish libs-<n>` PR commits. `--dry-run` only prints. From `libs-2` on, each is an immutable release; `libs-v1` is not, and stays for older commits.

## iOS

By hand, on a Mac with the team's signing identity.

1. A PR raises `MARKETING_VERSION` and `CURRENT_PROJECT_VERSION` in `Configs/Version-iOS.xcconfig`. The build goes up on every upload.
2. When the release changes what people see, the same PR checks its three or four highlights in `TableProMobile/TableProMobile/Onboarding/FeatureHighlights.swift`: each one ships in this build, and their key is the exact new version. What's New after an update and its row in Settings > About show only for a version with an entry. A fix-only release has none.
3. `apple/scripts/download-libs.sh && apple/scripts/build-core.sh ios && apple/scripts/generate-project.sh ios`, then archive the `TableProMobile` scheme for Any iOS Device in Xcode. `Configs/Secrets.xcconfig` sets `POSTHOG_PROJECT_KEY` to the repository secret of that name; without it the build sends no usage data.
4. Organizer: Distribute App to App Store Connect. App Privacy in App Store Connect lists the data types `TableProMobile/TableProMobile/PrivacyInfo.xcprivacy` declares.
5. TestFlight: test with internal testers.
6. Submit for App Store review, and release once approved.
7. `git tag -s ios-vX.Y.Z -m ios-vX.Y.Z <bump commit> && git push origin ios-vX.Y.Z`. Never a `v*` tag: that starts `release.yml` and moves the PluginKit ABI baseline.
