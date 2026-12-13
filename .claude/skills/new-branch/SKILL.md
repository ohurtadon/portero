---
name: new-branch
description: Creates the working branch for the next piece of work from an up-to-date main, after checking git state and the branch's PR. Use when starting a feature, milestone task or fix, when someone says "new branch", "start task X", "continue with the next one", or when a PR was merged and work must continue.
---

# New branch

Nothing is committed on `main` (the `guard-git` hook and the GitHub ruleset enforce it). This skill leaves a clean branch cut from an up-to-date `main`.

## Steps

1. **Current state** (read only): `git branch --show-current`, `git status --short` and `gh pr list --state all --head "$(git branch --show-current)"`.
   - Uncommitted changes: **stop and ask** what to do with them (commit them on their branch, stash, or discard). Never carry them to the new branch unannounced.
   - If the current branch's PR is **merged**, the new work goes on a new branch, never on the old one.
   - If its PR is still **open** and the new work depends on it, say so and ask whether to stack the new branch on it instead of `main`. If it does not depend on it, continue from `main`.
2. **Name**: lowercase with hyphens, `<type>/<topic>` where type is `feature`, `fix`, `docs` or `chore` (for example `feature/m1-core-model`). If unsure between two names, ask.
3. **Create**: `git fetch origin main`, `git switch main`, `git pull --ff-only`, then `git switch -c <type>/<topic>`.
4. **Confirm**: `git branch --show-current` and `git log --oneline -1`; say in one line where the branch was cut from.

## Afterwards

Pick the next task from `docs/PLAN.md` (one milestone at a time, in order). When the work is done, use the `close-task` skill.
