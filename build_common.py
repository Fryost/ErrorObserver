import re
import subprocess
import tempfile
from pathlib import Path

from build_manual import ALIASES, BUILTINS

# Builds data/common_commands.txt: the commands a normal Ubuntu install has (packages with priority
# required, important or standard), plus shell builtins. The translator suggests only these, and
# commands used often in the real training data (added when it loads). Runs on Ubuntu.
ROOT = Path(__file__).parent
OUTPUT = ROOT / "data" / "common_commands.txt"
PRIORITIES = ("required", "important", "standard")
# Subcommands with their own man page (git commit -> git-commit) come from these packages.
SUBCOMMAND_PACKAGES = ["git-man"]


def standard_packages():
	available = subprocess.run(["apt-cache", "dumpavail"], capture_output=True, text=True).stdout
	found = set()
	for block in available.split("\n\n"):
		name = re.search(r"^Package: (\S+)", block, re.M)
		priority = re.search(r"^Priority: (\S+)", block, re.M)
		if name is not None and priority is not None and priority.group(1) in PRIORITIES:
			found.add(name.group(1))
	return found


def subcommand_pages():
	names = set()
	with tempfile.TemporaryDirectory() as folder:
		for package in SUBCOMMAND_PACKAGES:
			subprocess.run(["apt-get", "download", "-qq", package], cwd=folder, capture_output=True)
		for deb in Path(folder).glob("*.deb"):
			listing = subprocess.run(["dpkg-deb", "-c", str(deb)], capture_output=True, text=True).stdout
			names |= set(re.findall(r"/man1/([^/\s]+)\.1\.gz", listing))
	return names


def main():
	packages = standard_packages()
	commands = set(BUILTINS)
	for line in open(ROOT / "data" / "command_packages.tsv", encoding="utf-8"):
		parts = line.rstrip("\n").split("\t")
		if len(parts) >= 2 and parts[1] in packages:
			commands.add(parts[0])
	commands |= subcommand_pages()
	for name, sources in ALIASES.items():
		if any(source in commands for source in sources):
			commands.add(name)
	OUTPUT.write_text("\n".join(sorted(commands)) + "\n", encoding="utf-8")
	print("Standard packages:", len(packages), "- commands saved:", len(commands), "->", OUTPUT)


if __name__ == "__main__":
	main()
