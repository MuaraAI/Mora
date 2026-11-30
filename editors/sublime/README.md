# Mora for Sublime Text

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Syntax highlighting and LSP 3.17 support for `.mr` files in Sublime Text 4.

## Setup

1. Ensure the `mora` binary is installed in your `PATH`.
2. Copy `../vscode/syntaxes/mora.tmLanguage.json` into your Sublime `Packages/User/` folder so Sublime recognizes the `source.mora` scope for `.mr` files.
3. Install the **LSP** package from Package Control, then open **Preferences -> Package Settings -> LSP -> Settings** and add the `"clients"` entry from `LSP-Mora.sublime-settings`.
