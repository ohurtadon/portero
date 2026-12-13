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

## Rules that must not be broken

These come from the trust model (design, section 6):

- Never run a command that does not come from a manifest the user trusted in the app.
- Never add a way to grant trust from the CLI, the socket or MCP.
- Never spawn a shell to run manifest commands (`start`/`stop` are argument arrays).
- The interface renders typed blocks only: no HTML, no Markdown, no web views for annotation content.
- Never log `env` values, `secret` blocks or unmasked command lines.
- Nothing leaves the machine: no telemetry, no network calls beyond `127.0.0.1` probing and the Docker socket.

## Validation

Once code exists: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` must pass before opening a pull request.
