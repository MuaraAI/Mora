# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Template Homebrew formula for MuaraAI/homebrew-tap (`brew install muaraai/tap/mora`).
# Checksums verified against v0.3.1 GitHub Release SHA256SUMS.txt.

class Mora < Formula
  desc "AI-first programming language with compile-time tensor shapes and native agent primitives"
  homepage "https://github.com/MuaraAI/Mora"
  version "0.3.1"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "54b7868b223ca520a37bc601e4e06de3dc6a9dec948e1239a1dbb0d5fa259bf5"
    end

    on_intel do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "7b9e169b007f73c3e33bcf18c630cf604dc979a43066f1e8925c47a02232ca92"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "0eafaa4e50288d6867c56d58b63cb7022a79924d5ce20c0e3001566c21d99120"
    end

    on_intel do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "a334b6cb495b6aa0e43f1186151f3d4fac1f5b2debc1e1d0a8e4f2083c71995b"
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
