# Contributing

Thanks for your interest in Portinel. The project is in its design phase; the best contribution right now is feedback on [`docs/DESIGN.md`](docs/DESIGN.md), opened as an issue.

## Pull requests

- Fork the repository, work on a branch, and open a pull request against `main`. Direct pushes to `main` are blocked for everyone.
- Keep each pull request focused on one change, and explain the why in its description.
- If your change alters behavior described in the design document, update the document in the same pull request.
- All review conversations must be resolved before merging.
- Workflows from first-time and external contributors need a maintainer's approval before they run.

## Code

- Everything is in English: code, comments, docs and commit messages.
- User-facing strings are localized; never hard-code them.
- Before opening a pull request, run `scripts/verify.sh`: it runs `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`, the same checks as CI.

## License

Portinel is dual licensed under MIT and Apache-2.0. By submitting a pull request, you agree that your contribution is licensed under both, as stated in the [README](README.md#license).

## Security

Do not report vulnerabilities in public issues. See [`SECURITY.md`](SECURITY.md).
