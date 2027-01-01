import math
import re
import sys
from collections import Counter
from pathlib import Path

import pandas as pd

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parent
if str(PROJECT) not in sys.path:
	sys.path.insert(0, str(PROJECT))

import bash_check
from fix_facts import model_input

DATA = PROJECT / "data"
PAIRS = PROJECT / "output" / "fix_pairs.csv"
ERRORS = PROJECT / "output" / "errors.csv"
OUTPUT = PROJECT / "output" / "qwen_fix_pairs.csv"
POOL = PROJECT / "output" / "qwen_fix_pool.csv"

MIN_ANSWER_SCORE = 2
MIN_SIMILARITY = 0.5
ERROR_CHARACTERS = 600
SIMILAR_ERROR_CHARACTERS = 160
SIMILAR_FIX_CHARACTERS = 240

COMMAND_FILES = ["ubuntu_commands.txt", "common_commands.txt", "extra_commands.txt", "sbin_commands.txt"]
SHELL_WORDS = {"cd", "export", "source", "alias", "unset", "set", "echo", "printf", "read", "eval", "exec", "ulimit", "umask", ".", "for", "while", "if"}
GENERIC = set("""sudo apt apt-get aptitude install remove purge update upgrade dist-upgrade the and for with from into this that
usr lib lib64 bin sbin etc home share local opt var dev tmp run proc sys root file files true false echo yes all not none null
error errors failed fail such directory cannot found could unable package packages command http https www com org net deb
ubuntu main universe restricted multiverse amd64 i386 x86_64 linux gnu version sources list""".split())
PACKAGE_ERROR = re.compile(r"dpkg|apt|unmet|held broken|repositor|release file|pubkey|gpg|ppa|locate package|installation candidate|sub-process|depends:|/var/lib/dpkg|lock", re.IGNORECASE)
PACKAGE_ACTIONS = {"install", "remove", "purge", "reinstall", "build-dep", "source"}
PACKAGE_TOOLS = {"apt", "apt-get", "aptitude", "dpkg", "add-apt-repository", "apt-key", "apt-cache", "snap"}
SEARCH_WORD = re.compile(r"[a-z][a-z0-9_+.-]*")

_commands = None
_pool = None


def known_commands():
	global _commands
	if _commands is None:
		_commands = set(SHELL_WORDS)
		for name in COMMAND_FILES:
			path = DATA / name
			if path.exists():
				_commands |= {line.strip() for line in path.read_text(encoding="utf-8").splitlines() if line.strip()}
	return _commands


def key_words(text):
	words = set()
	for word in re.split(r"[\s/=:'\"(),;<>`\[\]{}|&*]+", str(text).lower()):
		word = word.strip(".-~$")
		if len(word) < 3 or word in GENERIC or word.startswith("-") or word.isdigit():
			continue
		words.add(word)
		stem = re.match(r"[a-z][a-z+-]*[a-z]", word)
		if stem:
			for part in [stem.group()] + stem.group().split("-"):
				if part.startswith("lib") and len(part) >= 6:
					part = part[3:]
				if len(part) >= 4 and part not in GENERIC:
					words.add(part)
	return words


def program_of(line):
	words = line.split()
	while words and (words[0] in bash_check.WRAPPERS or ("=" in words[0] and not words[0].startswith("-"))):
		words = words[1:]
	return words[0] if words else ""


def names_packages(line, name):
	words = [word for word in line.split() if not word.startswith("-")]
	if name not in words:
		return True
	rest = words[words.index(name) + 1:]
	if name in ("apt", "apt-get", "aptitude"):
		return len(rest) > 1 and rest[0] in PACKAGE_ACTIONS
	if name == "dpkg":
		return "--configure" not in line
	return True


def related_lines(error, target):
	error_words = key_words(error)
	package_error = bool(PACKAGE_ERROR.search(error))
	lowered = error.lower()
	kept = []
	related = 0
	for line in str(target).split("\n"):
		line = line.strip()
		program = program_of(line)
		name = program.rsplit("/", 1)[-1]
		if not line or not (name in known_commands() or program.startswith(("./", "/", "~"))):
			continue
		kept.append(line)
		shared = bool(key_words(line) & error_words)
		if name in PACKAGE_TOOLS:
			if shared or (package_error and not names_packages(line, name)):
				related += 1
			continue
		named = len(name) >= 2 and re.search(r"(?<![\w-])" + re.escape(name) + r"(?![\w-])", lowered)
		if shared or named:
			related += 1
	return kept, related


def error_of(text):
	text = re.sub(r"^Error: ", "", str(text))
	return re.split(r"\n(?:Facts|Similar): ", text)[0]


def search_words(text):
	return [word.strip(".-") for word in SEARCH_WORD.findall(str(text).lower()) if len(word.strip(".-")) >= 2]


class Similar:
	def __init__(self, errors, fixes):
		self.fixes = list(fixes)
		self.errors = list(errors)
		documents = [Counter(search_words(error)) for error in self.errors]
		counts = Counter()
		for document in documents:
			counts.update(document.keys())
		total = len(documents)
		self.weights = {word: math.log((1 + total) / (1 + count)) + 1 for word, count in counts.items()}
		self.index = {}
		for number, document in enumerate(documents):
			vector = self.vector(document)
			for word, value in vector.items():
				self.index.setdefault(word, []).append((number, value))

	def vector(self, document):
		vector = {word: (1 + math.log(count)) * self.weights[word] for word, count in document.items() if word in self.weights}
		length = math.sqrt(sum(value * value for value in vector.values())) or 1.0
		return {word: value / length for word, value in vector.items()}

	def best(self, error, skip=None):
		query = self.vector(Counter(search_words(error)))
		totals = Counter()
		for word, value in query.items():
			for number, other in self.index.get(word, []):
				totals[number] += value * other
		for number, value in totals.most_common(3):
			if number != skip:
				return number, value
		return None, 0.0


def similar_block(pool, error, skip=None):
	number, value = pool.best(error, skip)
	if number is None or value < MIN_SIMILARITY:
		return ""
	other = " ".join(pool.errors[number].split())[:SIMILAR_ERROR_CHARACTERS]
	fix = " ; ".join(line for line in str(pool.fixes[number]).split("\n") if line.strip())[:SIMILAR_FIX_CHARACTERS]
	return "\nSimilar: " + other + " => " + fix


def build_input(error, pool, skip=None):
	short = " ".join(str(error).split())[:ERROR_CHARACTERS]
	return model_input(short) + similar_block(pool, error, skip)


def load_pool():
	global _pool
	if _pool is None:
		table = pd.read_csv(POOL)
		_pool = Similar(table["error"].astype(str), table["target"].astype(str))
	return _pool


def fix_input(error):
	return build_input(error, load_pool())


def main():
	pairs = pd.read_csv(PAIRS)
	votes = pd.read_csv(ERRORS, usecols=["qid", "source", "answer_score", "accepted"])
	votes["key"] = votes["source"].astype(str) + ":" + votes["qid"].astype(str)
	pairs = pairs.merge(votes[["key", "answer_score", "accepted"]].drop_duplicates("key"), on="key", how="left")
	pairs["error"] = pairs["input"].apply(error_of)
	rows = []
	dropped = Counter()
	for _, row in pairs.iterrows():
		if row["split"] == "test":
			rows.append(dict(row))
			continue
		if not (bool(row["accepted"]) or (row["answer_score"] or 0) >= MIN_ANSWER_SCORE):
			dropped["few votes"] += 1
			continue
		kept, related = related_lines(row["error"], row["target"])
		if related == 0 or related * 3 < len(kept) * 2:
			dropped["fix not related to the error"] += 1
			continue
		row = dict(row)
		row["target"] = "\n".join(kept)
		rows.append(row)
	table = pd.DataFrame(rows).reset_index(drop=True)
	training = table[table["split"] == "train"].reset_index(drop=True)
	training[["key", "error", "target"]].to_csv(POOL, index=False)
	pool = Similar(training["error"], training["target"])
	positions = {key: number for number, key in enumerate(training["key"])}
	table["input"] = [build_input(error, pool, positions.get(key)) for error, key in zip(table["error"], table["key"])]
	table[["key", "split", "source", "input", "target"]].to_csv(OUTPUT, index=False)
	print("Pairs:", len(table), dict(table["split"].value_counts()))
	print("Dropped:", dict(dropped))
	print("With a similar fix:", int(table["input"].str.contains("\nSimilar: ").sum()))
	print("Saved:", OUTPUT, "and", POOL)


if __name__ == "__main__":
	main()
