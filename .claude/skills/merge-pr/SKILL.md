---
name: merge-pr
description: Merges a pull request into main only after checking that it is still open, green and fully reviewed, then updates the local main and leaves the next branch ready. Use when the owner says "merge it", "merge the PR", "haz el merge", or approves a merge. Never merges on its own initiative.
---

# Merge a pull request

Merging is the owner's call: run this skill only when the owner asked to merge this PR in this conversation. Approval for one PR is not approval for the next.

## Steps

1. **Identify the PR**: the number the owner named, or the PR of the current branch (`gh pr view --json number`). If it is ambiguous, ask.
2. **Check its state first** (read only): `gh pr view <n> --json number,title,state,baseRefName,isDraft,mergeable,mergeStateStatus,reviewDecision,url`.
   - `state` is `MERGED`: say so with the merge commit (`gh pr view <n> --json mergeCommit`) and stop. Never propose merging a PR that is already merged.
   - `state` is `CLOSED`: say so and stop.
   - `baseRefName` is not `main`, or `isDraft` is true: say so and ask.
3. **Checks**: `gh pr checks <n>`. Every check must pass. Pending checks: report them and wait for the owner; failing checks: report them and stop.
4. **Review threads**: the ruleset requires every review conversation to be resolved. List unresolved ones with `gh pr view <n> --comments` and report them instead of merging.
5. **Merge**: `gh pr merge <n> --squash --delete-branch`. Squash keeps one commit per PR on `main`.
6. **Update local main**: `git switch main && git pull --ff-only`, then `git log --oneline -1` to confirm the squash commit is there. If the working tree is dirty, do not switch: report it.
7. **Report**: the merge commit, issues closed by `Closes #<n>`, and the next item of `docs/PLAN.md`. New work goes on a new branch (`new-branch`), never on the merged one.
