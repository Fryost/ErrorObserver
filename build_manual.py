import gzip
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

# Builds data/manual.jsonl.gz: the man pages of the commands the translator may use, split into
# paragraphs (one option or one idea each). Runs on Ubuntu with man-db installed.
# Usage: python3 build_manual.py <folder with man1/ man6/ man8/> [output]
SECTIONS = ["1", "8", "6"]
SKIPPED = {"SEE ALSO", "AUTHOR", "AUTHORS", "COPYRIGHT", "REPORTING BUGS", "BUGS", "HISTORY", "COLOPHON", "AVAILABILITY", "LICENSE", "COPYING", "ACKNOWLEDGEMENTS", "ACKNOWLEDGMENTS", "TRANSLATION", "CONFORMING TO", "STANDARDS"}
MAX_PARAGRAPHS = 250
MAX_LENGTH = 400
HEADER = re.compile(r"^[A-Z][A-Z0-9 ,/()-]*$")
# Commands whose page is installed under another name on Ubuntu.
ALIASES = {"awk": ["mawk", "gawk"], "which": ["which.debianutils"], "rename": ["file-rename"], "python": ["python3"], "php": ["php8.3"], "wine": ["wine-stable"]}
# Shell builtins have no page of their own; their documentation is in bash(1).
BUILTINS = ["alias", "bg", "bind", "builtin", "caller", "cd", "command", "compgen", "complete", "declare", "dirs", "disown", "enable", "eval", "exec", "exit", "export", "fc", "fg", "getopts", "hash", "help", "history", "jobs", "let", "local", "mapfile", "popd", "pushd", "read", "readarray", "readonly", "return", "set", "shift", "shopt", "source", "suspend", "times", "trap", "type", "typeset", "ulimit", "umask", "unalias", "unset", "wait"]


def render(path, root):
	environment = dict(os.environ, MANWIDTH="1000", GROFF_NO_SGR="1", LC_ALL="C.UTF-8")
	try:
		shown = subprocess.run(["man", "-l", str(path)], cwd=root, env=environment, capture_output=True, timeout=30).stdout
		plain = subprocess.run(["col", "-bx"], input=shown, capture_output=True, timeout=30).stdout
	except subprocess.TimeoutExpired:
		return ""
	return plain.decode("utf-8", "replace")


def indent_of(line):
	return len(line) - len(line.lstrip(" "))


def blocks_of(lines):
	blocks = []
	current = []
	for line in lines:
		if line.strip() == "":
			if len(current) > 0:
				blocks.append(current)
				current = []
		else:
			current.append(line)
	if len(current) > 0:
		blocks.append(current)
	return blocks


def paragraphs_of(text):
	summary = ""
	paragraphs = []
	section = ""
	lines = text.splitlines()[1:]
	body = []
	for line in lines + [""]:
		if line != "" and not line.startswith(" ") and HEADER.match(line.strip()):
			paragraphs.extend(section_paragraphs(section, body))
			if section == "NAME":
				summary = " ".join(" ".join(body).split())
			section = line.strip()
			body = []
		else:
			body.append(line)
	paragraphs.extend(section_paragraphs(section, body))
	return summary, paragraphs


def section_paragraphs(section, body):
	if section in SKIPPED or section in ["NAME", ""]:
		return []
	found = []
	entry = None
	entry_indent = 0
	for block in blocks_of(body):
		if len(block) > 1 and indent_of(block[0]) < 6 and indent_of(block[1]) >= 6:
			block = block[1:]
		indent = indent_of(block[0])
		if len(block) == 1 and indent < 6:
			if entry is not None:
				found.append(entry)
			entry = None
			continue
		text = " ".join(" ".join(line.strip() for line in block).split())
		if entry is not None and indent > entry_indent:
			entry += " " + text
			continue
		if entry is not None:
			found.append(entry)
		entry = text
		entry_indent = indent
	if entry is not None:
		found.append(entry)
	return [(section, paragraph) for paragraph in found if len(paragraph) >= 3]


def shorten(paragraph):
	if len(paragraph) > MAX_LENGTH:
		return paragraph[:MAX_LENGTH].rsplit(" ", 1)[0] + " ..."
	return paragraph


def chunks(text):
	# Splits a long builtin description into pieces of about MAX_LENGTH characters.
	pieces = []
	words = text.split()
	current = []
	for word in words:
		if len(" ".join(current + [word])) > MAX_LENGTH and len(current) > 0:
			pieces.append(" ".join(current))
			current = []
		current.append(word)
	if len(current) > 0:
		pieces.append(" ".join(current))
	return pieces


def builtin_pages(paragraphs):
	pages = []
	builtin_section = [paragraph for section, paragraph in paragraphs if section == "SHELL BUILTIN COMMANDS"]
	for name in BUILTINS:
		for paragraph in builtin_section:
			starts = paragraph.startswith(name + " ") or paragraph == name
			if name == "source" and paragraph.startswith(". filename"):
				starts = True
			if starts:
				pages.append({"name": name, "section": "1", "summary": name + " - bash builtin command", "paragraphs": chunks(paragraph)[:MAX_PARAGRAPHS]})
				break
	return pages


def pages_in(root):
	pages = {}
	for section in SECTIONS:
		folder = Path(root) / ("man" + section)
		if not folder.is_dir():
			continue
		for path in sorted(folder.iterdir()):
			name = path.name
			if name.endswith(".gz"):
				name = name[:-3]
			match = re.match(r"^(.+)\." + section + r"[a-z]*$", name)
			if match is None or not path.exists():
				continue
			command = match.group(1)
			if command not in pages:
				pages[command] = (section, path)
	return pages


def build(root, output):
	pages = pages_in(root)
	print("Man pages found:", len(pages))

	extra = []

	def one(item):
		command, (section, path) = item
		summary, paragraphs = paragraphs_of(render(path, root))
		if command == "bash":
			extra.extend(builtin_pages(paragraphs))
		if len(paragraphs) == 0:
			return None
		return {"name": command, "section": section, "summary": summary, "paragraphs": [shorten(paragraph) for _, paragraph in paragraphs][:MAX_PARAGRAPHS]}

	with ThreadPoolExecutor(max_workers=os.cpu_count() or 2) as pool:
		results = [entry for entry in pool.map(one, sorted(pages.items())) if entry is not None]
	names = {entry["name"]: entry for entry in results}
	for entry in extra:
		if entry["name"] not in names:
			results.append(entry)
			names[entry["name"]] = entry
	for name, sources in ALIASES.items():
		source = next((names[other] for other in sources if other in names), None)
		if name not in names and source is not None:
			results.append(dict(source, name=name))
	print("Builtins added:", len(extra))
	with gzip.open(output, "wt", encoding="utf-8") as file:
		for entry in results:
			file.write(json.dumps(entry) + "\n")
	print("Saved:", output, "(" + str(len(results)) + " commands)")


if __name__ == "__main__":
	if len(sys.argv) < 2:
		raise SystemExit("Usage: python3 build_manual.py <man folder> [output]")
	target = sys.argv[2] if len(sys.argv) > 2 else str(Path(__file__).parent / "data" / "manual.jsonl.gz")
	build(sys.argv[1], target)
