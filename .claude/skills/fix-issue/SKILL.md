---
name: fix-issue
description: >-
  Take a TablePro problem from report to an open pull request: read the GitHub issue,
  discussion, user feedback, screen recording or plain description, find the real cause, fix it
  with the related defects it turns up, update the docs, verify, open the pull request and keep it
  green. Use for bugs, behavior gaps, small features and "make this work the native way" requests on
  any TablePro app, whether phrased as "fix #1234", an issue or discussion URL, a pasted complaint,
  or a Vietnamese description ("sửa lỗi ...", "tại sao ... không chạy", "làm lại cho đúng native").
  Not for redesigning a whole screen or cutting a release.
---

# Fix an issue

A run ends with one open, green pull request that fixes the problem at its cause, and a paired docs pull request when people will see the change.

Running the skill covers the whole job: branch, fix, push, open the pull request. Ask questions once, at the start of step 3.

The report can be wrong, and so can the request. Check the cause it names, the fix it proposes and the behavior it asks for against the code, the platform's docs and what the database really does. If there's a better way to solve the problem, do that and say why in the pull request. If the behavior it asks for is wrong, or the app is already right, don't build it: show the user the evidence, say what you'd do instead, and let them decide.

Don't force-push, rewrite published history, touch tags or `release/*` branches, publish plugins or libraries, deploy a CloudKit schema, or discard changes you didn't make. If the fix needs one of those, do everything up to it and name the step in the pull request.

Talk to the user in their language. Everything in the repo is in English.

## 1. Understand the report

1. Read all of it, comments and images included. An issue: `gh api repos/TableProApp/TablePro/issues/<n>` and `.../comments`. A recording: `ffmpeg -i <file> -vf "fps=1,scale=1280:-1" <scratch>/%03d.png`, then look at the frames.
2. Work out which app it's about, and read `references/apple.md`, `linux.md`, `windows.md` or `android.md`. Ask if the report doesn't say.
3. Make a worktree, since other sessions use the main checkout. The last line it prints is the path:

   ```bash
   .claude/skills/fix-issue/scripts/worktree.sh --prune-merged
   .claude/skills/fix-issue/scripts/worktree.sh <type>/<slug> origin/main
   ```

4. Write down what happens, what should happen and how to reproduce it in `<tree>/.analysis/<slug>/notes.md`. Keep your progress there, so you can pick up after an interruption.

## 2. Find the cause

- Follow the path the report describes through the code until you reach the line that's wrong.
- Find what else that cause reaches: other inputs, engines, screens and apps.
- Check the right behavior against the platform's own docs or the library's source at the version we ship. When they don't settle it, write a small test program and measure.
- Look for the same mistake nearby. Fix a defect in this pull request when you can show how someone would hit it, even when it's in another app. `AGENTS.md`, "Defects you find on the way", says when an issue is right instead.

When the cause isn't clear or the fix spans several areas, split the investigation between subagents (`references/agents.md`).

## 3. Plan and fix

Before you write code, ask the user everything that's still open, in one go:

- Ask only what the code, the docs and a test can't answer: the behavior people should get, how far the change goes, and trade-offs they'll notice.
- Give each question the answer you'd pick, and why.
- Wait for the answers before you write the code that depends on them.
- When nothing is open, don't ask. Start.

Then:

- Decide between a patch and a refactor. Refactor when the current design needs a special case to be right.
- Read the app's `AGENTS.md` and the `.claude/rules/` files whose `paths:` match what you'll change. Read the worktree's copies. They don't load by themselves when your session started in another checkout.
- Capture "before" screenshots now if the change shows on screen.
- Write the test that fails without the fix.
- Don't name another database client in code, commits, the pull request or the docs.

## 4. Verify

```bash
<tree>/.claude/skills/fix-issue/scripts/verify.sh --root <tree> --no-wait <step>
```

The app's reference lists the steps. Check that the `root:` line names your worktree and that the number of tests run is what you expected. `INCONCLUSIVE` means the machine got in the way, not that the change is fine. Run one build at a time in a worktree.

When the change alters what a driver sends to a server or reads back, also run the report's steps against that engine, at a version the report covers, in Docker or on a server you may use. Run them once on `main` to see the problem, and once with the fix. Unit tests can't tell you that the server refuses the SQL. If you can't get a server, open the pull request as a draft and say which steps still need one.

## 5. Update the docs

If someone will see or do something differently, update the docs site in a paired pull request:

1. Make a worktree of `../tablepro-docs` from its `origin/main`, and read "Changing a page" in its `AGENTS.md`.
2. Rewrite each section the change touches as if you were writing it for the first time. Don't add a sentence to the old text.
3. Run `verify.sh docs <docs-worktree>`.

## 6. Review

Have a model that didn't write the change review the whole diff, docs included (`references/agents.md`). Ask for a security pass when it touches credentials, SQL, query execution, plugin loading, AI or MCP access, or sync. Fix what's real, verify again, and repeat until a round finds nothing. If new problems keep coming, the design is wrong: go back to step 3. Name the reviewer and what it found in the pull request.

## 7. Open the pull request

1. Stage files by name, and check the diff before you commit.
2. Follow `.github/pull_request_template.md`. Someone should be able to read the description in a minute. Leave out the story of the investigation.
3. Add before and after screenshots, light and dark, when the change shows. `gh pr create --attach './after.png#After'` uploads them.
4. Open the docs pull request, and link the two.

If SSH push fails, use `git -c credential.helper='!gh auth git-credential' push https://github.com/TableProApp/TablePro.git <branch>`.

Then watch the checks with `gh pr checks <n> --watch --interval 60`. Read a red one before you change anything. For a conflict, merge `origin/main` in. Leave a failure that's also on `main`, or a runner problem, and report it. After two rounds of CI fixes, stop and say what's left.

## 8. Report

Keep it short: the pull request links, what was wrong, what you fixed, the state of CI, and anything the user has to do. If you opened an issue, say what the fix was missing.
