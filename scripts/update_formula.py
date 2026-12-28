"""Update the macOS release URLs and SHA-256 values while keeping formula tests."""
from pathlib import Path
import re
import sys
import tomllib

tag = sys.argv[1]
version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
if not re.fullmatch(r"v\d+\.\d+\.\d+", tag) or tag != f"v{version}":
    sys.exit(f"Refusing to install {tag} over main at {version}")
checksums = {}
for line in Path("SHA256SUMS").read_text().splitlines():
    digest, archive = line.split()
    if not re.fullmatch("[0-9a-f]{64}", digest) or archive in checksums:
        sys.exit(f"Invalid checksum entry for {archive}")
    checksums[archive] = digest

path = Path("Formula/gobble.rb")
formula = path.read_text()
prefix, sep, _ = formula.partition('  homepage "https://github.com/ng/gobble"')
if not sep or "  test do" not in formula:
    sys.exit("Unexpected formula structure")
result = prefix + sep + f'\n  version "{version}"\n\n'
for arch, target in [("arm", "aarch64"), ("intel", "x86_64")]:
    archive = f"gobble-{tag}-{target}-apple-darwin.tar.gz"
    result += f'''  on_{arch} do
    url "https://github.com/ng/gobble/releases/download/{tag}/{archive}"
    sha256 "{checksums[archive]}"
  end

'''
# The first release predates the batch shortcut.
binaries = '"gobble"' if tag == "v0.1.0" else '"gobble", "gobble!"'
result += f'''  depends_on :macos

  def install
    bin.install {binaries}
  end

'''
path.write_text(result + formula[formula.index("  test do"):])
