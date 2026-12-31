vim.bo.commentstring = "// %s"
vim.bo.shiftwidth = 4
vim.bo.softtabstop = 4
vim.bo.expandtab = true

-- Highlighting needs the parser. Without it the file opens as plain text.
pcall(vim.treesitter.start)
