# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 MuaraAI
# Template Homebrew formula for MuaraAI/homebrew-tap (`brew install muaraai/tap/mora`).
# Checksums verified against v0.6.3 GitHub Release SHA256SUMS.txt.

class Mora < Formula
  desc "AI-first programming language with compile-time tensor shapes and native agent primitives"
  homepage "https://github.com/MuaraAI/Mora"
  version "0.6.3"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "d6fbc9dbca25d56203a80818b52420934277697b09011c5a1c96159b9c1e55fe"
    end

    on_intel do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "e4affdc5ff5c10d1b9a0986572063c1bf984d4ff05f306b30a915ee92670298c"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "f6a5a201478099888adbbdf4293869d760444a59faf9f23d1cdb4f9b51d7cde3"
    end

    on_intel do
      url "https://github.com/MuaraAI/Mora/releases/download/v#{version}/mora-#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "ada62f7da6740f7e4e4029647ba4e5351a7d8a681710188bdf0c7b9e18be9199"
    end
  end

  def install
    bin.install "mora"
    bin.install "mora-rt" if File.exist?("mora-rt")
    bin.install "mora-rt-slim" if File.exist?("mora-rt-slim")
    # Linux x86_64 releases from 0.6.4 onward ship the self-hosted compiler
    # and a marker that makes `mora build --native` default to it.
    if OS.linux? && Hardware::CPU.intel?
      bin.install "morac" if File.exist?("morac")
      (bin/"mora-native-default").write("morac\n") if File.exist?("morac")
    end
    doc.install "LICENSE", "NOTICE"
  end

  test do
    assert_match "mora #{version}", shell_output("#{bin}/mora --version")
  end
end
