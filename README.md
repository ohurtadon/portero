# Portinel

A macOS menu bar app built in Rust that shows what is listening on your machine's ports, grouped by project, with the context that projects declare (`portinel.json`) and that AI coding agents add over MCP.

- Core, daemon and CLI in **Rust**; interface in **SwiftUI** (`MenuBarExtra`), bridged with UniFFI.
- Status: the app, the CLI, `portinel.json` manifests and the agent integration all work today. The signed and notarized app is on [GitHub Releases](https://github.com/ohurtadon/portinel/releases) and in Homebrew.

Design document: [`docs/DESIGN.md`](docs/DESIGN.md). Development plan: [`docs/PLAN.md`](docs/PLAN.md).

Guides: [`portinel.json` for your projects](docs/MANIFEST.md) and [using Portinel from coding agents](docs/AGENTS_INTEGRATION.md) (`portinel mcp`).

Contributing: [`CONTRIBUTING.md`](CONTRIBUTING.md). Security reports: [`SECURITY.md`](SECURITY.md).

## Install

Portinel needs macOS 14 (Sonoma) or later and runs on Apple silicon and Intel.

| Way | Status |
|---|---|
| Disk image from [GitHub Releases](https://github.com/ohurtadon/portinel/releases): open it and drag Portinel to Applications. | Signed and notarized. |
| Homebrew: `brew install --cask ohurtadon/tap/portinel` installs the app and the `portinel` command. | Available. |
| Build from source (below). | Works today. |

The first time you install with Homebrew, it asks `Do you want to proceed with the trust change? [y/n]`: answer `y`. The cask links the `portinel` command into Homebrew's `bin` directory.

To build from source, [build the menu bar app](#build-the-menu-bar-app) and, for the `portinel` command alone, run:

```sh
cargo install --locked --path crates/portinel-cli
```

## Quick start

1. **Open Portinel.** It lives in the menu bar, with the number of development servers next to its icon. Open its popover to see every listening port grouped by project and branch. In Settings, turn on **Open at login**, and install the `portinel` command if you want it in your terminal (it links it into `/usr/local/bin`).
2. **Look around.** Start any dev server and it shows up with its project, branch and page title. From the same row you can open it in the browser, copy its URL, reveal its folder, open a terminal there or stop it. The star marks a port as a favorite; the **Favorites** toggle limits the list to those, and a favorite that stopped stays listed as closed. From the terminal, `portinel ls` prints the same list and `portinel info <port>` explains one port.
3. **Declare a project's services.** Commit a `portinel.json` at the repository root:

   ```json
   {
     "version": 1,
     "project": { "name": "My App" },
     "services": [
       {
         "id": "web",
         "name": "Web",
         "kind": "process",
         "port": 3000,
         "url": "http://localhost:3000",
         "start": ["npm", "run", "dev"]
       }
     ]
   }
   ```

4. **Trust it.** Portinel shows the project's services right away, but runs nothing until you review the commands and approve them, in the app. The review shows every argument and environment value exactly as it will run. Changing a command asks again. The commands are argument arrays that Portinel launches directly, never through a shell.
5. **Start, restart, stop.** Use the service's buttons in the popover, or `portinel start|stop|restart web` from the project folder, and read its output with **Logs** or `portinel logs web`. Star a service to keep it in your favorites.
6. **Bring your agent.** [Install the plugin](#use-it-with-ai-coding-agents) so it can find free ports, label what it starts, and start or restart your trusted services over MCP.

The full format is in the [`portinel.json` guide](docs/MANIFEST.md).

## Use it with AI coding agents

Portinel is built to be used by agents as well as people. Through MCP (`portinel mcp`) an agent can see what is listening and which project owns each port, find a free port before starting a server, label the servers it starts so you recognize them in the menu bar, and start, stop and read the logs of the services in a `portinel.json` you trusted, in projects where you allow it. It can never trust a manifest, give itself that permission, run a command that is not in a trusted manifest, or read a secret.

For Claude Code, install the plugin once and it works in every project. It registers the MCP server and adds a skill that tells the agent when to use Portinel, so you do not have to add instructions to each project's `AGENTS.md`:

```text
/plugin marketplace add ohurtadon/portinel
/plugin install portinel@portinel
```

The plugin runs `portinel mcp`, so the `portinel` binary must be on your `PATH` and the app must be running. Until the signed release, build the CLI from this repository:

```sh
cargo install --locked --path crates/portinel-cli
```

For Codex and other MCP clients (no plugin yet), register the server and, if you want the agent to use it unprompted, paste the short instructions snippet from the guide: [using Portinel from coding agents](docs/AGENTS_INTEGRATION.md).

## Build the menu bar app

Use a Mac with full Xcode and the stable Rust toolchain. From the repository root:

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
scripts/verify.sh app
```

The check builds the Rust XCFramework and generates the matching Swift bindings in `app/Generated`, then builds `app/Portinel.xcodeproj`. Rebuild the XCFramework with `scripts/build-xcframework.sh` after changing the Rust bridge. To launch from Xcode, open the project and run the shared `Portinel` scheme.

## License

Licensed under either of

- Apache License, Version 2.0 ([`LICENSE-APACHE`](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([`LICENSE-MIT`](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

Portinel includes open source crates under their own licenses; their notices are in [`THIRD-PARTY-LICENSES.txt`](THIRD-PARTY-LICENSES.txt) and inside the app bundle (`Contents/Resources`).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
