#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
"""Build a zero-dependency .vsix archive from editors/vscode/."""

import argparse
import html
import json
from pathlib import Path
import zipfile

CONTENT_TYPES_XML = """<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension=".json" ContentType="application/json" />
  <Default Extension=".js" ContentType="application/javascript" />
  <Default Extension=".png" ContentType="image/png" />
  <Default Extension=".svg" ContentType="image/svg+xml" />
  <Default Extension=".md" ContentType="text/markdown" />
  <Default Extension=".vsixmanifest" ContentType="text/xml" />
</Types>
"""


def build_manifest_xml(pkg: dict) -> str:
    publisher = html.escape(pkg["publisher"])
    name = html.escape(pkg["name"])
    version = html.escape(pkg["version"])
    display_name = html.escape(pkg.get("displayName", name))
    description = html.escape(pkg.get("description", ""))
    icon_tag = ""
    icon_asset = ""
    if "icon" in pkg:
        icon_path = html.escape(f"extension/{pkg['icon']}")
        icon_tag = f"\n    <Icon>{icon_path}</Icon>"
        icon_asset = f'\n    <Asset Type="Microsoft.VisualStudio.Services.Icons.Default" Path="{icon_path}" Addressable="true" />'
    return f"""<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011">
  <Metadata>
    <Identity Language="en-US" Id="{name}" Version="{version}" Publisher="{publisher}" />
    <DisplayName>{display_name}</DisplayName>
    <Description xml:space="preserve">{description}</Description>
    <Categories>Programming Languages,Themes</Categories>{icon_tag}
  </Metadata>
  <Installation>
    <InstallationTarget Id="Microsoft.VisualStudio.Code" Version="[1.85.0,)" />
  </Installation>
  <Dependencies />
  <Assets>
    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true" />{icon_asset}
  </Assets>
</PackageManifest>
"""


def package_vsix(src_dir: Path, out_path: Path) -> int:
    pkg_path = src_dir / "package.json"
    pkg = json.loads(pkg_path.read_text(encoding="utf-8"))
    manifest_xml = build_manifest_xml(pkg)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    files = sorted(
        p for p in src_dir.rglob("*") if p.is_file() and ".git" not in p.parts
    )
    with zipfile.ZipFile(out_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        zf.writestr("[Content_Types].xml", CONTENT_TYPES_XML)
        zf.writestr("extension.vsixmanifest", manifest_xml)
        for f in files:
            rel = f.relative_to(src_dir).as_posix()
            zf.write(f, arcname=f"extension/{rel}")
    return len(files)


def main() -> int:
    editors_dir = Path(__file__).resolve().parent
    src_dir = editors_dir / "vscode"
    pkg = json.loads((src_dir / "package.json").read_text(encoding="utf-8"))
    default_out = editors_dir / f"{pkg['name']}-{pkg['version']}.vsix"

    parser = argparse.ArgumentParser(description="Package editors/vscode/ into a .vsix archive.")
    parser.add_argument("--out", type=Path, default=default_out, help="Output .vsix file path")
    args = parser.parse_args()

    count = package_vsix(src_dir, args.out)
    print(f"Packaged {count} files -> {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
