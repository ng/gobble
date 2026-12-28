class Gobble < Formula
  desc "Inspect Git worktrees, agent scratchpads, and build outputs"
  homepage "https://github.com/ng/gobble"
  version "0.1.0"

  on_arm do
    url "https://github.com/ng/gobble/releases/download/v0.1.0/gobble-v0.1.0-aarch64-apple-darwin.tar.gz"
    sha256 "5efb342df9bfed62725f9df1847ca0a7f7d1d0dabeae7a1a262f336dee04bf89"
  end

  on_intel do
    url "https://github.com/ng/gobble/releases/download/v0.1.0/gobble-v0.1.0-x86_64-apple-darwin.tar.gz"
    sha256 "60dc316d10e9a91233996e8330379a54b9d72e365910b6da3bb8e755e4ade3dd"
  end

  depends_on :macos

  def install
    bin.install "gobble"
  end

  test do
    assert_match "Usage: gobble", shell_output("#{bin}/gobble --help")
    assert_equal "gobble #{version}", shell_output("#{bin}/gobble --version").strip
    system "git", "init", "-q"
    (testpath/"target").mkpath
    (testpath/"target/example").write "example"
    report = JSON.parse(shell_output("#{bin}/gobble scan --json"))
    assert_empty report.fetch("warnings")
    assert_equal [(testpath/"target").realpath.to_s], report.fetch("directories").map { |d| d.fetch("path") }
    assert_empty JSON.parse(shell_output("#{bin}/gobble trees --json")).fetch("trees")
  end
end
