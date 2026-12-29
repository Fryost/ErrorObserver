import argparse
import json
import math
import random
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

import pandas as pd
import torch
from transformers import AutoModelForSeq2SeqLM, AutoTokenizer, get_linear_schedule_with_warmup

import bash_check
from fix_facts import model_input

ROOT = Path(__file__).parent
PAIRS = ROOT / "output" / "fix_pairs.csv"
SAVED = ROOT / "models" / "fix_model_770m"
SCORES = ROOT / "output" / "fix_scores.csv"
MAX_INPUT = 256
MAX_TARGET = 128
CANDIDATES = 8
SHOWN = 3

BLOCK = [
	(r"\brm\s+(-[\w-]*\s+)*-\w*[rR]\w*\s+(-[\w-]+\s+)*(/|/\*|~|\$HOME)(\s|$)", "deletes the whole system or home folder"),
	(r"\bmkfs(\.\w+)?\b", "formats a disk"),
	(r"\bdd\b.*\bof=/dev/", "overwrites a disk"),
	(r">\s*/dev/(sd|nvme|hd|vd)", "overwrites a disk"),
	(r"\bchmod\s+(-[\w-]+\s+)*-\w*R\w*\s+777\s+/(\s|$)", "makes every file writable by everyone"),
	(r"\b(curl|wget)\b.*\|\s*(sudo\s+)?(ba|z)?sh\b", "runs a script from the internet unchecked"),
]
WARN = [
	(r"\brm\b", "deletes files"),
	(r"\b(apt|apt-get|dpkg)\b.*\s(remove|purge|autoremove)\b", "uninstalls software"),
	(r"\b(shutdown|reboot|poweroff)\b", "restarts or turns off the computer"),
	(r"\bchmod\s+(-\w+\s+)*777\b", "makes files writable by everyone"),
	(r"--force|--allow-unauthenticated|-o\s+Dpkg::Options", "forces apt or dpkg"),
]
APT_INSTALL = re.compile(r"^(?:sudo\s+)?apt(?:-get)?\s+(?:-\S+\s+)*install\s+((?:-\S+\s+)*[\w.+:=-]+(?:\s+[\w.+:=-]+)*)\s*$")

_flag_check = None


def device():
	return torch.device("cuda") if torch.cuda.is_available() else torch.device("cpu")


def load_pairs():
	table = pd.read_csv(PAIRS)
	return table[table["split"] == "train"], table[table["split"] == "validation"], table[table["split"] == "test"]


def encode(tokenizer, rows, target):
	inputs = tokenizer([text for text, _ in rows], max_length=MAX_INPUT, truncation=True, padding=True, return_tensors="pt")
	labels = tokenizer([answer for _, answer in rows], max_length=MAX_TARGET, truncation=True, padding=True, return_tensors="pt")["input_ids"]
	labels[labels == tokenizer.pad_token_id] = -100
	return inputs["input_ids"].to(target), inputs["attention_mask"].to(target), labels.to(target)


def batches(table, size, shuffle):
	rows = list(zip(table["input"], table["target"]))
	if shuffle:
		random.shuffle(rows)
	for start in range(0, len(rows), size):
		yield rows[start:start + size]


def report(seen, total, loss, started, target):
	rate = seen / max(time.time() - started, 1e-6)
	left = (total - seen) / max(rate, 1e-6)
	line = f"  {seen}/{total} pairs - loss {round(loss, 4)} - {round(rate, 1)} pairs/s - about {int(left // 3600)}h {int(left % 3600 // 60)}m left in this epoch"
	if target.type == "cuda":
		line += " - GPU memory " + str(round(torch.cuda.max_memory_reserved() / 2**30, 1)) + " GB"
	print(line, flush=True)


def validation_loss(model, tokenizer, table, size, target):
	model.eval()
	total = 0.0
	count = 0
	with torch.no_grad():
		for rows in batches(table, size, False):
			ids, mask, labels = encode(tokenizer, rows, target)
			with torch.autocast(device_type=target.type, dtype=torch.bfloat16, enabled=target.type == "cuda"):
				loss = model(input_ids=ids, attention_mask=mask, labels=labels).loss
			total += loss.item() * len(rows)
			count += len(rows)
	model.train()
	return total / max(count, 1)


def train(arguments):
	random.seed(42)
	torch.manual_seed(42)
	target = device()
	print("Device:", target)
	if target.type == "cuda":
		print("GPU:", torch.cuda.get_device_name(0), "-", round(torch.cuda.get_device_properties(0).total_memory / 2**30, 1), "GB")
	training, validation, _ = load_pairs()
	print("Pairs: train", len(training), "/ validation", len(validation))

	tokenizer = AutoTokenizer.from_pretrained(arguments.model)
	model = AutoModelForSeq2SeqLM.from_pretrained(arguments.model)
	if not arguments.full_precision:
		model = model.to(torch.bfloat16)
	model = model.to(target)
	model.config.use_cache = False
	model.gradient_checkpointing_enable()
	from transformers.optimization import Adafactor

	optimizer = Adafactor(model.parameters(), lr=arguments.learning_rate, scale_parameter=False, relative_step=False, warmup_init=False, weight_decay=0.0)
	total = len(training) if arguments.limit <= 0 else min(arguments.limit, len(training))
	steps = max(1, math.ceil(total / (arguments.batch_size * arguments.accumulate)) * arguments.epochs)
	schedule = get_linear_schedule_with_warmup(optimizer, int(steps * 0.05), steps)
	saved = Path(arguments.save_dir)

	best = float("inf")
	waited = 0
	model.train()
	for epoch in range(1, arguments.epochs + 1):
		running = 0.0
		seen = 0
		step = 0
		started = time.time()
		for rows in batches(training, arguments.batch_size, True):
			ids, mask, labels = encode(tokenizer, rows, target)
			with torch.autocast(device_type=target.type, dtype=torch.bfloat16, enabled=target.type == "cuda"):
				loss = model(input_ids=ids, attention_mask=mask, labels=labels).loss
			(loss / arguments.accumulate).backward()
			step += 1
			if step % arguments.accumulate == 0:
				torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
				optimizer.step()
				schedule.step()
				optimizer.zero_grad()
			running += loss.item() * len(rows)
			seen += len(rows)
			if step % 100 == 0:
				report(seen, total, running / seen, started, target)
			if arguments.limit > 0 and seen >= arguments.limit:
				break
		current = validation_loss(model, tokenizer, validation, arguments.batch_size, target)
		print("Epoch", epoch, "- train loss", round(running / max(seen, 1), 4), "- validation loss", round(current, 4), flush=True)
		if current < best:
			best = current
			waited = 0
			saved.mkdir(parents=True, exist_ok=True)
			model.save_pretrained(saved)
			tokenizer.save_pretrained(saved)
			(saved / "fix_model.json").write_text(json.dumps({"base": arguments.model, "validation_loss": current, "epoch": epoch}), encoding="utf-8")
			print("Saved:", saved, flush=True)
		else:
			waited += 1
			if waited >= arguments.patience:
				print("Stopped early: no improvement for", arguments.patience, "epochs")
				break


def load_trained(folder):
	target = device()
	tokenizer = AutoTokenizer.from_pretrained(folder)
	model = AutoModelForSeq2SeqLM.from_pretrained(folder)
	model = model.to(torch.bfloat16 if target.type == "cuda" else torch.float32).to(target)
	model.eval()
	return model, tokenizer, target


def generate(model, tokenizer, target, texts, count):
	inputs = tokenizer(texts, max_length=MAX_INPUT, truncation=True, padding=True, return_tensors="pt").to(target)
	with torch.no_grad():
		outputs = model.generate(**inputs, max_length=MAX_TARGET, num_beams=count, num_return_sequences=count, output_scores=True, return_dict_in_generate=True)
	decoded = tokenizer.batch_decode(outputs.sequences, skip_special_tokens=True)
	scores = outputs.sequences_scores.float().cpu().tolist()
	return [list(zip(decoded[i * count:(i + 1) * count], scores[i * count:(i + 1) * count])) for i in range(len(texts))]


def lines_of(candidate):
	return [line.strip() for line in str(candidate).split("\n") if line.strip()]


def flag_check():
	global _flag_check
	if _flag_check is None:
		_flag_check = False
		try:
			from manual import MANUAL_FILE, FlagCheck, Manual

			if MANUAL_FILE.exists():
				_flag_check = FlagCheck(Manual())
		except Exception:
			_flag_check = False
	return _flag_check


def apt_dry_run(command):
	match = APT_INSTALL.match(command)
	if not match or sys.platform != "linux" or shutil.which("apt-get") is None:
		return None
	packages = [word for word in match.group(1).split() if not word.startswith("-")]
	try:
		result = subprocess.run(["apt-get", "-s", "-q", "install", "--"] + packages, capture_output=True, text=True, timeout=20, env={"LC_ALL": "C", "PATH": "/usr/bin:/bin"})
	except Exception:
		return None
	return result.returncode == 0


def check(candidate):
	problems = []
	warnings = []
	for command in lines_of(candidate):
		found = bash_check.problem(command)
		if found is not None:
			problems.append(command + ": " + found)
			continue
		for pattern, reason in BLOCK:
			if re.search(pattern, command):
				problems.append(command + ": " + reason)
		checker = flag_check()
		if checker:
			for issue in checker.problems(command):
				problems.append(command + ": " + str(issue))
		installs = apt_dry_run(command)
		if installs is False:
			problems.append(command + ": apt cannot install this here")
		for pattern, reason in WARN:
			if re.search(pattern, command):
				warnings.append(command + ": " + reason)
	return problems, warnings


def same(command):
	return " ".join(str(command).split())


def first_program(command):
	words = same(command).split()
	while words and (words[0] in bash_check.WRAPPERS or "=" in words[0]):
		words = words[1:]
	return words[0] if words else ""


def score(arguments):
	model, tokenizer, target = load_trained(arguments.model_dir)
	_, _, test = load_pairs()
	if arguments.limit > 0:
		test = test.head(arguments.limit)
	rows = []
	exact = 0
	program = 0
	listed = 0
	started = time.time()
	texts = list(test["input"])
	answers = list(test["target"])
	for start in range(0, len(texts), arguments.batch_size):
		found = generate(model, tokenizer, target, texts[start:start + arguments.batch_size], CANDIDATES)
		for k, candidates in enumerate(found):
			expected = [same(line) for line in lines_of(answers[start + k])]
			passing = [(text, value) for text, value in candidates if not check(text)[0]]
			best = passing[0] if passing else (None, None)
			best_lines = [same(line) for line in lines_of(best[0])] if best[0] else []
			if best_lines and best_lines[0] == expected[0]:
				exact += 1
			if best_lines and first_program(best_lines[0]) in {first_program(line) for line in expected}:
				program += 1
			if any(line in expected for line in best_lines):
				listed += 1
			rows.append({"input": texts[start + k], "expected": answers[start + k], "predicted": best[0], "score": best[1], "passing": len(passing)})
		done = min(start + arguments.batch_size, len(texts))
		if done % 50 < arguments.batch_size:
			print(f"  {done}/{len(texts)} errors - {round(time.time() - started)}s", flush=True)
	pd.DataFrame(rows).to_csv(SCORES, index=False)
	count = max(len(rows), 1)
	print("Test errors:", len(rows))
	print("First command exactly as in the answer:", round(exact / count * 100, 1), "%")
	print("Same program as the answer:", round(program / count * 100, 1), "%")
	print("At least one command from the answer:", round(listed / count * 100, 1), "%")
	print("Saved:", SCORES)


def read_error(arguments):
	if arguments.error:
		return arguments.error
	if arguments.file:
		return Path(arguments.file).read_text(encoding="utf-8", errors="replace")
	return sys.stdin.read()


def predict(arguments):
	error = read_error(arguments)
	model, tokenizer, target = load_trained(arguments.model_dir)
	text = model_input(error)
	candidates = generate(model, tokenizer, target, [text], CANDIDATES)[0]
	results = []
	for candidate, value in candidates:
		problems, warnings = check(candidate)
		results.append({"commands": lines_of(candidate), "score": round(value, 4), "passed": not problems, "problems": problems, "warnings": warnings})
	if arguments.json:
		print(json.dumps({"input": text, "candidates": results}))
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
	parser = argparse.ArgumentParser()
	actions = parser.add_subparsers(dest="action", required=True)

	training = actions.add_parser("train")
	training.add_argument("--model", default="Salesforce/codet5p-770m")
	training.add_argument("--epochs", type=int, default=6)
	training.add_argument("--batch-size", type=int, default=4)
	training.add_argument("--accumulate", type=int, default=4)
	training.add_argument("--learning-rate", type=float, default=2e-4)
	training.add_argument("--patience", type=int, default=2)
	training.add_argument("--limit", type=int, default=0)
	training.add_argument("--save-dir", default=str(SAVED))
	training.add_argument("--full-precision", action="store_true")

	scoring = actions.add_parser("score")
	scoring.add_argument("--model-dir", default=str(SAVED))
	scoring.add_argument("--batch-size", type=int, default=2)
	scoring.add_argument("--limit", type=int, default=0)

	predicting = actions.add_parser("predict")
	predicting.add_argument("error", nargs="?")
	predicting.add_argument("--file")
	predicting.add_argument("--json", action="store_true")
	predicting.add_argument("--model-dir", default=str(SAVED))

	arguments = parser.parse_args()
	if arguments.action == "train":
		train(arguments)
	elif arguments.action == "score":
		score(arguments)
	else:
		predict(arguments)


if __name__ == "__main__":
	main()
