import argparse
import json
import random
import time
from pathlib import Path

import pandas as pd

import qwen_model
from qwen_model import PROJECT

import fix_context
import staging
import train_bash_model as bash
import train_fix_model as fix

MODELS = PROJECT / "models"
DEFAULT_DIRS = {"bash": MODELS / "qwen_bash", "fix": MODELS / "qwen_fix"}
OUTPUTS = {"bash": PROJECT / "output" / "qwen_bash_scores_alfa.csv", "fix": PROJECT / "output" / "qwen_fix_scores.csv"}
CANDIDATES = 10
SHOWN = 3


def bash_data():
	bash.use_manual(True)
	training, validation, _ = bash.load_splits()
	return training.reset_index(drop=True), validation.reset_index(drop=True)


def bash_rows(table, chance):
	requests = list(table["request"])
	commands = list(table["command"])
	prompts = bash.inputs_for(requests, commands, chance)
	return list(zip(prompts, commands))


def fix_pairs():
	if not fix_context.OUTPUT.exists():
		raise SystemExit("Error: " + str(fix_context.OUTPUT) + " is missing; run qwen/fix_context.py first")
	table = pd.read_csv(fix_context.OUTPUT)
	return table[table["split"] == "train"], table[table["split"] == "validation"], table[table["split"] == "test"]


def fix_data():
	training, validation, _ = fix_pairs()
	return training.reset_index(drop=True), validation.reset_index(drop=True)


def fix_rows(table, chance):
	return list(zip(table["input"], table["target"]))


def train(arguments):
	plan = None
	own_validation = None
	if arguments.task == "bash":
		training, validation = bash_data()
		make_rows = bash_rows
		if arguments.stages:
			if "source" not in training.columns:
				raise SystemExit("Error: the data has no source column; run prepare_nl2bash.py again")
			spec = staging.BASH_STAGES if arguments.stages == "default" else arguments.stages
			plan = staging.stage_tables(training, staging.parse_stages(spec))
			own_validation = lambda name: validation[validation["source"] == name]
	else:
		training, validation = fix_data()
		make_rows = fix_rows
		if arguments.stages:
			if "source" not in training.columns:
				raise SystemExit("Error: qwen_fix_pairs.csv has no source column; run fix_data.py and qwen/fix_context.py again")
			spec = staging.FIX_STAGES if arguments.stages == "default" else arguments.stages
			combined = pd.concat([training, staging.man_pairs("train")], ignore_index=True)
			plan = staging.stage_tables(combined, staging.parse_stages(spec))
			own_validation = lambda name: staging.man_pairs("validation") if name == "man" else validation[validation["source"] == name]
	print("Task:", arguments.task, "- pairs: train", len(training), "/ validation", len(validation))
	qwen_model.train(arguments.task, training, validation, arguments, make_rows, plan, own_validation)


def score_bash(model, tokenizer, target, arguments):
	bash.use_manual(True)
	test = bash.load_alfa_test()
	if arguments.limit > 0:
		test = test.head(arguments.limit)
	requests = list(test["request"])
	rows = []
	started = time.time()
	for start in range(0, len(requests), arguments.batch_size):
		chunk = requests[start:start + arguments.batch_size]
		found = qwen_model.generate(model, tokenizer, target, bash.inputs_for(chunk), CANDIDATES, "bash")
		for k, candidates in enumerate(found):
			for rank, (command, value) in enumerate(candidates):
				command = bash.normalize(command.split("\n")[0])
				rows.append({"request": chunk[k], "rank": rank, "command": command, "score": value, "valid": bash.usable(command)})
		done = start + len(chunk)
		if done % 50 < arguments.batch_size:
			print(f"  {done}/{len(requests)} requests - {round(time.time() - started)}s", flush=True)
	pd.DataFrame(rows).to_csv(OUTPUTS["bash"], index=False)
	print("Saved:", OUTPUTS["bash"])


def score_fix(model, tokenizer, target, arguments):
	_, _, test = fix_pairs()
	if arguments.limit > 0:
		test = test.head(arguments.limit)
	texts = list(test["input"])
	answers = list(test["target"])
	rows = []
	exact = 0
	program = 0
	listed = 0
	started = time.time()
	for start in range(0, len(texts), arguments.batch_size):
		found = qwen_model.generate(model, tokenizer, target, texts[start:start + arguments.batch_size], 6, "fix")
		for k, candidates in enumerate(found):
			expected = [fix.same(line) for line in fix.lines_of(answers[start + k])]
			passing = [(text, value) for text, value in candidates if not fix.check(text)[0]]
			best = passing[0] if passing else (None, None)
			best_lines = [fix.same(line) for line in fix.lines_of(best[0])] if best[0] else []
			if best_lines and best_lines[0] == expected[0]:
				exact += 1
			if best_lines and fix.first_program(best_lines[0]) in {fix.first_program(line) for line in expected}:
				program += 1
			if any(line in expected for line in best_lines):
				listed += 1
			rows.append({"input": texts[start + k], "expected": answers[start + k], "predicted": best[0], "score": best[1], "passing": len(passing)})
		done = min(start + arguments.batch_size, len(texts))
		if done % 50 < arguments.batch_size:
			print(f"  {done}/{len(texts)} errors - {round(time.time() - started)}s", flush=True)
	pd.DataFrame(rows).to_csv(OUTPUTS["fix"], index=False)
	count = max(len(rows), 1)
	print("Test errors:", len(rows))
	print("First command exactly as in the answer:", round(exact / count * 100, 1), "%")
	print("Same program as the answer:", round(program / count * 100, 1), "%")
	print("At least one command from the answer:", round(listed / count * 100, 1), "%")
	print("Saved:", OUTPUTS["fix"])


def score(arguments):
	folder = Path(arguments.model_dir or DEFAULT_DIRS[arguments.task])
	model, tokenizer, target, _ = qwen_model.load_trained(folder)
	if arguments.task == "bash":
		score_bash(model, tokenizer, target, arguments)
	else:
		score_fix(model, tokenizer, target, arguments)


def translate(model, tokenizer, target, request, confident, possible):
	bash.use_manual(True)
	found = qwen_model.generate(model, tokenizer, target, bash.inputs_for([request]), CANDIDATES, "bash")[0]
	valid = []
	for command, value in found:
		command = bash.normalize(command.split("\n")[0])
		if bash.usable(command) and command not in [c for c, _ in valid]:
			valid.append((command, value))
	if not valid:
		return {"commands": [], "level": "none", "score": None}
	best = valid[0][1]
	level = "confident" if best >= confident else ("possible" if best >= possible else "none")
	return {"commands": [c for c, _ in valid[:SHOWN]], "level": level, "score": round(best, 4)}


def suggest_fixes(model, tokenizer, target, error):
	found = qwen_model.generate(model, tokenizer, target, [fix_context.fix_input(error)], 6, "fix")[0]
	results = []
	for candidate, value in found:
		problems, warnings = fix.check(candidate)
		results.append({"commands": fix.lines_of(candidate), "score": round(value, 4), "passed": not problems, "problems": problems, "warnings": warnings})
	return results


def predict(arguments):
	folder = Path(arguments.model_dir or DEFAULT_DIRS[arguments.task])
	model, tokenizer, target, _ = qwen_model.load_trained(folder)
	if arguments.task == "bash":
		result = translate(model, tokenizer, target, arguments.text, arguments.confident, arguments.possible)
		if arguments.json:
			print(json.dumps(result))
			return
		if result["level"] == "none":
			print("No confident translation.")
			return
		if result["level"] == "possible":
			print("Possible translation (low confidence):")
		for command in result["commands"]:
			print("$", command)
		return
	results = suggest_fixes(model, tokenizer, target, arguments.text)
	if arguments.json:
		print(json.dumps({"candidates": results}))
		return
	passed = [result for result in results if result["passed"]][:SHOWN]
	if not passed:
		print("No checked fix found.")
		return
	print("Possible fixes (from the model, not verified on this system):")
	for number, result in enumerate(passed, 1):
		print(f"{number}.")
		for command in result["commands"]:
			print("  " + command)
		for warning in result["warnings"]:
			print("  Warning: " + warning)


def main():
	parser = argparse.ArgumentParser(description="Qwen3.5-0.8B segment for the Bash translator and the error fixer")
	actions = parser.add_subparsers(dest="action", required=True)

	training = actions.add_parser("train")
	training.add_argument("task", choices=["bash", "fix"])
	training.add_argument("--model", default=qwen_model.BASE_MODEL)
	training.add_argument("--epochs", type=int, default=4)
	training.add_argument("--batch-size", type=int, default=4)
	training.add_argument("--accumulate", type=int, default=4)
	training.add_argument("--learning-rate", type=float, default=5e-5)
	training.add_argument("--patience", type=int, default=1)
	training.add_argument("--limit", type=int, default=0)
	training.add_argument("--save-dir", default=None)
	training.add_argument("--anchors", action=argparse.BooleanOptionalAction, default=True, help="mark the parts of the input with special tokens")
	training.add_argument("--stages", default="default", help="levels, for example man:1,tldr:1,nl2bash:2,nl2sh-alfa:2; empty for one mixed run")

	scoring = actions.add_parser("score")
	scoring.add_argument("task", choices=["bash", "fix"])
	scoring.add_argument("--model-dir", default=None)
	scoring.add_argument("--batch-size", type=int, default=2)
	scoring.add_argument("--limit", type=int, default=0)

	predicting = actions.add_parser("predict")
	predicting.add_argument("task", choices=["bash", "fix"])
	predicting.add_argument("text")
	predicting.add_argument("--model-dir", default=None)
	predicting.add_argument("--json", action="store_true")
	predicting.add_argument("--confident", type=float, default=-0.05)
	predicting.add_argument("--possible", type=float, default=-0.15)

	arguments = parser.parse_args()
	if arguments.action == "train":
		if arguments.save_dir is None:
			arguments.save_dir = str(DEFAULT_DIRS[arguments.task])
		train(arguments)
	elif arguments.action == "score":
		score(arguments)
	else:
		predict(arguments)


if __name__ == "__main__":
	main()
