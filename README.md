# Rust

Write your game's code in Rust. This plugin gives `.rs` files completion, error marks and navigation through rust-analyzer.

## Getting started

Open a `.rs` file of your project. The first **Play** generates the project's crate, which rust-analyzer needs to understand the code.

The language server's settings let you choose rust-glancer, which is experimental, in place of rust-analyzer.

## What you need

Pulsar. The plugin comes with the engine and is on by default, so there is nothing to install. A project can turn it off in its `Pulsar.toml`:

```toml
[plugins]
"pulsar.rust" = false
```

- rust-analyzer. The plugin uses the one you have. If it finds none, the "LSP Servers" menu in the footer offers to download it or to install it with rustup. Nothing is downloaded until you choose.
- A Rust toolchain to Build and Play. The editor checks for it and can install it through rustup.

## For developers

`pulsar.rust` is a plugin of [Pulsar-Native](https://github.com/Far-Beyond-Pulsar/Pulsar-Native), which vendors this repository as a git submodule at `plugins/vendor/rust`. It is an editor tool (`editor_only`): a game never links it. A project's `.rs` files are compiled by cargo into its game.

| Path | What |
|---|---|
| `src/lib.rs` | The plugin and the language it registers |
| `src/discovery.rs`, `src/server.rs` | Finding, installing and starting rust-analyzer |
| `src/glancer.rs` | The experimental rust-glancer alternative |
| `src/toolchain.rs` | The toolchain check before Build and Play |
| `tests/` | The plugin's integration tests |

The crate is a member of Pulsar-Native's workspace, so it builds inside a Pulsar-Native checkout (`git clone --recursive`), with `cargo test -p rust_plugin`.
