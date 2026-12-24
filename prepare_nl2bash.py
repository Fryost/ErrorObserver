import sys
import zlib
from pathlib import Path
from urllib.request import urlopen

import pandas as pd

SOURCE = "https://raw.githubusercontent.com/TellinaTool/nl2bash/master/data/bash/"
EXTRA = "westenfelder/NL2SH-ALFA"
OUTPUT = Path(__file__).parent / "output"
TEST_SHARE = 10


def download(name):
	with urlopen(SOURCE + name) as response:
		return response.read().decode("utf-8").splitlines()


def split_for(command):
	if zlib.crc32(command.encode("utf-8")) % 100 < TEST_SHARE:
		return "test"
	return "train"


def same_request(text):
	return " ".join(str(text).lower().split()).rstrip(".")


def same_command(text):
	return " ".join(str(text).split())


def load_nl2bash():
	requests = download("all.nl")
	commands = download("all.cm")
	print("Downloaded NL2Bash:", len(requests), "requests,", len(commands), "commands")

	rows = []
	skipped = 0
	for i in range(min(len(requests), len(commands))):
		request = requests[i].strip()
		command = commands[i].strip()
		if request == "" or command == "":
			continue
		if not command.isascii():
			skipped += 1
			continue
		rows.append({"request": request, "command": command, "split": split_for(command), "source": "nl2bash"})
	print("Skipped (non-ASCII):", skipped)
	return pd.DataFrame(rows)


def load_extra(test):
	from huggingface_hub import hf_hub_download, list_repo_files

	names = [name for name in list_repo_files(EXTRA, repo_type="dataset") if "train" in name.lower() and name.endswith((".csv", ".parquet"))]
	if len(names) == 0:
		raise SystemExit("Error: no training file found in " + EXTRA)
	path = hf_hub_download(EXTRA, names[0], repo_type="dataset")
	table = pd.read_parquet(path) if path.endswith(".parquet") else pd.read_csv(path)
	print("Downloaded NL2SH-ALFA:", len(table), "pairs")

	test_requests = set(test["request"].map(same_request))
	test_commands = set(test["command"].map(same_command))

	rows = []
	overlap = 0
	skipped = 0
	for request, command in zip(table["nl"], table["bash"]):
		request = str(request).strip()
		command = str(command).strip()
		if request == "" or command == "" or request == "nan" or command == "nan":
			continue
		if not command.isascii():
			skipped += 1
			continue
		if same_request(request) in test_requests or same_command(command) in test_commands:
			overlap += 1
			continue
		rows.append({"request": request, "command": command, "split": "train", "source": "nl2sh-alfa"})
	print("Skipped (non-ASCII):", skipped)
	print("Removed (overlap with test set):", overlap)
	return pd.DataFrame(rows)


def clean_training(pairs):
	from bash_check import problem

	is_bad = pairs.apply(lambda row: row["split"] == "train" and problem(row["command"]) is not None, axis=1)
	removed = pairs[is_bad]
	for source, count in removed["source"].value_counts().items():
		print("Removed (invalid or non-Ubuntu command, " + source + "):", count)
	return pairs[~is_bad]


def main():
	pairs = load_nl2bash()
	if len(sys.argv) > 1 and sys.argv[1] == "extra":
		test = pairs[pairs["split"] == "test"]
		pairs = pd.concat([pairs, load_extra(test)], ignore_index=True)

	pairs = pairs.drop_duplicates(subset=["request", "command"])
	pairs = clean_training(pairs)
	OUTPUT.mkdir(exist_ok=True)
	pairs.to_csv(OUTPUT / "nl2bash.csv", index=False)
	counts = pairs["split"].value_counts()
	print("Saved:", len(pairs), "pairs (train " + str(counts.get("train", 0)) + ", test " + str(counts.get("test", 0)) + ")")


if __name__ == "__main__":
	main()