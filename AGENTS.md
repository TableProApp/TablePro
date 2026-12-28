# TablePro

Native database clients, each in its platform's own toolkit:

- `apple/`: the macOS and iOS apps, in Swift.
- `linux/`: the Linux app, in Rust and GTK 4.
- `windows/`: the Windows app, in C# and WinUI 3.
- `android/`: the Android app, in Kotlin and Compose. It has no release yet.
- `core/`: the Rust core they share. Linux, Windows and Android run on it, and the Apple apps move to it piece by piece. The Cargo workspace is at the top of the repository.
- `../tablepro-docs`: the docs site, in its own repository, TableProApp/docs.

Read the `AGENTS.md` of the folder you work in first. Codex loads it only when it starts there. Rules for one kind of file are in `.claude/rules/`: read the ones whose `paths:` match your files. Claude Code loads those itself, but only from the checkout it started in.

## How we work

- **Fix the cause.** Use what the platform already has before you build your own.
- **Tests say what the app should do.** When one fails, fix the code. If your change is meant to alter that behavior, update the test and say so in the pull request.
- **Check with `.claude/skills/fix-issue/scripts/verify.sh`.** It prints `PASS`, `FAIL` or `INCONCLUSIVE`. The last one means it couldn't tell, so it's not a pass.
- **Write plainly**, in short sentences. A code comment says why, not what.
- **Write a fact down once** and link to it from anywhere else.

## Every change

- **Docs.** When a change alters what someone sees or does in any app, update the docs in a paired pull request. Rewrite every section the change touches as if you were writing it for the first time. Don't add a sentence to the old text. Read "Changing a page" in the docs repo's `AGENTS.md` before you start.
- **Changelog.** If users will notice, add a fragment to that app's `changelog.d/`: `.claude/rules/changelog.md`.
- **Defects you find on the way.** Fix the ones you can show happening in the same pull request, on every app they reach. If it's already merged, open another one. A big fix or another app is no reason to wait. Open an issue only for new behavior, or for a fix that needs something you don't have, such as a server or a device. Search the open issues first, give it `bug` or `enhancement` and its `platform-*` label, and link it. Leave out the ones that are only theoretical.
- **Renames** update every caller, test and doc in the same commit.

## Commits and pull requests

- The pull request title becomes the commit subject: `type(scope): description`. The types are at the top of `.github/pull_request_template.md`.
- Agents merge with `gh pr merge <N> --auto --squash` once the checks pass. Only the maintainer decides on releases, `release/*` branches, tags and `--admin`.
- When a check is red, find out why before you run it again. What has to pass: `.claude/rules/ci.md`.
