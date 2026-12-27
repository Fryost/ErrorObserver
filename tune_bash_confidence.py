import sys
from pathlib import Path

import numpy as np
import pandas as pd

from bash_check import programs_in

OUTPUT = Path(__file__).parent / "output"
SCORES = OUTPUT / "bash_scores_alfa.csv"
JUDGED = OUTPUT / "bash_judged_alfa.csv"
TARGET = 0.8
REPEATS = 200
SCORE_STEPS = np.round(np.arange(-0.60, 0.001, 0.01), 2)


def first_program(command):
	try:
		programs = programs_in(command)
	except Exception:
		return ""
	if len(programs) == 0:
		return ""
	if programs[0] == "sudo" and len(programs) > 1:
		return programs[1]
	return programs[0]


def features():
	scores = pd.read_csv(SCORES)
	judged = pd.read_csv(JUDGED)
	rows = []
	for request, group in scores.groupby("request", sort=False):
		valid = group[group["valid"]].sort_values("rank")
		if len(valid) == 0:
			continue
		best = valid.iloc[0]
		program = first_program(best["command"])
		agreement = sum(1 for command in valid["command"] if first_program(command) == program) / len(valid)
		rows.append({"request": request, "command": best["command"], "score": best["score"], "agreement": agreement})
	table = pd.DataFrame(rows).merge(judged, on="request")
	same = table["command"].str.split().str.join(" ") == table["predicted"].astype(str).str.split().str.join(" ")
	print("Judged requests:", len(judged), "- matched with scores:", len(table), "- same first command:", int(same.sum()))
	table = table[same].copy()
	table["works"] = (table["verdict"] == "works").astype(float)
	return table


def best_rule(table):
	best = None
	for score in SCORE_STEPS:
		chosen = table[table["score"] >= score]
		if len(chosen) < 10:
			continue
		rate = chosen["works"].mean()
		coverage = len(chosen) / len(table)
		if rate >= TARGET and (best is None or coverage > best[1]):
			best = (score, coverage, rate)
	return best


def main():
	table = features()
	print("Works rate when always answering:", str(round(table["works"].mean() * 100, 1)) + "%")
	print()
	print("Score at least   Answered        Works")
	for score in [-0.04, -0.06, -0.08, -0.10, -0.15, -0.20, -0.30]:
		chosen = table[table["score"] >= score]
		print("  " + str(score).ljust(14), (str(len(chosen)) + " (" + str(round(len(chosen) * 100 / len(table), 1)) + "%)").ljust(15), str(round(chosen["works"].mean() * 100, 1)) + "%")

	generator = np.random.default_rng(0)
	coverages = []
	rates = []
	answered = 0
	correct = 0
	for _ in range(REPEATS):
		order = generator.permutation(len(table))
		half = len(table) // 2
		tuning = table.iloc[order[:half]]
		testing = table.iloc[order[half:]]
		rule = best_rule(tuning)
		if rule is None:
			continue
		chosen = testing[testing["score"] >= rule[0]]
		coverages.append(len(chosen) / len(testing))
		if len(chosen) > 0:
			rates.append(chosen["works"].mean())
			answered += len(chosen)
			correct += chosen["works"].sum()
	print()
	print("Choosing the cut-off on one half and testing on the other (" + str(len(coverages)) + " random halves):")
	print("  Coverage:", str(round(np.mean(coverages) * 100, 1)) + "%", "(middle 90%:", str(round(np.percentile(coverages, 5) * 100, 1)) + "-" + str(round(np.percentile(coverages, 95) * 100, 1)) + "%)")
	print("  Works when answering:", str(round(correct / answered * 100, 1)) + "%", "(middle 90%:", str(round(np.percentile(rates, 5) * 100, 1)) + "-" + str(round(np.percentile(rates, 95) * 100, 1)) + "%)")


if __name__ == "__main__":
	sys.exit(main())
