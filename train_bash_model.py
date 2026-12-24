import argparse
import json
import math
import random
import zlib
from pathlib import Path

import pandas as pd
import torch
from transformers import AutoModelForSeq2SeqLM, AutoTokenizer, get_linear_schedule_with_warmup

from bash_check import problem

ROOT = Path(__file__).parent
DATA = ROOT / "output" / "nl2bash.csv"
SAVED = ROOT / "models" / "bash_model"
PREDICTIONS = ROOT / "output" / "bash_predictions.csv"
ALFA = "westenfelder/NL2SH-ALFA"
PREFIX = "Bash: "
MAX_REQUEST = 96
MAX_COMMAND = 128
VALIDATION_SHARE = 5
CANDIDATES = 10


def device():
	if torch.cuda.is_available():
		return torch.device("cuda")
	return torch.device("cpu")


def normalize(command):
	return " ".join(str(command).split())


def programs_of(command):
	programs = []
	for part in str(command).replace("&", "|").replace(";", "|").split("|"):
		words = part.split()
		if len(words) > 0:
			programs.append(words[0])
	return programs


def load_splits():
	pairs = pd.read_csv(DATA)
	train = pairs[pairs["split"] == "train"]
	test = pairs[pairs["split"] == "test"]
	is_validation = train["command"].apply(lambda command: zlib.crc32(("v" + command).encode("utf-8")) % 100 < VALIDATION_SHARE)
	return train[~is_validation], train[is_validation], test


def batches(table, size, shuffle):
	rows = list(zip(table["request"], table["command"]))
	if shuffle:
		random.shuffle(rows)
	for start in range(0, len(rows), size):
		yield rows[start:start + size]


def encode(tokenizer, rows, target):
	requests = [PREFIX + request for request, _ in rows]
	inputs = tokenizer(requests, max_length=MAX_REQUEST, truncation=True, padding=True, return_tensors="pt")
	labels = tokenizer([command for _, command in rows], max_length=MAX_COMMAND, truncation=True, padding=True, return_tensors="pt")["input_ids"]
	labels[labels == tokenizer.pad_token_id] = -100
	return inputs["input_ids"].to(target), inputs["attention_mask"].to(target), labels.to(target)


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
	return total / count


def train(arguments):
	random.seed(42)
	torch.manual_seed(42)
	target = device()
	print("Device:", target)

	training, validation, _ = load_splits()
	print("Pairs: train", len(training), "/ validation", len(validation))

	tokenizer = AutoTokenizer.from_pretrained(arguments.model)
	model = AutoModelForSeq2SeqLM.from_pretrained(arguments.model).to(target)
	optimizer = torch.optim.AdamW(model.parameters(), lr=arguments.learning_rate, weight_decay=0.01)
	steps = math.ceil(len(training) / arguments.batch_size) * arguments.epochs
	schedule = get_linear_schedule_with_warmup(optimizer, int(steps * 0.05), steps)

	best = float("inf")
	waited = 0
	model.train()
	for epoch in range(1, arguments.epochs + 1):
		running = 0.0
		seen = 0
		for rows in batches(training, arguments.batch_size, True):
			ids, mask, labels = encode(tokenizer, rows, target)
			with torch.autocast(device_type=target.type, dtype=torch.bfloat16, enabled=target.type == "cuda"):
				loss = model(input_ids=ids, attention_mask=mask, labels=labels).loss
			loss.backward()
			torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
			optimizer.step()
			schedule.step()
			optimizer.zero_grad()
			running += loss.item() * len(rows)
			seen += len(rows)

		current = validation_loss(model, tokenizer, validation, arguments.batch_size, target)
		print("Epoch", epoch, "- train loss", round(running / seen, 4), "- validation loss", round(current, 4))
		if current < best:
			best = current
			waited = 0
			SAVED.mkdir(parents=True, exist_ok=True)
			model.save_pretrained(SAVED)
			tokenizer.save_pretrained(SAVED)
			print("Saved:", SAVED)
		else:
			waited += 1
			if waited >= arguments.patience:
				print("Stopped early: no improvement for", arguments.patience, "epochs")
				break


def generate(model, tokenizer, requests, target, beams, count):
	inputs = tokenizer([PREFIX + request for request in requests], max_length=MAX_REQUEST, truncation=True, padding=True, return_tensors="pt").to(target)
	with torch.no_grad():
		outputs = model.generate(**inputs, max_length=MAX_COMMAND, num_beams=beams, num_return_sequences=count)
	texts = tokenizer.batch_decode(outputs, skip_special_tokens=True)
	return [texts[i * count:(i + 1) * count] for i in range(len(requests))]


def valid_first(candidates):
	valid = [command for command in candidates if problem(command) is None]
	rejected = len(candidates) - len(valid)
	return valid + [command for command in candidates if command not in valid], len(valid), rejected


def load_trained(folder=SAVED):
	target = device()
	tokenizer = AutoTokenizer.from_pretrained(folder)
	model = AutoModelForSeq2SeqLM.from_pretrained(folder).to(target)
	model.eval()
	return model, tokenizer, target


def same_request(text):
	return " ".join(str(text).lower().split()).rstrip(".")


def load_alfa_test():
	from huggingface_hub import hf_hub_download, list_repo_files

	names = [name for name in list_repo_files(ALFA, repo_type="dataset") if "test" in name.lower() and name.endswith((".csv", ".parquet"))]
	if len(names) == 0:
		raise SystemExit("Error: no test file found in " + ALFA)
	path = hf_hub_download(ALFA, names[0], repo_type="dataset")
	print("Test file:", names[0])
	if path.endswith(".parquet"):
		table = pd.read_parquet(path)
	else:
		table = pd.read_csv(path)
	training, validation, _ = load_splits()
	seen = pd.concat([training, validation])
	seen_requests = set(seen["request"].map(same_request))
	seen_commands = set(seen["command"].map(normalize))

	rows = []
	overlap = 0
	known_answers = 0
	for request, first, second in zip(table["nl"], table["bash"], table["bash2"]):
		answers = [normalize(first), normalize(second)]
		if same_request(request) in seen_requests:
			overlap += 1
			continue
		if answers[0] in seen_commands or answers[1] in seen_commands:
			known_answers += 1
		rows.append({"request": str(request), "answers": answers})
	print("NL2SH-ALFA test:", len(table), "pairs,", overlap, "removed (same request in the training data)")
	print("Kept with an answer that also appears in the training data:", known_answers)
	return pd.DataFrame(rows)


def evaluate(arguments):
	model, tokenizer, target = load_trained(Path(arguments.model_dir))
	if arguments.test == "alfa":
		test = load_alfa_test()
		requests = list(test["request"])
		expected = list(test["answers"])
		output = ROOT / "output" / "bash_predictions_alfa.csv"
	else:
		_, _, test = load_splits()
		requests = list(test["request"])
		expected = [[normalize(command)] for command in test["command"]]
		output = PREDICTIONS

	rows = []
	exact_first = 0
	exact_top_three = 0
	same_programs = 0
	rejected_first = 0
	for start in range(0, len(requests), arguments.batch_size):
		if arguments.no_filter:
			found = generate(model, tokenizer, requests[start:start + arguments.batch_size], target, 4, 3)
		else:
			found = generate(model, tokenizer, requests[start:start + arguments.batch_size], target, CANDIDATES, CANDIDATES)
		for k in range(len(found)):
			answers = expected[start + k]
			candidates = found[k]
			if not arguments.no_filter:
				ordered, valid_count, _ = valid_first(candidates)
				if problem(candidates[0]) is not None and valid_count > 0:
					rejected_first += 1
				candidates = ordered[:3]
			candidates = [normalize(command) for command in candidates]
			if candidates[0] in answers:
				exact_first += 1
			if any(candidate in answers for candidate in candidates):
				exact_top_three += 1
			if any(programs_of(candidates[0]) == programs_of(answer) for answer in answers):
				same_programs += 1
			rows.append({"request": requests[start + k], "expected": " || ".join(answers), "predicted": candidates[0]})

	total = len(requests)
	print("English-to-Bash evaluation (" + str(total) + " held-out requests, model " + arguments.model_dir + "):")
	print("  Exact match, rank 1:  ", str(round(exact_first * 100 / total, 1)) + "%")
	print("  Exact match, top 3:   ", str(round(exact_top_three * 100 / total, 1)) + "%")
	print("  Same programs, rank 1:", str(round(same_programs * 100 / total, 1)) + "%")
	if not arguments.no_filter:
		print("  Invalid first choice replaced:", rejected_first)
	pd.DataFrame(rows).to_csv(output, index=False)
	print("Saved:", output)


def predict(arguments):
	model, tokenizer, target = load_trained()
	candidates = generate(model, tokenizer, [arguments.request], target, CANDIDATES, CANDIDATES)[0]
	_, valid_count, _ = valid_first(candidates)
	commands = valid_first(candidates)[0][:min(3, valid_count)]
	if arguments.json:
		print(json.dumps(commands))
		return
	for command in commands:
		print("$", command)


def main():
	parser = argparse.ArgumentParser()
	actions = parser.add_subparsers(dest="action", required=True)

	training = actions.add_parser("train")
	training.add_argument("--model", default="Salesforce/codet5-base")
	training.add_argument("--epochs", type=int, default=10)
	training.add_argument("--batch-size", type=int, default=16)
	training.add_argument("--learning-rate", type=float, default=5e-5)
	training.add_argument("--patience", type=int, default=2)

	evaluating = actions.add_parser("evaluate")
	evaluating.add_argument("--batch-size", type=int, default=8)
	evaluating.add_argument("--no-filter", action="store_true")
	evaluating.add_argument("--test", choices=["nl2bash", "alfa"], default="nl2bash")
	evaluating.add_argument("--model-dir", default=str(SAVED))

	predicting = actions.add_parser("predict")
	predicting.add_argument("request")
	predicting.add_argument("--json", action="store_true")

	arguments = parser.parse_args()
	if arguments.action == "train":
		train(arguments)
	elif arguments.action == "evaluate":
		evaluate(arguments)
	else:
		predict(arguments)


if __name__ == "__main__":
	main()