import zlib
from pathlib import Path
from urllib.request import urlopen

import pandas as pd

SOURCE = "https://raw.githubusercontent.com/TellinaTool/nl2bash/master/data/bash/"
OUTPUT = Path(__file__).parent / "output"
TEST_SHARE = 10


def download(name):
	with urlopen(SOURCE + name) as response:
		return response.read().decode("utf-8").splitlines()


def split_for(command):
	if zlib.crc32(command.encode("utf-8")) % 100 < TEST_SHARE:
		return "test"
	return "train"


def main():
	requests = download("all.nl")
	commands = download("all.cm")
	print("Downloaded:", len(requests), "requests,", len(commands), "commands")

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
		rows.append({"request": request, "command": command, "split": split_for(command)})

	print("Skipped (non-ASCII):", skipped)
	pairs = pd.DataFrame(rows).drop_duplicates(subset=["request", "command"])
	OUTPUT.mkdir(exist_ok=True)
	pairs.to_csv(OUTPUT / "nl2bash.csv", index=False)
	counts = pairs["split"].value_counts()
	print("Saved:", len(pairs), "pairs (train " + str(counts.get("train", 0)) + ", test " + str(counts.get("test", 0)) + ")")


if __name__ == "__main__":
	main()