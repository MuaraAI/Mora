# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Template Homebrew formula for MuaraAI/homebrew-tap (`brew install muaraai/tap/mora`).
# Replace PLACEHOLDER_* SHA-256 values from SHA256SUMS.txt after release publication.

class Mora < Formula
  desc "AI-first programming language with compile-time tensor shapes and native agent primitives"
  homepage "https://github.com/MuaraAI/Mora"
  version "0.3.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "PLACEHOLDER_DARWIN_ARM64_SHA256"
    end

    on_intel do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "PLACEHOLDER_DARWIN_X86_64_SHA256"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "PLACEHOLDER_LINUX_ARM64_SHA256"
    end

    on_intel do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "PLACEHOLDER_LINUX_X86_64_SHA256"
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
