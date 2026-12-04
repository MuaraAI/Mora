#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
EDITORS_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$EDITORS_DIR/.." && pwd)"
OUT_VSIX="$EDITORS_DIR/mora-lang-0.3.1.vsix"
WITH_SKILLS_TARGET=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --with-skills)
      if [ "$#" -lt 2 ]; then
        echo "Error: --with-skills requires a workspace directory argument." >&2
        exit 1
      fi
      WITH_SKILLS_TARGET="$2"
      shift 2
      ;;
    --out)
      if [ "$#" -lt 2 ]; then
        echo "Error: --out requires a file path argument." >&2
        exit 1
      fi
      OUT_VSIX="$2"
      shift 2
      ;;
    -h|--help)
      echo "Usage: $0 [--out path.vsix] [--with-skills /path/to/workspace]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

python3 "$EDITORS_DIR/package-vsix.py" --out "$OUT_VSIX"

if command -v antigravity >/dev/null 2>&1; then
  echo "Installing $OUT_VSIX into Antigravity IDE..."
  antigravity --install-extension "$OUT_VSIX"
else
  echo "Antigravity CLI ('antigravity') not found in PATH."
  echo "Install manually in Antigravity IDE:"
  echo "  1. Open Extensions (Ctrl+Shift+X or Cmd+Shift+X)"
  echo "  2. Click '...' (More Actions) -> 'Install from VSIX...'"
  echo "  3. Select: $OUT_VSIX"
fi

if [ -n "$WITH_SKILLS_TARGET" ]; then
  SKILLS_DST="$WITH_SKILLS_TARGET/.agents/skills"
  mkdir -p "$SKILLS_DST"
  for skill_dir in "$REPO_ROOT"/skills/mora*; do
    if [ -d "$skill_dir" ]; then
      skill_name="$(basename "$skill_dir")"
      rm -rf "$SKILLS_DST/$skill_name"
      cp -R "$skill_dir" "$SKILLS_DST/$skill_name"
      echo "Installed skill '$skill_name' -> $SKILLS_DST/$skill_name"
    fi
  done
fi
