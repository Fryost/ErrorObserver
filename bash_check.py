import re
from pathlib import Path

import bashlex

COMMANDS_FILE = Path(__file__).parent / "data" / "ubuntu_commands.txt"
EXTRA_FILE = Path(__file__).parent / "data" / "extra_commands.txt"
OTHER_DISTROS = {"pacman", "yum", "dnf", "zypper", "emerge", "eselect", "equery", "apk", "brew", "port", "pkg", "pkg_add", "rpm", "portage", "xbps-install", "pbcopy", "pbpaste", "md5", "launchctl", "diskutil", "osascript", "sw_vers", "softwareupdate", "dscl"}
MINIMUM_USES = 3
SCRIPT_FILE = re.compile(r"\.(sh|bash|py|rb|pl|js|php|exe|bat|txt)$", re.IGNORECASE)
PLACEHOLDER = re.compile(r"^(cmd\d*|command\d+|foo\d*|bar|baz|qux|some_?command\w*|some_?program\w*|your_?\w+|my_?(script|command|program|prog|app)\w*|prog\d*|program\d*|process\d*|script\d*|xxx|todo)$", re.IGNORECASE)
WRAPPERS = {"sudo", "xargs", "nohup", "time", "env", "nice", "ionice", "watch", "exec", "command", "builtin", "stdbuf", "timeout", "strace", "unbuffer"}
TAKES_VALUE = {"-n", "-u", "-g", "-I", "-i", "-P", "-L", "-s", "-d", "-E", "-a", "-c", "-k", "-s"}
FIND_RUNS = {"-exec", "-execdir", "-ok", "-okdir"}

_known = None


def known_commands():
	global _known
	if _known is None:
		_known = set(COMMANDS_FILE.read_text(encoding="utf-8").split())
		if EXTRA_FILE.exists():
			_known |= set(EXTRA_FILE.read_text(encoding="utf-8").split())
	return _known


def save_extra_commands(commands):
	global _known
	base = set(COMMANDS_FILE.read_text(encoding="utf-8").split())
	counts = {}
	for command in commands:
		try:
			programs = set(programs_in(command))
		except Exception:
			continue
		for program in programs:
			counts[program] = counts.get(program, 0) + 1
	extra = []
	for program, count in counts.items():
		looks_like_name = program[:1].isalpha() and all(c.isalnum() or c in "._+-" for c in program) and not SCRIPT_FILE.search(program)
		if count >= MINIMUM_USES and looks_like_name and program not in OTHER_DISTROS and not PLACEHOLDER.match(program) and program not in base:
			extra.append(program)
	EXTRA_FILE.parent.mkdir(exist_ok=True)
	EXTRA_FILE.write_text("\n".join(sorted(extra)) + "\n", encoding="utf-8")
	_known = None
	return len(extra)


def words_of(node):
	words = []
	for part in getattr(node, "parts", []):
		if part.kind == "word":
			words.append(part.word)
	return words


def command_nodes(node, found):
	if node.kind == "command":
		found.append(node)
	for name in ["parts", "list"]:
		for child in getattr(node, name, []) or []:
			command_nodes(child, found)
	for name in ["command", "node"]:
		child = getattr(node, name, None)
		if child is not None and hasattr(child, "kind"):
			command_nodes(child, found)


def after_wrapper(words, start):
	i = start
	while i < len(words) and words[i].startswith("-"):
		i += 2 if words[i] in TAKES_VALUE else 1
	while i < len(words) and "=" in words[i] and not words[i].startswith("="):
		i += 1
	return i


def programs_in(command):
	text = command.strip()
	while text.startswith("time "):
		text = text[5:].strip()
	trees = bashlex.parse(text)
	nodes = []
	for tree in trees:
		command_nodes(tree, nodes)

	programs = []
	for node in nodes:
		words = words_of(node)
		i = 0
		while i < len(words) and "=" in words[i] and not words[i].startswith("="):
			i += 1
		while i < len(words):
			program = words[i]
			programs.append(program)
			if program in WRAPPERS:
				i = after_wrapper(words, i + 1)
				if program == "timeout" and i < len(words):
					i += 1
				continue
			break
		if len(words) > 0 and words[0] == "find":
			for k in range(len(words) - 1):
				if words[k] in FIND_RUNS:
					programs.append(words[k + 1])
	return programs


def is_known(program):
	if program in OTHER_DISTROS or PLACEHOLDER.match(program):
		return False
	if program.startswith(("$", "./", "~/", "{")) or "$(" in program or "`" in program:
		return True
	name = program.rsplit("/", 1)[-1] if program.startswith("/") else program
	return name in known_commands()


def problem(command):
	try:
		programs = programs_in(command)
	except Exception:
		return "does not parse as Bash"
	for program in programs:
		if not is_known(program):
			return "unknown program: " + program
	return None