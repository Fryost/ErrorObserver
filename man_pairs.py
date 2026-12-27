import gzip
import json
import random
import re
from pathlib import Path

# Training pairs made from man pages: each option entry ("-h, --human-readable print sizes in human
# readable format") becomes a request ("print sizes in human readable format using du") and a command
# ("du -h folder"). The arguments come from the command's simplest training example. Only common
# commands that people actually use are included, and options that need a value are skipped.
ROOT = Path(__file__).parent
MANUAL_FILE = ROOT / "data" / "manual.jsonl.gz"
COMMON_FILE = ROOT / "data" / "common_commands.txt"
MIN_USES = 3
PER_COMMAND = 15
TOTAL = 20000
OPTION = re.compile(r"^-{1,2}[A-Za-z0-9][\w-]*$")
VALUE = re.compile(r"(=|\[=|<|^[A-Z][A-Z_]*$)")
SKIPPED = re.compile(r"^(\S+\s+){0,4}(help|usage|version)\b|^(same as|equivalent to|alias for|like -|this option)|deprecated|obsolete|ignored|compatibility|debug|alias of|selinux|security context|^\[", re.IGNORECASE)
# Programs whose commands need a script or a subcommand: a flag alone does not make a useful example.
STRUCTURED = {"git", "sed", "awk", "xargs", "find", "perl", "python", "python3", "bash", "sh", "su", "sudo", "env", "apt", "apt-get", "dpkg", "systemctl", "ip", "man"}
TEMPLATES = ["{description} using {program}", "use {program} to {description}", "{program}: {description}", "{description} with {program}"]


def split_option(paragraph):
	# Returns (flags, description), or None if the entry is not a plain option without a value.
	words = paragraph.split()
	flags = []
	position = 0
	while position < len(words):
		word = words[position].rstrip(",")
		if OPTION.match(word):
			flags.append(word)
			position += 1
			continue
		if len(flags) > 0 and VALUE.search(words[position]):
			return None
		if word in ["or", ",", "|"]:
			position += 1
			continue
		break
	if len(flags) == 0 or any(VALUE.search(flag) for flag in flags) or "=" in paragraph[:60]:
		return None
	rest = words[position:]
	# "-i interval Wait interval seconds": a lowercase value name followed by a capitalised description.
	if len(rest) >= 2 and (rest[0].endswith(",") or (rest[0][:1].islower() and rest[1][:1].isupper())):
		return None
	return flags, " ".join(rest)


def first_sentence(text):
	text = re.split(r"(?<=[a-z0-9)])\.\s|;\s|\s\(", text + " ")[0].strip().rstrip(".")
	return text


def base_commands(pairs):
	# For each program, the shortest training command it starts, with its own flags removed.
	found = {}
	for command in pairs:
		words = str(command).split()
		if len(words) == 0 or any(mark in command for mark in "|;&`$<>"):
			continue
		program = words[0]
		arguments = [word for word in words[1:] if not word.startswith("-")]
		if len(arguments) > 3 or any(mark in " ".join(arguments) for mark in "'\"{}()*"):
			continue
		candidate = " ".join(arguments)
		if program not in found or len(candidate) < len(found[program]):
			found[program] = candidate
	return found


def build(training_commands, usage_commands, problem):
	# training_commands: commands of all training pairs (for arguments);
	# usage_commands: commands from real data (NL2Bash, NL2SH-ALFA), to count how often programs are used.
	common = set(COMMON_FILE.read_text(encoding="utf-8").split())
	counts = {}
	for command in usage_commands:
		for word in re.split(r"[|;&]", str(command)):
			parts = word.split()
			if len(parts) > 0:
				counts[parts[0]] = counts.get(parts[0], 0) + 1
	bases = base_commands(training_commands)
	used_flags = {}
	for command in training_commands:
		parts = str(command).split()
		if len(parts) > 0:
			used_flags.setdefault(parts[0], set()).update(word for word in parts[1:] if word.startswith("-"))
	chance = random.Random(11)
	rows = []
	with gzip.open(MANUAL_FILE, "rt", encoding="utf-8") as file:
		for line in file:
			entry = json.loads(line)
			program = entry["name"]
			if program not in common or program in STRUCTURED or counts.get(program, 0) < MIN_USES or program not in bases:
				continue
			options = []
			for paragraph in entry["paragraphs"]:
				found = split_option(paragraph)
				if found is None:
					continue
				flags, description = found
				description = first_sentence(description)
				if len(description.split()) < 3 or SKIPPED.search(description):
					continue
				short = [flag for flag in flags if not flag.startswith("--")]
				flag = short[0] if len(short) > 0 else flags[0]
				seen = any(item in used_flags.get(program, set()) for item in flags)
				options.append((0 if seen else 1, flag, description))
			options.sort(key=lambda item: item[0])
			for _, flag, description in options[:PER_COMMAND]:
				command = " ".join(part for part in [program, flag, bases[program]] if part != "")
				if problem(command) is not None:
					continue
				request = chance.choice(TEMPLATES).format(description=description[0].lower() + description[1:], program=program)
				rows.append({"request": request, "command": command, "split": "train", "source": "man"})
	chance.shuffle(rows)
	return rows[:TOTAL]
