# AGENTS.md

Instructions for AI coding agents (Claude Code, Codex and others) working in this repository. `CLAUDE.md` only imports this file.

## Language

- **English** for everything in the repository: code, identifiers, comments, manifest keys, MCP tool names, docs, commit messages, issues and pull requests.
- The app's interface is localized: English is the base language and Spanish is the first translation (Xcode String Catalogs). Never hard-code user-facing strings.
- You may talk to the owner in their language; what gets committed is in English.

## Workflow

- `main` is protected: every change goes through a pull request. Never push to `main` directly and never force-push.
- Work on a branch (`feature/…`, `fix/…`, `docs/…`, `chore/…`) and open the pull request against `main`.
- Read [`docs/DESIGN.md`](docs/DESIGN.md) before changing behavior. If a change contradicts the design, update the design in the same pull request and say so in its description.
- Work follows [`docs/PLAN.md`](docs/PLAN.md): one milestone at a time, in order. Update its status table and checkboxes in the PR that completes the work.
- Files named `*.local.md` are local notes for the owner's machine; they are git-ignored and must never be committed.
- Open decisions are listed in section 13 of the design. Do not settle one on your own; ask the owner.
- Fast checks (`scripts/verify.sh`, unit tests) run without asking. Anything long-running (UI tests, full integration runs that take more than a few minutes) needs the owner's go-ahead first; if declined, say "not verified" in the PR.
- Review findings on a PR (P0, P1 and P2 within its scope) are fixed in that same PR. Anything deliberately left for later becomes a GitHub issue linked from the PR.

## Rules that must not be broken

These come from the trust model (design, section 6):

- Never run a command that does not come from a manifest the user trusted in the app.
- Never add a way to grant trust from the CLI, the socket or MCP.
- Never spawn a shell to run manifest commands (`start`/`stop` are argument arrays).
- The interface renders typed blocks only: no HTML, no Markdown, no web views for annotation content.
- Never log `env` values, `secret` blocks or unmasked command lines.
- Nothing leaves the machine: no telemetry, no network calls beyond `127.0.0.1` probing and the Docker socket.

## Validation

Run `scripts/verify.sh` before opening a pull request. Once code exists it runs `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`, which must pass.

## Harness

Tooling for Claude Code lives in `.claude/` and `scripts/`:

- **Hook `guard-git`** (`.claude/hooks/guard-git.mjs`): blocks commits and pushes to `main`, force pushes without `--force-with-lease`, `merge`/`rebase`/`reset --hard` while on `main`, creating or editing a PR with a base other than `main`, recursive forced `rm` outside build directories, and reading `.env` files through the terminal (only `.env.example` is readable). It only applies to commands that operate on this repository, follows branch switches within an `&&` chain, unwraps `env`/`nice`/`timeout`/`sudo`/`xargs`, and ignores heredoc bodies unless a shell reads them. If the hook crashes or times out, the command is blocked (`"onFailure": "block"`); if its input is malformed, the command goes through with a warning.
- **Hook `session-context`**: prints the current branch, its PR and whether that PR is open, merged or closed, uncommitted changes and the milestone status from `docs/PLAN.md` when a session starts.
- **Skills**: `new-branch` (start work from an up-to-date `main`), `close-task` (validate, update the plan, open the PR ready for review, and request and wait for Codex Code Review), `merge-pr` (merge only when the owner asks and the PR is open, green and reviewed) and `onboarding` (check a machine's tools).
- **PR and issue bodies** are written to a file with the file tool and passed with `--body-file`; shell heredocs and `--body "…"` mangle backticks and `$`.
- **Subagent `pr-reviewer`**: read-only review of the diff against `origin/main` with the rules below.
- **`scripts/verify.sh`**: validates the areas the diff touches (`--all` for everything, `--list` to see what would run). Areas without code yet are skipped; an area whose tool is missing (`cargo`, `node`, `cargo-deny`, `cargo-about`) fails, so a green summary always means the checks ran. It loads `~/.cargo/env` itself when `cargo` is not on `PATH`, as happens in non-interactive shells.

The hooks are a convenience inside Claude Code. The GitHub ruleset on `main` is the real protection.

## Code Review Rules

Rules for reviewing a pull request in this repository (used by Codex and any other reviewer). The base must be `main`, and the PR must say which plan item it closes or why it has none.

**Flag as serious (P0/P1):**
- **Running anything that does not come from a trusted manifest**, or any path to grant trust outside the app's own UI (CLI, socket, MCP).
- **Spawning a shell** to run manifest commands (`start`/`stop` are argument arrays, never strings).
- **Data leaving the machine:** telemetry, or network calls beyond `127.0.0.1` probing and the Docker socket.
- **Secrets exposed:** `env` values, `secret` blocks or unmasked command lines in logs, CLI output or MCP responses.
- **Annotation content rendered as anything but typed blocks** (HTML, Markdown, web views).
- **Untrusted fields not marked as untrusted** in MCP responses.
- **Secrets or credentials committed** (keys, tokens, `.env` files other than `.env.example`).
- **`unsafe` without a `// SAFETY:` comment** explaining why it is sound.
- **Breaking a public format without bumping its version:** the manifest schema, the `--json` output or the socket protocol.
- **Core logic without tests:** new or changed detection, classification, trust hash, annotation expiry or process stop.
- **Hard-coded user-facing strings in the app** (they belong in String Catalogs).
- **A new dependency under a license `deny.toml` does not allow**, or a change to `Cargo.lock` without regenerating `THIRD-PARTY-LICENSES.txt`.

**Do not flag:**
- Style that `rustfmt` or `clippy` already covers.
- Anything the PR description says the design already decided.
- Commit trailers, attribution lines and commit message wording.
- Observations that need no change in the PR.
