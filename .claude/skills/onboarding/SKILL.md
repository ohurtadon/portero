---
name: onboarding
description: Checks that a machine is ready to work on Portinel (Rust, Xcode, xcodegen, node, gh) and prints how to fix what is missing. Use when someone says "onboarding", "set up my machine", "is my environment ready", or when starting in the repo for the first time.
---

# Onboarding

Checks only. Never run `sudo`, installers or `brew install` yourself: print the command for the human to run.

## Start with this summary

Portinel is a macOS menu bar app that shows which dev servers listen on which ports.
- `crates/`: Rust workspace (core, manifest, daemon, CLI, FFI); created in milestone M0.
- `app/`: SwiftUI menu bar app consuming the core through UniFFI; created in M2.
- `docs/DESIGN.md` (what and why) and `docs/PLAN.md` (order and status): read both before changing anything.
- `AGENTS.md`: workflow, non-negotiable rules and review rules. Every change is a PR against `main`.
- `.claude/` and `scripts/verify.sh`: the harness (git guard hook, skills, reviewer subagent, validation).

## Checks

Run each one, then report a table of OK / missing with the fix.

| Check | How | Fix to print |
|---|---|---|
| Rust toolchain | `rustup show active-toolchain`; `rustup component list --installed` contains `rustfmt` and `clippy` | Install rustup from https://rustup.rs, then `rustup default stable && rustup component add rustfmt clippy` |
| Full Xcode selected | `xcode-select -p` must not end in `CommandLineTools`; `xcodebuild -version` works | After installing Xcode, the human runs `sudo xcode-select -s /Applications/Xcode.app/Contents/Developer` |
| xcodegen (optional until M2 decides how the Xcode project is generated) | `command -v xcodegen` | `brew install xcodegen` |
| cargo-deny and cargo-about (license checks) | `command -v cargo-deny` and `command -v cargo-about` | `brew install cargo-deny cargo-about` |
| node (for the hooks) | `node --version` (20 or newer) | `brew install node` |
| GitHub CLI | `gh auth status` | `brew install gh`, then `gh auth login` |

## Finish

Run `scripts/verify.sh --all`; areas without code yet are reported as skipped, which is expected. If everything is OK or skipped, say the machine is ready and point to the next not-started milestone in `docs/PLAN.md`.
