---
name: close-task
description: Closes a unit of work: runs scripts/verify.sh, updates docs/PLAN.md and docs/DESIGN.md, pushes the branch and opens or updates the PR against main. Use when a task or milestone is finished, or when someone says "close the task", "open the PR", "I'm done", "ship it".
---

# Close a task

## Steps

1. **Branch check**: `git branch --show-current` must not be `main`. If it is, use `new-branch` first and move the work there.
2. **Validate**: `scripts/verify.sh`. Fix every failure; do not continue on red. Long-running checks (UI tests, full integration runs) are not part of this step: ask the owner before launching them and say "not verified" in the PR if they decline.
3. **Documentation**:
   - `docs/PLAN.md`: tick the checkboxes of the tasks this work completes; update the Status table if a milestone changed state.
   - `docs/DESIGN.md`: update the affected sections if behavior changed (and say so in the PR). Decisions listed as open in the design are not settled here; ask the owner.
4. **Commit and push**: commit on the working branch, then `git push -u origin <branch>` (use `--force-with-lease` only after a rebase).
5. **PR against main**: first check the branch's PR state with `gh pr view --json number,state,url` (no PR, `OPEN`, `MERGED` or `CLOSED`). If it is already merged, stop: the work needs a new branch (`new-branch`). The body covers:
   - **What** changed and **why**;
   - **How it was tested** (commands run and results; anything not verified);
   - **Plan items closed** (milestone and tasks from `docs/PLAN.md`), and `Closes #<n>` for issues it fixes;
   - **Design sections touched** (or "none").

   Write the body to a file in the scratchpad with the file-writing tool, never through a shell heredoc or `--body "…"`: the shell eats backticks and `$` in Markdown. Then `gh pr create --base main --title "<title>" --body-file <file>` (or `gh pr edit <n> --body-file <file>`). Read the PR back (`gh pr view <n>`) and check that inline code survived.
6. **Report** the PR URL and its CI state (`gh pr checks <n>`; say "pending" if it has not finished).

## Review findings

Findings from a review (P0, P1 and P2 within the PR's scope) are fixed in the same PR. Anything deliberately left for later becomes a GitHub issue (search first with `gh issue list --search "<words>" --state all`), linked from the PR description. Never include secrets or personal data in an issue.
