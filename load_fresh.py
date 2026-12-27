import sys
from pathlib import Path

import pandas as pd
from huggingface_hub import list_repo_files

import load_data

REPO = "HuggingFaceH4/stack-exchange-preferences"
SITES = ["serverfault.com", "raspberrypi.stackexchange.com"]
OUTPUT = Path(__file__).parent / "output"


def main():
	files = list_repo_files(REPO, repo_type="dataset")
	known = set(pd.read_csv(OUTPUT / "errors.csv")["error"])
	parts = []
	for site in SITES:
		count = len([name for name in files if name.startswith("data/" + site + "/")])
		if count == 0:
			print("Not in dataset:", site)
			continue
		load_data.SOURCES[site] = (site, count)
		parts.append(load_data.load(site, count))
	fresh = pd.concat(parts, ignore_index=True)
	fresh = fresh[~fresh["error"].isin(known)].drop_duplicates(subset="error")
	fresh.to_csv(OUTPUT / "fresh.csv", index=False)
	print("Fresh errors saved:", len(fresh))


if __name__ == "__main__":
	sys.exit(main())
