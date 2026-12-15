# portinel-manifest

The `portinel.json` manifest format for [Portinel](https://github.com/ohurtadon/portinel): types, validation with field paths, the JSON Schema, and the trust hash.

- Parses and validates a manifest, reporting the JSON path and position of every problem.
- Generates the JSON Schema published at `https://raw.githubusercontent.com/ohurtadon/portinel/main/schema/portinel.schema.json`.
- Computes the trust hash over the executable fields only (`id`, `cwd`, `start`, `stop`, `env`, `kind`), so renaming a service or editing a panel does not ask for approval again.

The format is described in the [manifest guide](https://github.com/ohurtadon/portinel/blob/main/docs/MANIFEST.md). Its API is not stable yet.

Licensed under either of Apache-2.0 or MIT, at your option.
