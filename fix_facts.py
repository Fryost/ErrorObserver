import gzip
import re
from pathlib import Path

DATA = Path(__file__).parent / "data"
MAX_FACTS = 4

COMMAND_NOT_FOUND = re.compile(r"(?:Command '([\w.+-]+)' not found|(?:bash|zsh|sh|sudo): (?:line \d+: )?([\w.+-]+): (?:command )?not found|^[^\s:]+: (?:line )?\d+: ([\w.+-]+): (?:command )?not found|(?:^|\s)([\w.+-]+): command not found|zsh: command not found: ([\w.+-]+))", re.MULTILINE)
PACKAGE_NAMED = re.compile(r"Unable to locate package ([\w.+-]+)|Package '?([\w.+-]+)'? has no installation candidate|E: Package '([\w.+-]+)' has no")
LIBRARY = re.compile(r"(lib[\w+.-]+?\.so[\d.]*): cannot open shared object")
HEADER = re.compile(r"fatal error: ([\w/.+-]+\.h(?:pp)?): No such file")
PKGCONFIG = re.compile(r"Package '?([\w.+-]+)'?,? (?:was not found in the pkg-config search path|required by)|No package '([\w.+-]+)' found")

_tables = None


def first(match):
	return next(group for group in match.groups() if group)


def load():
	global _tables
	if _tables is not None:
		return _tables
	commands = {}
	for line in (DATA / "command_packages.tsv").read_text(encoding="utf-8").splitlines():
		parts = line.split("\t")
		if len(parts) == 2:
			commands[parts[0]] = parts[1]
	packages = set()
	for line in (DATA / "ubuntu_packages.txt").read_text(encoding="utf-8").splitlines():
		if line:
			packages.add(line.split("\t")[0])
	files = {"lib": {}, "pc": {}, "h": {}}
	index = DATA / "file_packages.tsv.gz"
	if index.exists():
		with gzip.open(index, "rt", encoding="utf-8") as handle:
			for line in handle:
				kind, key, package = line.rstrip("\n").split("\t")
				if kind == "lib" or kind == "pc":
					files[kind][key] = package
				elif kind == "h":
					files["h"].setdefault(key.rsplit("/", 1)[-1], []).append((key, package))
	_tables = (commands, packages, files)
	return _tables


def header_package(files, path):
	entries = files["h"].get(path.rsplit("/", 1)[-1], [])
	matching = [entry for entry in entries if entry[0] == path or entry[0].endswith("/" + path)]
	if not matching:
		return None
	matching.sort(key=lambda entry: (entry[0].count("/"), len(entry[1]), entry[1]))
	package = matching[0][1]
	return "python3-dev" if package.startswith("libpython3") else package


def facts_for(error):
	commands, packages, files = load()
	facts = []
	for match in COMMAND_NOT_FOUND.finditer(error):
		name = first(match)
		if name in commands:
			facts.append(f"command {name} is in package {commands[name]}")
		else:
			facts.append(f"no Ubuntu package has a command named {name}")
	for match in PACKAGE_NAMED.finditer(error):
		name = first(match)
		if name in packages:
			facts.append(f"package {name} exists in Ubuntu 24.04")
		elif name.lower() in packages:
			facts.append(f"package {name} is spelled {name.lower()}")
		else:
			facts.append(f"package {name} does not exist in Ubuntu 24.04")
	for match in LIBRARY.finditer(error):
		name = match.group(1)
		package = files["lib"].get(name)
		facts.append(f"library {name} is in package {package}" if package else f"no Ubuntu 24.04 package has {name}")
	for match in HEADER.finditer(error):
		package = header_package(files, match.group(1))
		if package:
			facts.append(f"header {match.group(1)} is in package {package}")
	for match in PKGCONFIG.finditer(error):
		name = first(match)
		package = files["pc"].get(name)
		if package:
			facts.append(f"pkg-config module {name} is in package {package}")
	unique = []
	for fact in facts:
		if fact not in unique:
			unique.append(fact)
	return unique[:MAX_FACTS]


def model_input(error, extra=None):
	facts = facts_for(error) + list(extra or [])
	text = "Error: " + " ".join(str(error).split())
	if facts:
		text += "\nFacts: " + "; ".join(facts[:MAX_FACTS + 2])
	return text
