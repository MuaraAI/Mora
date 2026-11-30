# Mora for Neovim

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Filetype detection, Vim syntax highlighting, and zero-dependency LSP 3.17 setup for Mora (`.mr`) using `mora lsp`.

## Installation (`lazy.nvim`)

If you point `lazy.nvim` at the Mora repository's `editors/neovim` directory (or clone it locally):

```lua
{
  dir = "/path/to/Mora/editors/neovim",
  ft = "mora",
  config = function()
    require("mora").setup({
      cmd = { "mora", "lsp" },
    })
  end,
}
```

## Manual Setup (`init.lua`)

```lua
vim.opt.rtp:append("/path/to/Mora/editors/neovim")
require("mora").setup()
```

Works on Neovim 0.11+ (`vim.lsp.config`) and Neovim 0.9 to 0.10 (`vim.lsp.start`).
