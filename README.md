# Portero

A macOS menu bar app that shows what is listening on your machine's ports, grouped by project, with the context that projects declare (`portero.json`) and that AI coding agents add over MCP.

- Core, daemon and CLI in **Rust**; interface in **SwiftUI** (`MenuBarExtra`), bridged with UniFFI.
- Status: the CLI and read-only menu bar app are available for local development builds.

Design document: [`docs/DESIGN.md`](docs/DESIGN.md). Development plan: [`docs/PLAN.md`](docs/PLAN.md).

Guides: [`portero.json` for your projects](docs/MANIFEST.md) and [using Portero from coding agents](docs/AGENTS_INTEGRATION.md) (`portero mcp`).

Contributing: [`CONTRIBUTING.md`](CONTRIBUTING.md). Security reports: [`SECURITY.md`](SECURITY.md).

## Use it with AI coding agents

Portero is built to be used by agents as well as people. Through MCP (`portero mcp`) an agent can see what is listening and which project owns each port, find a free port before starting a server, label the servers it starts so you recognize them in the menu bar, and start, stop and read the logs of the services in a `portero.json` you trusted. It can never trust a manifest, run a command that is not in a trusted manifest, or read a secret.

For Claude Code, install the plugin once and it works in every project. It registers the MCP server and adds a skill that tells the agent when to use Portero, so you do not have to add instructions to each project's `AGENTS.md`:

```text
/plugin marketplace add ohurtadon/portero
/plugin install portero@portero
```

The plugin runs `portero mcp`, so the `portero` binary must be on your `PATH` and the app must be running. Until the signed release, build the CLI from this repository:

```sh
cargo install --locked --path crates/portero-cli
```

For Codex and other MCP clients (no plugin yet), register the server and, if you want the agent to use it unprompted, paste the short instructions snippet from the guide: [using Portero from coding agents](docs/AGENTS_INTEGRATION.md).

## Build the menu bar app

Use a Mac with full Xcode and the stable Rust toolchain. From the repository root:

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
scripts/verify.sh app
```

The check builds the Rust XCFramework and generates the matching Swift bindings in `app/Generated`, then builds `app/Portero.xcodeproj`. Rebuild the XCFramework with `scripts/build-xcframework.sh` after changing the Rust bridge. To launch from Xcode, open the project and run the shared `Portero` scheme.

## License

Licensed under either of

- Apache License, Version 2.0 ([`LICENSE-APACHE`](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([`LICENSE-MIT`](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

Portero includes open source crates under their own licenses; their notices are in [`THIRD-PARTY-LICENSES.txt`](THIRD-PARTY-LICENSES.txt) and inside the app bundle (`Contents/Resources`).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
