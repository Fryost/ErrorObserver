import sys
from pathlib import Path

import pandas as pd

import bash_check
from answer_check import find_stray_answers
from load_data import clean_error, rough_category

OUTPUT = Path(__file__).parent / "output"


def clean_commands(text):
	if not isinstance(text, str):
		return ""
	kept = []
	for line in text.splitlines():
		if bash_check.problem(line) is None:
			kept.append(line)
	return "\n".join(kept)


def main():
	raw = OUTPUT / "errors_raw.csv"
	if not raw.exists():
		(OUTPUT / "errors.csv").replace(raw)
		print("Kept the uncleaned data as", raw)
	posts = pd.read_csv(raw)
	test_urls = set(pd.read_csv(OUTPUT / "test.csv")["url"])
	print("Posts before cleaning:", len(posts))

	posts["error"] = posts["error"].map(clean_error)
	posts = posts[posts["error"] != ""].copy()
	posts["fix_commands"] = posts["fix_commands"].map(clean_commands)
	posts["category"] = posts["error"].map(rough_category)
	print("Posts after cleaning:", len(posts))

	posts = posts.reset_index(drop=True)
	stray = find_stray_answers(posts)
	posts.loc[stray, "fix"] = ""
	posts.loc[stray, "fix_commands"] = ""
	posts["answer_trusted"] = ~stray
	print("Answers removed (belong to another question):", int(stray.sum()))
	print("Posts with fix commands:", int((posts["fix_commands"] != "").sum()))

	errors = posts.drop_duplicates(subset="error")
	test = errors[errors["url"].isin(test_urls)]
	train = errors[~errors["url"].isin(test_urls)]

	posts.to_csv(OUTPUT / "errors.csv", index=False)
	train.to_csv(OUTPUT / "train.csv", index=False)
	test.to_csv(OUTPUT / "test.csv", index=False)
	print("Train:", len(train), "Test:", len(test))


if __name__ == "__main__":
	sys.exit(main())
