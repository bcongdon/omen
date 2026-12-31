# Compiler workflow

How to change the workspace. [AGENTS.md](../AGENTS.md) has the crate map and change process.
[Invariants](invariants.md) has the review bar.

## Toolchain

The workspace uses edition 2024 and declares Rust 1.88. `omen-jit` needs 1.98, and it is a workspace
member, so commands over the whole workspace need 1.98 too. For WASM:

```sh
rustup target add wasm32-unknown-unknown
```

## Inner loop

Add the smallest failing test, edit the owning crate, then:

```sh
cargo test -p <crate>
```

Try a model with `cargo run -p omen-cli -- check model.omn`.

Golden tests in `omen-syntax` and `omen-hir` rewrite their expected output under `OMEN_BLESS=1`.
Read the diff before keeping it.

## Workspace gate

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p omen-cli --features jit
cargo check --target wasm32-unknown-unknown -p omen-wasm
```

`--features jit` runs the CLI tests with Cranelift and needs Rust 1.98. One CLI test also builds
`omen-wasm` for release, so the WASM target must be installed.

CI (`.github/workflows/ci.yml`) runs all of this on every push to `main` and on pull requests, with the
UI tests and the grammar below. It publishes nothing.

## Differential tests and fuzzing

`omen-testgen` writes random programs and compares the engine with a second interpreter.
`OMEN_TESTGEN_SCALE` multiplies the number of cases:

```sh
OMEN_TESTGEN_SCALE=20 cargo test -p omen-testgen
```

`fuzz/` is its own workspace with three targets, `source`, `request` and `module`. It needs nightly
and `cargo-fuzz`:

```sh
cargo +nightly fuzz run source
```

## UI

Build the engine, then drive the explorer and the model pages in headless Chrome:

```sh
./ui/build.sh
PLAYWRIGHT=/path/to/playwright-core node ui/test/verify.mjs
PLAYWRIGHT=/path/to/playwright-core node ui/test/pages.mjs
```

See the [UI notes](../ui/README.md).

## Editor grammar

The Tree-sitter grammar and queries are in `editors/tree-sitter/`, with copies of the queries for Zed
and Neovim. With Node installed:

```sh
cd editors/tree-sitter
npm install
npm run generate
npm run test
```

## Docs tests

`cargo test -p omen-cli --test docs_drift` checks the docs: byte budgets, links, commands, flags,
codes, `rust`/`omn` blocks and shown output. For one file:

```sh
OMEN_DOC=docs/defaults.md cargo test -p omen-cli --test docs_drift
```

## How to add

### A diagnostic code

1. Add it to the registry in `omen-diag` (`code`), with its phases and summary.
2. Add the same summary to the table in [Diagnostics](spec/DIAGNOSTICS.md).
3. Write `crates/omen-diag/guide/<CODE>.md` and add its arm in `guide`. An `E-` card's
   `omn-fragment` blocks must raise exactly that code.
4. Emit it from the owning phase, with a failing test.
5. Run `cargo test -p omen-diag` and `cargo test -p omen-mir`.

### A prelude builtin

1. Add it to the table in `omen-hir` (`prelude`).
2. Type it in `omen-types`, lower it in `omen-mir`, run it in `omen-vm` or `omen-infer`.
3. If it runs in batched worlds, cover `wide`, `plan` and `omen-jit`.
4. List it in `crates/omen-diag/guide/std.md` (a test requires this) and in the
   [grammar](spec/GRAMMAR.md).
5. Teach `omen-testgen` to generate it where it can.

### A CLI flag

1. In `omen-cli` (`args`), add it to each command's list and parse it. List it with the other valueless
   flags if it takes none. Add accept and reject tests.
2. If it changes a result, add it to `Options` in `omen-infer`, validate it in `snapshot`, and accept
   the camelCase name in `omen-wasm` and [Host ABI](spec/HOST_ABI.md).
3. Update `crates/omen-diag/guide/overview.md` or `host.md`, and [defaults](defaults.md).

### An example

1. Add `examples/name.omn` with at least one report and check, and run `omen fmt`.
2. Link it from [the examples index](../examples/README.md).
3. Update the program count and expected warnings in `crates/omen-cli/tests/cli.rs`.
4. To show it in the explorer, list it in `ui/build.sh` and `ui/js/app.js`. A page `name.view.js`
   also goes in `PAGES` there and in `ui/test/pages.mjs`.

### A keyword

1. Add it to `ITEM_WORDS` or `RESERVED` in `omen-syntax` (`parser`), then parse and format it.
2. Update the [grammar](spec/GRAMMAR.md) and `crates/omen-diag/guide/syntax.md`.
3. Update the highlighters: `editors/tree-sitter/` (grammar, queries, corpus, editor copies) and
   `KEYWORDS` in `ui/js/source.js`.

### A doc page

1. Put it under `docs/` and link it from [the hub](README.md) or [the guide index](guide/README.md).
2. Give it a byte budget in `docs/docs-budget.tsv`.
3. Run the docs tests. Each Omen block (`rust` fence) must check and be formatted.
