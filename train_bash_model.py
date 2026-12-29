import argparse
import json
import math
import random
import re
import sys
import time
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
SETTINGS = "translator.json"
PREFIX = "Bash: "
MAX_REQUEST = 96
MAX_INPUT = 512
MAX_COMMAND = 128
VALIDATION_SHARE = 5
CANDIDATES = 10
SHOWN = 3
CONFIDENT_SCORE = -0.05
POSSIBLE_SCORE = -0.15


_manual = None
_uses_manual = False
COMMON_FILE = ROOT / "data" / "common_commands.txt"
COMMON_USES = 5
COMMON_EXTRA = {"nmcli", "htop", "nano", "zip", "unzip", "curl", "tree"}
RETRIEVAL_USES = 3
COMMAND_NAME = re.compile(r"^[a-z0-9][\w.+-]*$")
_common = {}
_all_commands = False


def common_commands(for_retrieval=False):
	if for_retrieval not in _common:
		from manual import main_programs

		found = set()
		if COMMON_FILE.exists():
			found = set(COMMON_FILE.read_text(encoding="utf-8").split())
		training, validation, _ = load_splits()
		seen = pd.concat([training, validation])
		sources = ["nl2bash", "nl2sh-alfa"] if for_retrieval else ["nl2bash"]
		if "source" in seen.columns:
			seen = seen[seen["source"].isin(sources)]
		counts = {}
		for command in seen["command"]:
			for program in main_programs(command):
				counts[program] = counts.get(program, 0) + 1
		if for_retrieval:
			found |= {program for program, count in counts.items() if count >= RETRIEVAL_USES}
		else:
			found |= {program for program, count in counts.items() if count >= COMMON_USES and COMMAND_NAME.match(program)}
			found |= COMMON_EXTRA
		_common[for_retrieval] = found
	return _common[for_retrieval]


_flag_check = None


def usable(command):
	global _flag_check
	if problem(command) is not None:
		return False
	if _manual is not None:
		if _flag_check is None:
			from manual import FlagCheck

			_flag_check = FlagCheck(_manual)
		if len(_flag_check.problems(command)) > 0:
			return False
	if _all_commands:
		return True
	from manual import main_programs

	common = common_commands()
	return all(program in common for program in main_programs(command))


def use_manual(enabled):
	global _uses_manual, _manual
	_uses_manual = enabled
	if enabled and _manual is None:
		from manual import Manual

		training, validation, _ = load_splits()
		seen = pd.concat([training, validation])
		_manual = Manual(list(zip(seen["request"], seen["command"])), common=None if _all_commands else common_commands(for_retrieval=True))
		print("Manual:", len(_manual.pages), "commands", file=sys.stderr)


def inputs_for(requests, commands=None, chance=None):
	texts = []
	for i in range(len(requests)):
		text = PREFIX + str(requests[i])
		if _uses_manual:
			context = _manual.context(str(requests[i]), None if commands is None else str(commands[i]), chance)
			if context != "":
				text += "\n" + context
		texts.append(text)
	return texts


def input_length():
	return MAX_INPUT if _uses_manual else MAX_REQUEST


_shown = [0]


def show_done(done, total, started):
	if done == 0:
		_shown[0] = 0
		return
	if done // 50 <= _shown[0]:
		return
	_shown[0] = done // 50
	elapsed = time.time() - started
	left = int((total - done) * elapsed / done)
	print("  " + str(done) + "/" + str(total) + " requests - about " + str(left // 60) + "m left", file=sys.stderr, flush=True)


def report_progress(seen, total, loss, started, target):
	elapsed = time.time() - started
	speed = seen / max(elapsed, 1e-6)
	left = int((total - seen) / max(speed, 1e-6))
	line = "  " + str(seen) + "/" + str(total) + " pairs - loss " + str(round(loss, 4)) + " - " + str(round(speed, 1)) + " pairs/s - about " + str(left // 3600) + "h " + str(left % 3600 // 60) + "m left in this epoch"
	if target.type == "cuda":
		line += " - GPU memory " + str(round(torch.cuda.max_memory_reserved() / 2**30, 1)) + " GB"
	print(line, flush=True)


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


def encode(tokenizer, rows, target, chance=None):
	requests = inputs_for([request for request, _ in rows], [command for _, command in rows], chance)
	inputs = tokenizer(requests, max_length=input_length(), truncation=True, padding=True, return_tensors="pt")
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
	use_manual(not arguments.no_manual)
	chance = random.Random(7)

	tokenizer = AutoTokenizer.from_pretrained(arguments.model)
	model = AutoModelForSeq2SeqLM.from_pretrained(arguments.model)
	if arguments.bf16_weights:
		model = model.to(torch.bfloat16)
	model = model.to(target)
	if arguments.gradient_checkpointing:
		model.config.use_cache = False
		model.gradient_checkpointing_enable()
	if arguments.optimizer == "adafactor":
		from transformers.optimization import Adafactor

		optimizer = Adafactor(model.parameters(), lr=arguments.learning_rate, scale_parameter=False, relative_step=False, warmup_init=False, weight_decay=0.0)
	else:
		optimizer = torch.optim.AdamW(model.parameters(), lr=arguments.learning_rate, weight_decay=0.01)
	saved = Path(arguments.save_dir)
	steps = math.ceil(len(training) / (arguments.batch_size * arguments.accumulate)) * arguments.epochs
	schedule = get_linear_schedule_with_warmup(optimizer, int(steps * 0.05), steps)

	best = float("inf")
	waited = 0
	model.train()
	for epoch in range(1, arguments.epochs + 1):
		running = 0.0
		seen = 0
		step = 0
		started = time.time()
		for rows in batches(training, arguments.batch_size, True):
			ids, mask, labels = encode(tokenizer, rows, target, chance)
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
				report_progress(seen, len(training) if arguments.limit <= 0 else min(arguments.limit, len(training)), running / seen, started, target)
			if arguments.limit > 0 and seen >= arguments.limit:
				break

		current = validation_loss(model, tokenizer, validation, arguments.batch_size, target)
		print("Epoch", epoch, "- train loss", round(running / seen, 4), "- validation loss", round(current, 4))
		if current < best:
			best = current
			waited = 0
			saved.mkdir(parents=True, exist_ok=True)
			model.save_pretrained(saved)
			tokenizer.save_pretrained(saved)
			(saved / SETTINGS).write_text(json.dumps({"base": arguments.model, "manual": _uses_manual}), encoding="utf-8")
			print("Saved:", saved)
		else:
			waited += 1
			if waited >= arguments.patience:
				print("Stopped early: no improvement for", arguments.patience, "epochs")
				break


def generate(model, tokenizer, requests, target, beams, count):
	inputs = tokenizer(inputs_for(requests), max_length=input_length(), truncation=True, padding=True, return_tensors="pt").to(target)
	with torch.no_grad():
		outputs = model.generate(**inputs, max_length=MAX_COMMAND, num_beams=beams, num_return_sequences=count)
	texts = tokenizer.batch_decode(outputs, skip_special_tokens=True)
	return [texts[i * count:(i + 1) * count] for i in range(len(requests))]


def generate_scored(model, tokenizer, requests, target, count):
	inputs = tokenizer(inputs_for(requests), max_length=input_length(), truncation=True, padding=True, return_tensors="pt").to(target)
	with torch.no_grad():
		outputs = model.generate(**inputs, max_length=MAX_COMMAND, num_beams=count, num_return_sequences=count, output_scores=True, return_dict_in_generate=True)
	texts = tokenizer.batch_decode(outputs.sequences, skip_special_tokens=True)
	scores = outputs.sequences_scores.float().cpu().tolist()
	found = []
	for i in range(len(requests)):
		found.append(list(zip(texts[i * count:(i + 1) * count], scores[i * count:(i + 1) * count])))
	return found


def score(arguments):
	model, tokenizer, target = load_trained(Path(arguments.model_dir))
	test = load_alfa_test()
	requests = list(test["request"])
	rows = []
	started = time.time()
	for start in range(0, len(requests), arguments.batch_size):
		show_done(start, len(requests), started)
		found = generate_scored(model, tokenizer, requests[start:start + arguments.batch_size], target, CANDIDATES)
		for k in range(len(found)):
			for rank, (command, value) in enumerate(found[k]):
				rows.append({"request": requests[start + k], "rank": rank, "command": normalize(command), "score": value, "valid": usable(command)})
	output = ROOT / "output" / "bash_scores_alfa.csv"
	pd.DataFrame(rows).to_csv(output, index=False)
	print("Saved:", output)


def valid_first(candidates):
	valid = [command for command in candidates if usable(command)]
	rejected = len(candidates) - len(valid)
	return valid + [command for command in candidates if command not in valid], len(valid), rejected


def load_trained(folder=SAVED):
	target = device()
	tokenizer = AutoTokenizer.from_pretrained(folder)
	model = AutoModelForSeq2SeqLM.from_pretrained(folder).to(target)
	model.eval()
	settings = Path(folder) / SETTINGS
	use_manual(settings.exists() and json.loads(settings.read_text(encoding="utf-8")).get("manual", False))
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
		if "source" in test.columns:
			test = test[test["source"] == arguments.test]
		requests = list(test["request"])
		expected = [[normalize(command)] for command in test["command"]]
		output = PREDICTIONS if arguments.test == "nl2bash" else ROOT / "output" / ("bash_predictions_" + arguments.test + ".csv")
	if arguments.limit > 0:
		requests = requests[:arguments.limit]
		expected = expected[:arguments.limit]

	rows = []
	exact_first = 0
	exact_top_three = 0
	same_programs = 0
	rejected_first = 0
	started = time.time()
	for start in range(0, len(requests), arguments.batch_size):
		show_done(start, len(requests), started)
		if arguments.no_filter:
			found = generate(model, tokenizer, requests[start:start + arguments.batch_size], target, 4, 3)
		else:
			found = generate(model, tokenizer, requests[start:start + arguments.batch_size], target, CANDIDATES, CANDIDATES)
		for k in range(len(found)):
			answers = expected[start + k]
			candidates = found[k]
			if not arguments.no_filter:
				ordered, valid_count, _ = valid_first(candidates)
				if not usable(candidates[0]) and valid_count > 0:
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
		print("  Invalid or uncommon first choice replaced:", rejected_first)
	pd.DataFrame(rows).to_csv(output, index=False)
	print("Saved:", output)


def translate(model, tokenizer, target, request):
	found = generate_scored(model, tokenizer, [request], target, CANDIDATES)[0]
	valid = [(normalize(command), value) for command, value in found if usable(command)]
	if len(valid) == 0:
		return {"commands": [], "level": "none", "score": None}
	best_score = valid[0][1]
	commands = []
	for command, _ in valid:
		if command not in commands:
			commands.append(command)
	level = "none"
	if best_score >= CONFIDENT_SCORE:
		level = "confident"
	elif best_score >= POSSIBLE_SCORE:
		level = "possible"
	return {"commands": commands[:SHOWN], "level": level, "score": round(best_score, 4)}


def predict(arguments):
	model, tokenizer, target = load_trained(Path(arguments.model_dir))
	result = translate(model, tokenizer, target, arguments.request)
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


def serve(arguments):
	import sys
	model, tokenizer, target = load_trained(Path(arguments.model_dir))
	print(json.dumps({"ready": True, "device": str(target)}), flush=True)
	for line in sys.stdin:
		request = line.strip()
		if request == "":
			continue
		try:
			result = translate(model, tokenizer, target, request)
		except Exception as error:
			result = {"commands": [], "level": "none", "error": str(error)}
		print(json.dumps(result), flush=True)


def main():
	global _all_commands
	parser = argparse.ArgumentParser()
	actions = parser.add_subparsers(dest="action", required=True)

	training = actions.add_parser("train")
	training.add_argument("--model", default="Salesforce/codet5p-220m")
	training.add_argument("--epochs", type=int, default=10)
	training.add_argument("--batch-size", type=int, default=8)
	training.add_argument("--accumulate", type=int, default=2, help="batches per optimizer step (effective batch = batch-size x accumulate)")
	training.add_argument("--learning-rate", type=float, default=5e-5)
	training.add_argument("--patience", type=int, default=2)
	training.add_argument("--no-manual", action="store_true", help="train without man page context (the old setup)")
	training.add_argument("--limit", type=int, default=0, help="stop each epoch after this many pairs (quick test)")
	training.add_argument("--save-dir", default=str(SAVED), help="folder for the trained model")
	training.add_argument("--optimizer", choices=["adamw", "adafactor"], default="adamw")
	training.add_argument("--bf16-weights", action="store_true", help="keep weights in bfloat16 (less memory)")
	training.add_argument("--gradient-checkpointing", action="store_true", help="less memory, slower")

	evaluating = actions.add_parser("evaluate")
	evaluating.add_argument("--batch-size", type=int, default=2)
	evaluating.add_argument("--no-filter", action="store_true")
	evaluating.add_argument("--test", choices=["nl2bash", "alfa", "tldr"], default="nl2bash")
	evaluating.add_argument("--limit", type=int, default=0, help="evaluate only the first N requests (quick test)")
	evaluating.add_argument("--model-dir", default=str(SAVED))

	scoring = actions.add_parser("score")
	scoring.add_argument("--batch-size", type=int, default=2)
	scoring.add_argument("--model-dir", default=str(SAVED))

	predicting = actions.add_parser("predict")
	predicting.add_argument("request")
	predicting.add_argument("--json", action="store_true")
	predicting.add_argument("--model-dir", default=str(SAVED))

	serving = actions.add_parser("serve")
	serving.add_argument("--model-dir", default=str(SAVED))

	for action in [training, evaluating, scoring, predicting, serving]:
		action.add_argument("--all-commands", action="store_true", help="allow any Ubuntu command, not only common ones")
	arguments = parser.parse_args()
	_all_commands = arguments.all_commands
	if arguments.action == "train":
		train(arguments)
	elif arguments.action == "evaluate":
		evaluate(arguments)
	elif arguments.action == "score":
		score(arguments)
	elif arguments.action == "serve":
		serve(arguments)
	else:
		predict(arguments)


if __name__ == "__main__":
	main()