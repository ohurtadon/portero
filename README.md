# Portero

A macOS menu bar app that shows what is listening on your machine's ports, grouped by project, with the context that projects declare (`portero.json`) and that AI coding agents add over MCP.

- Core, daemon and CLI in **Rust**; interface in **SwiftUI** (`MenuBarExtra`), bridged with UniFFI.
- Status: the CLI and read-only menu bar app are available for local development builds.

Design document: [`docs/DESIGN.md`](docs/DESIGN.md). Development plan: [`docs/PLAN.md`](docs/PLAN.md).

Guides: [`portero.json` for your projects](docs/MANIFEST.md) and [using Portero from coding agents](docs/AGENTS_INTEGRATION.md) (`portero mcp`).

Contributing: [`CONTRIBUTING.md`](CONTRIBUTING.md). Security reports: [`SECURITY.md`](SECURITY.md).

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

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
