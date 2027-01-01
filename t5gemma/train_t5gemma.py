import argparse
import importlib.util
import os
import sys
import time
from pathlib import Path

os.environ.setdefault("HF_DEACTIVATE_ASYNC_LOAD", "1")
if importlib.util.find_spec("triton") is None:
	os.environ.setdefault("USE_HUB_KERNELS", "0")

import pandas as pd
import torch

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parent
if str(PROJECT) not in sys.path:
	sys.path.insert(0, str(PROJECT))

import train_bash_model as bash
from transformers import AutoModelForSeq2SeqLM, AutoTokenizer

BASE_MODEL = "google/t5gemma-2-270m-270m"
SAVED = PROJECT / "models" / "bash_model_t5gemma"
SCORES = PROJECT / "output" / "bash_scores_alfa_t5gemma.csv"


class Tokenizer:
	@staticmethod
	def from_pretrained(name):
		tokenizer = AutoTokenizer.from_pretrained(name)
		tokenizer.padding_side = "right"
		return tokenizer


class Model:
	@staticmethod
	def from_pretrained(name):
		model = AutoModelForSeq2SeqLM.from_pretrained(name)
		vision = getattr(model.model.encoder, "vision_tower", None)
		if vision is not None:
			for parameter in vision.parameters():
				parameter.requires_grad = False
		return model


def label_ids(tokenizer, command):
	ids = tokenizer(command, add_special_tokens=False, truncation=True, max_length=bash.MAX_COMMAND - 1)["input_ids"]
	return ids + [tokenizer.eos_token_id]


def encode(tokenizer, rows, target, chance=None):
	requests = bash.inputs_for([request for request, _ in rows], [command for _, command in rows], chance)
	inputs = tokenizer(requests, max_length=bash.input_length(), truncation=True, padding=True, return_tensors="pt")
	answers = [label_ids(tokenizer, command) for _, command in rows]
	width = max(len(answer) for answer in answers)
	labels = torch.full((len(answers), width), -100, dtype=torch.long)
	for number, answer in enumerate(answers):
		labels[number, :len(answer)] = torch.tensor(answer)
	return inputs["input_ids"].to(target), inputs["attention_mask"].to(target), labels.to(target)


def use_t5gemma():
	bash.AutoTokenizer = Tokenizer
	bash.AutoModelForSeq2SeqLM = Model
	bash.encode = encode


def train(arguments):
	arguments.model = arguments.model or BASE_MODEL
	bash.train(arguments)


def score(arguments):
	model, tokenizer, target = bash.load_trained(Path(arguments.model_dir))
	test = bash.load_alfa_test()
	requests = list(test["request"])
	rows = []
	started = time.time()
	for start in range(0, len(requests), arguments.batch_size):
		bash.show_done(start, len(requests), started)
		found = bash.generate_scored(model, tokenizer, requests[start:start + arguments.batch_size], target, bash.CANDIDATES)
		for k in range(len(found)):
			for rank, (command, value) in enumerate(found[k]):
				rows.append({"request": requests[start + k], "rank": rank, "command": bash.normalize(command), "score": value, "valid": bash.usable(command)})
	pd.DataFrame(rows).to_csv(SCORES, index=False)
	print("Saved:", SCORES)


def main():
	parser = argparse.ArgumentParser()
	actions = parser.add_subparsers(dest="action", required=True)

	training = actions.add_parser("train")
	training.add_argument("--model", default=BASE_MODEL)
	training.add_argument("--epochs", type=int, default=10)
	training.add_argument("--batch-size", type=int, default=8)
	training.add_argument("--accumulate", type=int, default=2)
	training.add_argument("--learning-rate", type=float, default=1e-4)
	training.add_argument("--patience", type=int, default=2)
	training.add_argument("--no-manual", action="store_true")
	training.add_argument("--limit", type=int, default=0, help="stop each epoch after this many pairs (quick test)")
	training.add_argument("--save-dir", default=str(SAVED))
	training.add_argument("--optimizer", choices=["adamw", "adafactor"], default="adafactor")
	training.add_argument("--fp32-weights", action="store_true", help="keep weights in float32 (more memory)")
	training.add_argument("--gradient-checkpointing", action="store_true", help="less memory, slower")

	scoring = actions.add_parser("score")
	scoring.add_argument("--batch-size", type=int, default=2)
	scoring.add_argument("--model-dir", default=str(SAVED))

	predicting = actions.add_parser("predict")
	predicting.add_argument("request")
	predicting.add_argument("--json", action="store_true")
	predicting.add_argument("--model-dir", default=str(SAVED))

	arguments = parser.parse_args()
	bash._all_commands = False
	use_t5gemma()
	if arguments.action == "train":
		arguments.bf16_weights = not arguments.fp32_weights
		train(arguments)
	elif arguments.action == "score":
		score(arguments)
	else:
		bash.predict(arguments)
	sys.stdout.flush()
	os._exit(0)


if __name__ == "__main__":
	main()
