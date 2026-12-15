---
name: close-task
description: Validates and closes a unit of work, opens or updates a PR against main, and requests and waits for Codex Code Review. Use when a task or milestone is finished, or when someone says "close the task", "open the PR", "I'm done", "ship it".
---

# Close a task

## Steps

1. **Branch check**: `git branch --show-current` must not be `main`. If it is, use `new-branch` first and move the work there.
2. **Documentation**:
   - `docs/PLAN.md`: tick the checkboxes of the tasks this work completes; update the Status table if a milestone changed state.
   - `docs/DESIGN.md`: update the affected sections if behavior changed (and say so in the PR). Decisions listed as open in the design are not settled here; ask the owner.
3. **Validate**: `scripts/verify.sh`. Fix every failure; do not continue on red. Long-running checks (UI tests, full integration runs) are not part of this step: ask the owner before launching them and say "not verified" in the PR if they decline.
4. **Commit and push**: commit on the working branch, then `git push -u origin <branch>`.
5. **PR against main**: first check the branch's PR state with `gh pr view --json number,state,isDraft,baseRefName,headRefOid,url` (no PR, `OPEN`, `MERGED` or `CLOSED`). If it is already merged, stop: the work needs a new branch (`new-branch`). The body covers:
   - **What** changed and **why**;
   - **How it was tested** (commands run and results; anything not verified);
   - **Plan items closed** (milestone and tasks from `docs/PLAN.md`), and `Closes #<n>` for issues it fixes;
   - **Design sections touched** (or "none").

   Write the body to a file in the scratchpad with the file-writing tool, never through a shell heredoc or `--body "…"`: the shell eats backticks and `$` in Markdown. Once local validation passes, create the PR ready for review with `gh pr create --base main --title "<title>" --body-file <file>`. Use `--draft` only if the owner explicitly asks for a draft. For an existing open PR against `main`, use `gh pr edit <n> --body-file <file>` when its description needs updating, and `gh pr ready <n>` if it is a draft and the owner has not asked to keep it that way. Read the PR back (`gh pr view <n>`) and check that inline code survived.
6. **Request Codex Code Review**: on the open PR against `main`, check that `headRefOid` matches the validated commit. Reuse an existing review or a request only when it identifies that commit. Otherwise write a comment with `@codex review` on its own first line and `<!-- portinel-codex-review-head: <full-head-sha> -->` on the next line. Post it with `gh pr comment <n> --body-file <request-file>` and record its URL. The marker lets a resumed session match the request to the commit. If the Codex GitHub app lacks repository access, the owner can grant it in the [GitHub integration settings](https://learn.chatgpt.com/docs/third-party/github).
7. **Wait for Codex Code Review**:
   - Read `gh pr view <n> --json state,headRefOid,reviews,comments` now and after each event. When available, use `gh event listen --resource <pr-url> --event com.github.pull_request.review.submitted.v1,com.github.pull_request.head.changed.v1,com.github.pull_request.state.changed.v1 --timeout 60s`. Refresh the PR periodically even when listening because Codex can also post an issue comment or react to the request. Allow up to 15 minutes from the request or the start of the automatic review. If there is no result by then, report the request URL and review as pending, and keep that request when resuming.
   - Confirm completion from a submitted Codex GitHub app review (`chatgpt-codex-connector[bot]`) for the head, a Codex Code Review result naming that commit, or a 👍 from Codex on the recorded request for the unchanged commit. A 👀 reaction only acknowledges the request. CI results, unrelated reviews, and older commits do not confirm completion. Use `gh api 'repos/{owner}/{repo}/issues/comments/<comment-id>/reactions'` to check the reaction author when needed.
   - For a submitted review, use `gh api --paginate 'repos/{owner}/{repo}/pulls/<n>/reviews'` to find the Codex review ID for the exact `commit_id`. Read its inline findings with `gh api --paginate 'repos/{owner}/{repo}/pulls/<n>/reviews/<review-id>/comments'` and apply the rules below. If the head changes, validate and obtain a review of the new head. If the PR closes or the review service reports a failure or requires setup, report that state instead of claiming a completed review.
8. **Report** the PR URL, the Codex review result or blocker, and the CI status from `gh pr checks <n>`.

## Review findings

Findings from a review (P0, P1 and P2 within the PR's scope) are fixed in the same PR. After pushing a fix, request and wait for a review of the new head. Anything deliberately left for later becomes a GitHub issue (search first with `gh issue list --search "<words>" --state all`), linked from the PR description. Never include secrets or personal data in an issue.
