# TablePro

Native database clients with a native UI per platform: `apple/` holds the macOS and iOS apps (Swift), `linux/` the Linux app (Rust, GTK 4), `windows/` the Windows app (C#, WinUI 3), and `core/` the shared Rust core the Linux and Windows apps build on and the Swift app moves to one slice at a time. Read `apple/AGENTS.md`, `linux/AGENTS.md`, `windows/AGENTS.md` or `core/AGENTS.md` before working in that folder. Claude Code loads it through the folder's `CLAUDE.md`, Codex only when started there.

## Repository map

- `apple/`, `linux/`: each app with its scripts and changelog.
- `windows/`: the Windows app, its interop library over the core's FFI crate `core/crates/ffi`, its tests, decisions and scripts, and `RELEASING.md`.
- `core/`: the shared Rust core's crates, its architecture and its cross-platform decisions. `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `rustfmt.toml`, `clippy.toml`, `deny.toml` and `.config/nextest.toml` at the top are its Cargo workspace, which also holds the Linux app's crates.
- `.github/`: workflows, actions, the PR template and `plugin-registry.json`.
- `.claude/`: the path-scoped rules and the `fix-issue` and `release` skills, which Codex sees through `.agents/skills/`.
- `scripts/`: `banned-words.txt`, the PR title and changed-path checks in `scripts/ci`, the towncrier pin in `scripts/release`, the libghostty-vt build in `scripts/ghostty-vt` and the AI model catalog in `scripts/ai-models`.
- `appcast.xml`: the legacy feed apps up to 0.81 read from `main` (`apple/RELEASING.md`, Channels).
- `.oss-scanner/`: the build image and threat model for Anthropic's OSS Scanner. Renaming a TableProCore target that `.oss-scanner/swift/Package.swift` lists updates it there too.
- Docs site: TableProApp/docs, cloned beside this repo as `../tablepro-docs`, under its own `AGENTS.md`.

## Principles

- Tests define behavior. When a test fails, fix the code, never the test. A test that pins behavior the PR changes on purpose is updated in the same PR and named in its description.
- Verify with `.claude/skills/fix-issue/scripts/verify.sh` from the repository root. It prints `PASS`, `FAIL` or `INCONCLUSIVE`; `INCONCLUSIVE` is never a pass.
- Writing: short sentences, plain words, no em dash, no term from `scripts/banned-words.txt`. Code comments say why, never what.
- One home per fact; other docs point to it by path and section.

## Commits and PRs

- The PR title is the squash commit subject, `type(scope): description`. The body follows `.github/pull_request_template.md`.
- A rename or signature change updates every caller and test in the same commit.
- A defect found and left unfixed gets a GitHub issue before the work is reported, never only a line in a PR body or a chat. Search open issues first and add to a match instead of filing a second.
- That issue carries `bug`, or `enhancement` for a missing capability, and the `platform-*` label of each app it reaches. It opens with `Follow-up to #<PR>.`, then says what fails, where, and the fix it needs. The PR body lists it under `Not fixed here`, one line with its number.
- Agents merge on green with `gh pr merge <N> --auto --squash`, into main or a `release/*` line. They create a `release/*` branch or a tag only when the maintainer says to release, and use `--admin` only on the maintainer's word.

## CI

A PR merges once its required checks pass: `.claude/rules/ci.md`, or `gh api repos/TableProApp/TablePro/rules/branches/main` for the live list. Read why a check failed before any re-run.

## Area rules

Before editing a file, read each `.claude/rules/*.md` whose `paths:` header matches it. Claude Code loads them itself.
