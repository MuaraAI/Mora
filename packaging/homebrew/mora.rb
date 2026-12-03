# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Template Homebrew formula for MuaraAI/homebrew-tap (`brew install muaraai/tap/mora`).
# Checksums verified against v0.3.0 GitHub Release SHA256SUMS.txt.

class Mora < Formula
  desc "AI-first programming language with compile-time tensor shapes and native agent primitives"
  homepage "https://github.com/MuaraAI/Mora"
  version "0.3.0"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "a55953ff2f388ed3131bd9240c6f91a38d3d4c0e766e85f35ab151d5ad32d973"
    end

    on_intel do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "db55b3ede78c40173c1c104b820024e2788175fd47afec82d12e9553bed733cd"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "d1c7fb1d9455cd269fa551afb02532c991a28d3e15bdb660e458ff53d0e2de20"
    end

    on_intel do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "a05c09741f1dcf15b8dbee20634606acf9580bb8581fc9c5d8b990061a934b77"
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
