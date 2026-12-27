import sys
import zlib
from pathlib import Path
from urllib.request import urlopen

import pandas as pd

SOURCE = "https://raw.githubusercontent.com/TellinaTool/nl2bash/master/data/bash/"
EXTRA = "westenfelder/NL2SH-ALFA"
# Usage: python prepare_nl2bash.py [extra] [tldr]
#   extra: add the NL2SH-ALFA training pairs
#   tldr:  add the tldr pages (common and Linux), split by command into train and test
#   man:   add training pairs made from the man pages of common commands (see man_pairs.py)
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


def load_alfa_test():
	# The NL2SH-ALFA test pairs, so that no added training pair repeats one of them.
	try:
		from huggingface_hub import hf_hub_download, list_repo_files

		names = [name for name in list_repo_files(EXTRA, repo_type="dataset") if "test" in name.lower() and name.endswith((".csv", ".parquet"))]
		path = hf_hub_download(EXTRA, names[0], repo_type="dataset")
	except Exception as error:
		print("Warning: NL2SH-ALFA test set not available (" + str(error) + "); overlap with it is not removed")
		return set(), set()
	table = pd.read_parquet(path) if path.endswith(".parquet") else pd.read_csv(path)
	requests = set(table["nl"].map(same_request))
	commands = set(table["bash"].map(same_command)) | set(table["bash2"].map(same_command))
	return requests, commands


def load_tldr(test, alfa_requests, alfa_commands):
	from bash_check import problem
	from tldr_pages import load_pages

	table = pd.DataFrame(load_pages())
	print("Downloaded tldr pages:", len(table), "pairs")
	test_requests = set(test["request"].map(same_request)) | alfa_requests
	test_commands = set(test["command"].map(same_command)) | alfa_commands
	is_overlap = (table["split"] == "train") & (table["request"].map(same_request).isin(test_requests) | table["command"].map(same_command).isin(test_commands))
	print("Removed (overlap with test sets):", int(is_overlap.sum()))
	table = table[~is_overlap]
	# The tldr test pairs are checked here; training pairs are checked with the others in clean_training.
	is_bad_test = (table["split"] == "test") & table["command"].map(lambda command: problem(command) is not None)
	print("Removed (invalid or non-Ubuntu command, tldr test):", int(is_bad_test.sum()))
	return table[~is_bad_test]


def clean_training(pairs):
	from bash_check import problem, save_extra_commands

	# Programs outside Ubuntu's archive are accepted only from NL2Bash and NL2SH-ALFA: tldr has pages
	# for many tools that are not in Ubuntu, and they must not pass because they have 3+ examples.
	trusted = pairs[(pairs["split"] == "train") & (~pairs["source"].isin(["tldr", "man"]))]
	added = save_extra_commands(trusted["command"])
	print("Programs outside Ubuntu's archive accepted (used in 3+ training pairs):", added)
	is_bad = pairs.apply(lambda row: row["split"] == "train" and problem(row["command"]) is not None, axis=1)
	removed = pairs[is_bad]
	for source, count in removed["source"].value_counts().items():
		print("Removed (invalid or non-Ubuntu command, " + source + "):", count)
	return pairs[~is_bad]


def main():
	pairs = load_nl2bash()
	test = pairs[pairs["split"] == "test"]
	if "extra" in sys.argv[1:]:
		pairs = pd.concat([pairs, load_extra(test)], ignore_index=True)
	if "tldr" in sys.argv[1:]:
		alfa_requests, alfa_commands = load_alfa_test()
		pairs = pd.concat([pairs, load_tldr(test, alfa_requests, alfa_commands)], ignore_index=True)

	pairs = pairs.drop_duplicates(subset=["request", "command"])
	pairs = clean_training(pairs)
	if "man" in sys.argv[1:]:
		from bash_check import problem
		from man_pairs import build

		training = pairs[pairs["split"] == "train"]
		real = training[~training["source"].isin(["tldr", "man"])]
		made = pd.DataFrame(build(list(training["command"]), list(real["command"]), problem))
		print("Man page pairs added:", len(made), "from", made["command"].str.split().str[0].nunique(), "programs")
		pairs = pd.concat([pairs, made], ignore_index=True).drop_duplicates(subset=["request", "command"])
	OUTPUT.mkdir(exist_ok=True)
	pairs.to_csv(OUTPUT / "nl2bash.csv", index=False)
	print("Saved:", len(pairs), "pairs")
	print(pairs.groupby(["source", "split"]).size().to_string())


if __name__ == "__main__":
	main()
