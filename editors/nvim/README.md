# Omen for Neovim

Filetype detection, settings and queries for `.omn` files. Needs Neovim 0.11 or
newer, the Tree-sitter CLI and a C compiler.

These steps have not been tried in Neovim. The queries load in the Tree-sitter
CLI, and `tree-sitter build` produces the parser.

Replace `/path/to/omen` with your checkout.

## Without nvim-treesitter

Build the parser into a directory Neovim searches. The default data directory
is shown. `:echo stdpath("data")` prints yours.

```sh
cd /path/to/omen/editors/tree-sitter
tree-sitter generate --abi 15
mkdir -p ~/.local/share/nvim/site/parser
tree-sitter build -o ~/.local/share/nvim/site/parser/omen.so .
```

Add the plugin to the runtime path in `init.lua`:

```lua
vim.opt.runtimepath:append("/path/to/omen/editors/nvim")
```

With lazy.nvim, use a local spec instead:

```lua
{ dir = "/path/to/omen/editors/nvim", lazy = false }
```

This gives highlighting and `//` comments. For folds:

```lua
vim.api.nvim_create_autocmd("FileType", {
  pattern = "omen",
  callback = function()
    vim.wo.foldmethod = "expr"
    vim.wo.foldexpr = "v:lua.vim.treesitter.foldexpr()"
    vim.wo.foldlevel = 99
  end,
})
```

## With nvim-treesitter

Add the plugin as above. Run `tree-sitter generate --abi 15` in
`editors/tree-sitter` first. Then register the parser and run `:TSInstall omen`.

On the `main` branch:

```lua
vim.api.nvim_create_autocmd("User", {
  pattern = "TSUpdate",
  callback = function()
    require("nvim-treesitter.parsers").omen = {
      install_info = { path = "/path/to/omen/editors/tree-sitter" },
    }
  end,
})
```

On the `master` branch:

```lua
require("nvim-treesitter.parsers").get_parser_configs().omen = {
  install_info = {
    url = "/path/to/omen/editors/tree-sitter",
    files = { "src/parser.c" },
  },
  filetype = "omen",
}
```

Indentation comes from `queries/omen/indents.scm` once you turn on
nvim-treesitter's indentation for `omen`.
