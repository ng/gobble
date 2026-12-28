class Gobble < Formula
  desc "Inspect Git worktrees, agent scratchpads, and build outputs"
  homepage "https://github.com/ng/gobble"
  url "https://github.com/ng/gobble/archive/refs/tags/v0.1.0.tar.gz"
  sha256 "9c68744f10ccf3ad55721599b9aae644542aed58fc142e218efaa92d7b4251b4"

  depends_on "rust" => :build
  depends_on :macos

  def install
    system "cargo", "install", *std_cargo_args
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
