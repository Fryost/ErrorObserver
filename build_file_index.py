import collections
import gzip
import re
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent
MIRROR = "http://archive.ubuntu.com/ubuntu/dists/{}/Contents-amd64.gz"
SUITES = ["noble", "noble-updates"]

LIBRARY = re.compile(r"^(?:usr/)?lib/(?:x86_64-linux-gnu/)?(lib[^/]+\.so(?:\.[0-9]+)*)$")
PKGCONFIG = re.compile(r"^usr/(?:lib/x86_64-linux-gnu|lib|share)/pkgconfig/([^/]+)\.pc$")
HEADER = re.compile(r"^usr/include/(?:x86_64-linux-gnu/)?(.+\.(?:h|hpp|hh|hxx))$")
CMAKE = re.compile(r"^usr/(?:lib/x86_64-linux-gnu|lib|share)/cmake/[^/]+/([A-Za-z0-9_+-]+?)(?:-config|Config)\.cmake$", re.I)


def download(suite):
	target = ROOT / "data" / f"Contents-{suite}.gz"
	if not target.exists():
		print("Downloading", MIRROR.format(suite))
		urllib.request.urlretrieve(MIRROR.format(suite), target)
	return target


def pick(packages, development):
	usable = [p for p in packages if not p.endswith(("-dbg", "-dbgsym")) and "cross" not in p and not p.startswith(("lib32", "libx32", "lib64"))]
	if not usable:
		return None
	preferred = [p for p in usable if p.endswith("-dev") == development]
	return sorted(preferred or usable, key=lambda p: (len(p), p))[0]


def main():
	tables = {"lib": collections.defaultdict(set), "pc": collections.defaultdict(set), "h": collections.defaultdict(set), "cmake": collections.defaultdict(set)}
	for suite in SUITES:
		for line in gzip.open(download(suite), "rt", errors="replace"):
			try:
				path, owners = line.rstrip("\n").rsplit(None, 1)
			except ValueError:
				continue
			packages = [owner.split("/")[-1] for owner in owners.split(",")]
			for kind, pattern in [("lib", LIBRARY), ("pc", PKGCONFIG), ("h", HEADER), ("cmake", CMAKE)]:
				match = pattern.match(path)
				if match:
					key = match.group(1).lower() if kind == "cmake" else match.group(1)
					tables[kind][key].update(packages)
					break
	output = ROOT / "data" / "file_packages.tsv.gz"
	counts = collections.Counter()
	with gzip.open(output, "wt", compresslevel=9) as handle:
		for kind, development in [("lib", False), ("pc", True), ("h", True), ("cmake", True)]:
			for key in sorted(tables[kind]):
				package = pick(tables[kind][key], development)
				if package:
					handle.write(f"{kind}\t{key}\t{package}\n")
					counts[kind] += 1
	print("Saved:", output, dict(counts))


if __name__ == "__main__":
	main()
