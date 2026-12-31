# Editor support for Omen

A Tree-sitter grammar for `.omn` files, with setup for Zed and Neovim.

| Editor | What you get | How to set it up |
| --- | --- | --- |
| Zed | Highlighting, outline, bracket matching, indentation, `//` comments | [Zed](#zed), a dev extension from a local checkout |
| Neovim 0.11 or newer | Highlighting, folds, `//` comments. Indentation with nvim-treesitter | [Neovim](nvim/README.md) |
| Other Tree-sitter tools | The grammar and queries | [Other editors](#other-editors) |

Nothing here is published. There is no marketplace extension and no mirror
repository, and the generated parser is not checked in. You build from your own
checkout. You need the [Tree-sitter CLI](https://tree-sitter.github.io/tree-sitter/)
(tested with 0.27.3) and a C compiler.

```sh
npm install -g tree-sitter-cli@0.27.3
```

The grammar uses Tree-sitter ABI 15.

There is no language server. Use `omen check` for errors.

## Zed

These steps have not been tried in Zed. The git repository step below was run.

Zed loads a grammar from a git repository that contains `src/parser.c`. Make a
local one. Run this from the root of your Omen checkout:

```sh
cp -R editors/tree-sitter ~/tree-sitter-omen
cd ~/tree-sitter-omen
tree-sitter generate --abi 15
git init
git add -f grammar.js tree-sitter.json package.json queries src
git commit -m "Generated parser"
git rev-parse HEAD
```

In `editors/zed/extension.toml`, set `repository` to the `file://` URL of that
directory, written as a full path, and `rev` to the printed commit. Then run
**zed: install dev extension** in Zed and choose `editors/zed/`. Keep these two
local values out of your commits.

After a grammar change, copy and commit again, update `rev`, delete
`editors/zed/grammars/` if it exists, and reinstall.

## Other editors

Build a parser library from the checkout:

```sh
cd editors/tree-sitter
tree-sitter generate --abi 15
tree-sitter build -o omen.so .
```

The queries are in `editors/tree-sitter/queries/`. The language name is `omen`,
the scope is `source.omen` and the file type is `omn`. Capture names differ
between editors, so expect to adjust them.

## Working on the grammar

| Path | Purpose |
| --- | --- |
| `tree-sitter/grammar.js` | The grammar. No external scanner |
| `tree-sitter/queries/` | The source copy of every shared query |
| `tree-sitter/test/corpus/` | Expected trees, and sources that must fail |
| `tree-sitter/test/highlight/` | Highlight assertions |
| `zed/` | Zed extension |
| `nvim/` | Neovim plugin |

The compiler's parser, `crates/omen-syntax/src/parser.rs`, is the authority.
[GRAMMAR.md](../docs/spec/GRAMMAR.md) describes the same language. After a
change to either, update `grammar.js` and run:

```sh
cd editors/tree-sitter
tree-sitter generate --abi 15
tree-sitter test
tree-sitter parse -q -s ../../examples/*.omn ../../tests/*/*.omn \
  ../../crates/omen-syntax/tests/fixtures/*.omn \
  ../../crates/omen-testgen/tests/models/*.omn
```

A new keyword goes in both `grammar.js` and `queries/highlights.scm` as a quoted
word. A Rust test checks the words in `ITEM_WORDS` and `RESERVED`. It does not
check clause words such as `because` or `using`.

`tree-sitter test --update` rewrites the expected trees. Read the new trees
before you keep them.

### Query sync rule

`tree-sitter/queries/*.scm` is the only place to edit a shared query. Copy it
byte for byte to the editors that use it. No symlinks. A Rust test fails if a
copy differs.

| Query | Zed | Neovim | Notes |
| --- | --- | --- | --- |
| `highlights.scm` | yes | yes | |
| `indents.scm` | yes | yes | Carries both capture conventions. Neovim needs nvim-treesitter to use it |
| `brackets.scm` | yes | no | Neovim matches brackets itself |
| `outline.scm` | yes | no | Zed's outline panel |
| `locals.scm` | no | yes | Also used by `tree-sitter highlight` |

`nvim/queries/omen/folds.scm` is for Neovim only and is edited in place.

```sh
cp editors/tree-sitter/queries/{highlights,brackets,indents,outline}.scm editors/zed/languages/omen/
cp editors/tree-sitter/queries/{highlights,locals,indents}.scm editors/nvim/queries/omen/
```

### Known differences from the compiler

The grammar is for editing. `omen check` decides what is valid.

It accepts some things the compiler rejects as syntax errors:

- A comparison chained onto a lambda, as in `|x| x < 1 < 2`.
- A decimal type index, as in `Vec<Prob, 1.5>`.
- A reciprocal unit that does not start with 1, as in `Qty<2/Year>`.
- Nesting deeper than 200 levels.

It rejects something the compiler reports later:

- A `unit` definition that is not a product or quotient of units and numbers,
  such as `unit u = date("x");`. The compiler reads any expression there and
  then reports `E-UNIT`.

Trees differ from the compiler's syntax tree in small ways:

- A dotted name in an expression, such as `shared.rate`, is a `field_expression`.
  The compiler reads it as one path and resolves it later.
- Parentheses after `update ... using Likelihood` are always a variance. The
  compiler does this only for `Normal`.

Error recovery is Tree-sitter's own, so highlighting around a mistake may not
match where the compiler points.

### The explorer's tokenizer

`ui/js/source.js` has its own small tokenizer for the local explorer. It does not
use this grammar and no test ties the two together. Its keyword list is updated
by hand.
