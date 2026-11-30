-- Zero-dependency Mora (.mr) setup for Neovim 0.9+
local M = {}

local function find_root(fname)
  local markers = { "SKILL.md", ".git", "Cargo.toml" }
  if vim.fs and vim.fs.root then
    return vim.fs.root(fname, markers) or vim.fs.dirname(fname)
  end
  return vim.fn.fnamemodify(fname, ":p:h")
end

function M.setup(opts)
  opts = opts or {}
  local cmd = opts.cmd or { "mora", "lsp" }

  vim.filetype.add({
    extension = {
      mr = "mora",
    },
  })

  if vim.lsp and vim.lsp.config and vim.lsp.enable then
    vim.lsp.config("mora", {
      cmd = cmd,
      filetypes = { "mora" },
      root_markers = { "SKILL.md", ".git" },
    })
    vim.lsp.enable("mora")
    return
  end

  local group = vim.api.nvim_create_augroup("MoraLsp", { clear = true })
  vim.api.nvim_create_autocmd("FileType", {
    group = group,
    pattern = "mora",
    callback = function(args)
      local root_dir = find_root(args.file)
      vim.lsp.start({
        name = "mora-lsp",
        cmd = cmd,
        root_dir = root_dir,
      })
    end,
  })
end

return M
