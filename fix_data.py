import re
import zlib
from pathlib import Path

import pandas as pd

import bash_check
from fix_facts import model_input

ROOT = Path(__file__).parent
ERRORS = ROOT / "output" / "errors.csv"
HELDOUT = ROOT / "data" / "fix_heldout.txt"
OUTPUT = ROOT / "output" / "fix_pairs.csv"
MAX_COMMANDS = 3
MAX_LENGTH = 200
VALIDATION_SHARE = 5
TEST_SHARE = 5
PROMPT = re.compile(r"^\s*(?:\$|#|[\w.-]+@[\w.-]+:[^$#]*[$#])\s+")
NOT_A_FIX = re.compile(r"^(?:ls|cat|echo|cd|pwd|which|whereis|type|file|man|help|less|more|head|tail|uname|lsb_release|id|whoami|groups|df|du|free|ps|top|htop|history|clear|exit)\b(?!.*[|>])")


def clean_commands(text):
	commands = []
	for line in str(text).splitlines():
		line = PROMPT.sub("", line).strip()
		if not line or len(line) > MAX_LENGTH or line.startswith(("#", "//")):
			continue
		if bash_check.problem(line) is not None:
			continue
		if NOT_A_FIX.match(line):
			continue
		if line not in commands:
			commands.append(line)
		if len(commands) == MAX_COMMANDS:
			break
	return commands


def split_of(key):
	value = zlib.crc32(key.encode("utf-8")) % 100
	if value < VALIDATION_SHARE:
		return "validation"
	if value < VALIDATION_SHARE + TEST_SHARE:
		return "test"
	return "train"


def main():
	errors = pd.read_csv(ERRORS)
	heldout = set(HELDOUT.read_text(encoding="utf-8").split()) if HELDOUT.exists() else set()
	rows = []
	skipped_heldout = 0
	skipped_commands = 0
	for _, row in errors.iterrows():
		if not isinstance(row["fix_commands"], str) or not row.get("answer_trusted", True):
			continue
		key = str(row["source"]) + ":" + str(row["qid"])
		if key in heldout:
			skipped_heldout += 1
			continue
		commands = clean_commands(row["fix_commands"])
		if not commands:
			skipped_commands += 1
			continue
		rows.append({"key": key, "split": split_of(key), "source": str(row["source"]), "input": model_input(row["error"]), "target": "\n".join(commands)})
	table = pd.DataFrame(rows)
	table.to_csv(OUTPUT, index=False)
	print("Pairs:", len(table), dict(table["split"].value_counts()))
	print("Skipped: test posts", skipped_heldout, "- no usable command", skipped_commands)
	print("With facts:", int(table["input"].str.contains("\nFacts: ").sum()))
	print("Saved:", OUTPUT)


if __name__ == "__main__":
	main()
