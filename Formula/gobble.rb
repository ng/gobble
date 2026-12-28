class Gobble < Formula
  desc "Inspect Git worktrees, agent scratchpads, and build outputs"
  homepage "https://github.com/ng/gobble"
  version "0.2.0"

  on_arm do
    url "https://github.com/ng/gobble/releases/download/v0.2.0/gobble-v0.2.0-aarch64-apple-darwin.tar.gz"
    sha256 "0292641e86e299c8878fb775a43c85b1754c5e9af81e377d63e2e1a270c03da7"
  end

  on_intel do
    url "https://github.com/ng/gobble/releases/download/v0.2.0/gobble-v0.2.0-x86_64-apple-darwin.tar.gz"
    sha256 "0fe34577d5a975bcb154298d6377cc241b50a7fa6ac17044807f1277ea6b2297"
  end

  depends_on :macos

  def install
    bin.install "gobble", "gobble!"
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
