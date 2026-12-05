# Mora for Antigravity IDE

> Language: **English** | [Bahasa Indonesia](README_ID.md)

Complete integration pack for **Google Antigravity IDE**: syntax highlighting, **Mora Graphite Dark** color theme, `.mr` file icon theme, `mora lsp` language intelligence over stdio, settings preset, and Mora's 5 Agent Skills.

## 1. Install the Extension (`.vsix`)

Build the Mora CLI binary in the repository root and install the extension:

```bash
cargo build --release
./editors/antigravity/install.sh
```

If `antigravity` is not on your `PATH`, the script generates `editors/mora-lang-0.4.0.vsix` and you can sideload it from the UI:

1. Open Extensions (`Ctrl+Shift+X` or `Cmd+Shift+X`).
2. Click `...` (More Actions) at the top right of the Extensions panel.
3. Choose **Install from VSIX...** and select `editors/mora-lang-0.4.0.vsix`.

*(Alternative offline folder copy: copy `editors/vscode/` into `~/.antigravity-ide/extensions/MuaraAI.mora-lang-0.4.0`.)*

## 2. Recommended Settings (`settings.json`)

Merge `editors/antigravity/settings.json` into your Antigravity IDE User Settings (`Ctrl+,` -> Open Settings JSON) to activate the `Mora Graphite Dark` theme, `.mr` file icons, format-on-save (`mora fmt`), and custom `mora` binary path if needed.

## 3. Install Mora Agent Skills into Your Antigravity Workspace

So Antigravity agents write valid shape-checked `.mr` code using [`SKILL.md`](../../SKILL.md) conventions, copy Mora's 5 skills (`mora`, `mora-lang`, `mora-agents`, `mora-native`, `mora-compiler`) into any project's `.agents/skills/`:

```bash
./editors/antigravity/install.sh --with-skills /path/to/your-workspace
```

Or via `skills` CLI:

```bash
npx skills add MuaraAI/Mora
```
