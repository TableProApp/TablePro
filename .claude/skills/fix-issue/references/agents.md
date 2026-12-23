# Working with other agents

## Splitting an investigation

Give each agent the worktree, your notes and the app's reference. Tell it to change nothing, to cite `file:line` or a doc for every claim, and to say what it couldn't confirm. Useful splits:

- **Trace**: what code path does the report take, where does it go wrong, and what else does that cause reach?
- **Research**: what does the platform or the library say should happen, and since which version?
- **Hunt**: where else is this mistake, and how would someone hit it?
- **Critique**: what's wrong with this plan, and which cases does it miss?

Check a finding yourself before you act on it. When you split a big change, give each agent its own list of files, and build only once they're all done.

## Reviewing from Claude Code

Codex reviews the change. Run its companion from inside the worktree, in the background:

```bash
CODEX="$(ls -1d "$HOME"/.claude/plugins/cache/openai-codex/codex/*/scripts/codex-companion.mjs | sort -V | tail -1)"
node "$CODEX" review --wait --scope working-tree          # --base origin/main once it's committed
node "$CODEX" adversarial-review --wait --scope working-tree "<what the fix relies on>"
node "$CODEX" result <job-id>
```

Read the findings with `result`, since the review itself prints only progress. For a security pass, use `adversarial-review` and ask about injection, exposed credentials, authorization and unsafe execution. If Codex is out of credits, wait and run it again. If it isn't signed in, ask the user to run `/codex:setup`.

Run builds, tests and the CI watch with `run_in_background`. The Bash tool can go back to the main checkout between calls, so use absolute paths.

## Reviewing from Codex

Use the agents in `.codex/agents/`: `codebase_investigator` to trace and hunt, `platform_researcher` to research, `adversarial_reviewer` to review, and `plugin_abi_reviewer` when PluginKit changed. They can't write, so save what they return. Give the reviewer two commit SHAs, not a branch name.

Codex loads only the `AGENTS.md` files of the folder it started in, so read the worktree's app guide and rules yourself. Ask for permission when the sandbox blocks a build, `gh` or a push, and give builds at least 30 minutes.
