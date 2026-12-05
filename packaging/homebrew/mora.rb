# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Template Homebrew formula for MuaraAI/homebrew-tap (`brew install muaraai/tap/mora`).
# Checksums verified against v0.4.0 GitHub Release SHA256SUMS.txt.

class Mora < Formula
  desc "AI-first programming language with compile-time tensor shapes and native agent primitives"
  homepage "https://github.com/MuaraAI/Mora"
  version "0.4.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "28c75765f76bdee127aa8d997059fbb258b4e419915436d1974ae4bd9d105c84"
    end

    on_intel do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "0e85a99dc66e73c89cd5921d197818483255cf5240e3ac959cae41c063642499"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "0f5274d0b12105d3ddd60d404f7ab092fa4b983419a6bc3f295b18df805b9d6e"
    end

    on_intel do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "db5f16a34a0a2c10b3c5c56d9ac117c0b6b554dcb81cfca2a17286fc0741fd45"
    end
  end

  def install
    bin.install "mora"
    bin.install "mora-rt" if File.exist?("mora-rt")
    bin.install "mora-rt-slim" if File.exist?("mora-rt-slim")
    doc.install "LICENSE", "NOTICE"
  end

  test do
    assert_match "mora #{version}", shell_output("#{bin}/mora --version")
  end
end
