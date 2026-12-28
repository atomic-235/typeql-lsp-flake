# typeql-lsp

A Rust Language Server Protocol server for **TypeDB TypeQL** (`.tql`), packaged
like the other single-writer release flakes: CI builds a static musl binary,
publishes it as a GitHub release asset, and `package.nix` consumes that asset.

## Features

- **Diagnostics** — parse errors from the official TypeQL Rust parser
  (`typeql` crate), published as `textDocument/publishDiagnostics`.
- **Completion** — TypeQL keywords, annotations (`@key`, `@card`, ...), value
  types, and schema labels defined in the document.
- **Hover** — definition kind and source line for schema labels; keyword,
  annotation and value-type descriptions.
- **Go to definition / references** — schema labels within the document.
- **Document symbols** — entities, relations, attributes, roles, structs and
  functions defined in the document.

## Usage

```lua
vim.lsp.config("typeql", {
  cmd = { "typeql-lsp" },
  filetypes = { "typeql" },
  root_markers = { ".git" },
})
vim.lsp.enable("typeql")
```

## Packages

| Attribute | Contents |
|---|---|
| `packages.<system>.default` | the published release asset |
| `packages.<system>.typeql-lsp` | alias of `default` |
| `packages.<system>.static` | static musl build used by CI |

`overlays.default` provides `pkgs.typeql-lsp`.

## Build

```sh
nix build .#static     # static musl binary, published as the release asset
nix build .#default    # the asset, fetched back
cargo test             # analysis tests
```

The release workflow builds `.#static`, publishes `typeql-lsp-linux-x86_64`,
writes the hash into `version.json`, and verifies that `.#default` consumes the
published asset before committing.
