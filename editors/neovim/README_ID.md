# Mora untuk Neovim

> Bahasa: [English](README.md) | **Bahasa Indonesia**

Deteksi filetype, syntax highlighting Vim, dan setup LSP 3.17 tanpa dependensi luar untuk Mora (`.mr`) menggunakan `mora lsp`.

## Pemasangan (`lazy.nvim`)

Arahkan `lazy.nvim` ke direktori `editors/neovim` milik repository Mora (atau clone secara lokal):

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

## Setup Manual (`init.lua`)

```lua
vim.opt.rtp:append("/path/to/Mora/editors/neovim")
require("mora").setup()
```

Berjalan di Neovim 0.11+ (`vim.lsp.config`) maupun Neovim 0.9 sampai 0.10 (`vim.lsp.start`).
