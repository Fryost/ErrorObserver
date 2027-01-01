import importlib.util
import json
import math
import os
import random
import sys
import time
from pathlib import Path

os.environ.setdefault("HF_DEACTIVATE_ASYNC_LOAD", "1")
if importlib.util.find_spec("triton") is None:
	os.environ.setdefault("USE_HUB_KERNELS", "0")

import torch
import torch.nn.functional as functional
from transformers import AutoConfig, AutoModelForCausalLM, AutoTokenizer, get_linear_schedule_with_warmup

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parent
if str(PROJECT) not in sys.path:
	sys.path.insert(0, str(PROJECT))

import staging

BASE_MODEL = "Qwen/Qwen3.5-0.8B"
ANSWER = "\nAnswer:\n"
SETTINGS = "qwen_task.json"
LIMITS = {"bash": (512, 128), "fix": (320, 128)}
ANCHORED_ANSWER = " <|answer|>\n"

_uses_anchors = False


def prompt_ids(tokenizer, prompt, max_input):
	if _uses_anchors:
		body, ending = staging.with_anchors(prompt), ANCHORED_ANSWER
	else:
		body, ending = str(prompt), ANSWER
	ending_ids = tokenizer(ending, add_special_tokens=False)["input_ids"]
	body_ids = tokenizer(body, add_special_tokens=False, truncation=True, max_length=max_input - len(ending_ids))["input_ids"]
	return body_ids + ending_ids


def device():
	return torch.device("cuda") if torch.cuda.is_available() else torch.device("cpu")


def load_base(name, target):
	tokenizer = AutoTokenizer.from_pretrained(name)
	if tokenizer.pad_token is None:
		tokenizer.pad_token = tokenizer.eos_token
	model = AutoModelForCausalLM.from_pretrained(name)
	config = AutoConfig.from_pretrained(name)
	text_config = getattr(config, "text_config", None)
	tied = bool(getattr(config, "tie_word_embeddings", False)) or bool(getattr(text_config, "tie_word_embeddings", False))
	if tied and model.lm_head.weight.data_ptr() != model.model.embed_tokens.weight.data_ptr():
		model.config.tie_word_embeddings = True
		model.lm_head.weight = model.model.embed_tokens.weight
	model = model.to(torch.bfloat16 if target.type == "cuda" else torch.float32).to(target)
	return model, tokenizer


def load_trained(folder):
	global _uses_anchors
	target = device()
	model, tokenizer = load_base(str(folder), target)
	model.eval()
	settings = json.loads((Path(folder) / SETTINGS).read_text(encoding="utf-8")) if (Path(folder) / SETTINGS).exists() else {}
	_uses_anchors = settings.get("anchors", False)
	return model, tokenizer, target, settings


def encode(tokenizer, rows, task):
	max_input, max_answer = LIMITS[task]
	sequences = []
	labels = []
	for prompt, answer in rows:
		start_ids = prompt_ids(tokenizer, prompt, max_input)
		answer_ids = tokenizer(answer, add_special_tokens=False, truncation=True, max_length=max_answer)["input_ids"] + [tokenizer.eos_token_id]
		sequences.append(start_ids + answer_ids)
		labels.append([-100] * len(start_ids) + answer_ids)
	width = max(len(sequence) for sequence in sequences)
	pad = tokenizer.pad_token_id
	ids = torch.full((len(rows), width), pad, dtype=torch.long)
	mask = torch.zeros((len(rows), width), dtype=torch.long)
	targets = torch.full((len(rows), width), -100, dtype=torch.long)
	for row, (sequence, label) in enumerate(zip(sequences, labels)):
		ids[row, :len(sequence)] = torch.tensor(sequence)
		mask[row, :len(sequence)] = 1
		targets[row, :len(label)] = torch.tensor(label)
	return ids, mask, targets


def answer_loss(model, ids, mask, targets):
	hidden = model.model(input_ids=ids, attention_mask=mask).last_hidden_state
	hidden = hidden[:, :-1]
	wanted = targets[:, 1:]
	keep = wanted != -100
	logits = model.lm_head(hidden[keep]).float()
	return functional.cross_entropy(logits, wanted[keep])


def report(seen, total, loss, started, target):
	rate = seen / max(time.time() - started, 1e-6)
	left = (total - seen) / max(rate, 1e-6)
	line = f"  {seen}/{total} pairs - loss {round(loss, 4)} - {round(rate, 1)} pairs/s - about {int(left // 3600)}h {int(left % 3600 // 60)}m left in this epoch"
	if target.type == "cuda":
		line += " - GPU memory " + str(round(torch.cuda.max_memory_reserved() / 2**30, 1)) + " GB"
	print(line, flush=True)


def batches(rows, size, shuffle):
	rows = list(rows)
	if shuffle:
		random.shuffle(rows)
	for start in range(0, len(rows), size):
		yield rows[start:start + size]


def validation_loss(model, tokenizer, rows, size, target, task):
	model.eval()
	total = 0.0
	count = 0
	with torch.no_grad():
		for batch in batches(rows, size, False):
			ids, mask, targets = (tensor.to(target) for tensor in encode(tokenizer, batch, task))
			total += answer_loss(model, ids, mask, targets).item() * len(batch)
			count += len(batch)
	model.train()
	return total / max(count, 1)


def run_epoch(model, tokenizer, table, make_rows, optimizer, schedule, arguments, target, task, chance):
	running = 0.0
	seen = 0
	step = 0
	started = time.time()
	total = len(table) if arguments.limit <= 0 else min(arguments.limit, len(table))
	for batch in batches(range(len(table)), arguments.batch_size, True):
		rows = make_rows(table.iloc[batch], chance)
		ids, mask, targets = (tensor.to(target) for tensor in encode(tokenizer, rows, task))
		loss = answer_loss(model, ids, mask, targets)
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
	return running / max(seen, 1)


def make_schedule(optimizer, pairs, epochs, arguments):
	total = pairs if arguments.limit <= 0 else min(arguments.limit, pairs)
	steps = max(1, math.ceil(total / (arguments.batch_size * arguments.accumulate)) * epochs)
	return get_linear_schedule_with_warmup(optimizer, int(steps * 0.05), steps)


def save_model(model, tokenizer, folder, task, arguments, extra):
	folder.mkdir(parents=True, exist_ok=True)
	model.config.use_cache = True
	model.save_pretrained(folder)
	tokenizer.save_pretrained(folder)
	model.config.use_cache = False
	(folder / SETTINGS).write_text(json.dumps(dict({"task": task, "base": arguments.model, "anchors": _uses_anchors}, **extra)), encoding="utf-8")
	print("Saved:", folder, flush=True)


def train(task, training, validation, arguments, make_rows, plan=None, own_validation=None):
	global _uses_anchors
	random.seed(42)
	torch.manual_seed(42)
	target = device()
	print("Device:", target)
	if target.type == "cuda":
		print("GPU:", torch.cuda.get_device_name(0), "-", round(torch.cuda.get_device_properties(0).total_memory / 2**30, 1), "GB")
	model, tokenizer = load_base(arguments.model, target)
	_uses_anchors = arguments.anchors
	if _uses_anchors:
		print("Anchor tokens added:", staging.add_anchor_tokens(tokenizer, model))
		model = model.to(target)
	model.config.use_cache = False
	getattr(model, "activation_checkpointing_enable", model.gradient_checkpointing_enable)()
	from transformers.optimization import Adafactor

	optimizer = Adafactor(model.parameters(), lr=arguments.learning_rate, scale_parameter=False, relative_step=False, warmup_init=False, weight_decay=0.0)
	saved = Path(arguments.save_dir)
	chance = random.Random(7)
	validation_rows = make_rows(validation, None)
	model.train()

	if plan:
		print("Stages:", staging.describe(plan))
		for number, (name, part, epochs) in enumerate(plan, 1):
			part = part.reset_index(drop=True)
			schedule = make_schedule(optimizer, len(part), epochs, arguments)
			own_table = own_validation(name) if own_validation else validation.iloc[0:0]
			check_rows = make_rows(own_table, None) if len(own_table) > 0 else validation_rows
			stage_best = float("inf")
			kept = None
			waited = 0
			for epoch in range(1, epochs + 1):
				loss = run_epoch(model, tokenizer, part, make_rows, optimizer, schedule, arguments, target, task, chance)
				current = validation_loss(model, tokenizer, check_rows, arguments.batch_size, target, task)
				print("Stage", number, name, "- epoch", epoch, "- train loss", round(loss, 4), "- validation loss", round(current, 4), flush=True)
				if current < stage_best:
					stage_best = current
					waited = 0
					if epoch < epochs:
						kept = {key: value.detach().to("cpu", copy=True) for key, value in model.state_dict().items()}
				else:
					waited += 1
					if kept is not None:
						model.load_state_dict(kept)
						print("Stage", number, name, "- validation loss rose, went back to the best epoch", flush=True)
					if waited >= arguments.patience:
						break
			kept = None
			own = validation_loss(model, tokenizer, make_rows(own_table, None), arguments.batch_size, target, task) if len(own_table) > 0 else float("nan")
			overall = validation_loss(model, tokenizer, validation_rows, arguments.batch_size, target, task)
			print("Stage", number, name, "done - validation loss on", name, round(own, 4), "- on all data", round(overall, 4), flush=True)
			save_model(model, tokenizer, saved / "stages" / f"{number}_{name}", task, arguments, {"stage": name, "validation_loss": overall})
		save_model(model, tokenizer, saved, task, arguments, {"stages": [name for name, _, _ in plan]})
		return

	schedule = make_schedule(optimizer, len(training), arguments.epochs, arguments)
	best = float("inf")
	waited = 0
	for epoch in range(1, arguments.epochs + 1):
		loss = run_epoch(model, tokenizer, training, make_rows, optimizer, schedule, arguments, target, task, chance)
		current = validation_loss(model, tokenizer, validation_rows, arguments.batch_size, target, task)
		print("Epoch", epoch, "- train loss", round(loss, 4), "- validation loss", round(current, 4), flush=True)
		if current < best:
			best = current
			waited = 0
			save_model(model, tokenizer, saved, task, arguments, {"epoch": epoch, "validation_loss": current})
		else:
			waited += 1
			if waited >= arguments.patience:
				print("Stopped early: no improvement for", arguments.patience, "epochs")
				break


def generate(model, tokenizer, target, prompts, count, task):
	max_input, max_answer = LIMITS[task]
	rows = [prompt_ids(tokenizer, prompt, max_input) for prompt in prompts]
	width = max(len(row) for row in rows)
	ids = torch.full((len(rows), width), tokenizer.pad_token_id, dtype=torch.long)
	mask = torch.zeros((len(rows), width), dtype=torch.long)
	for number, row in enumerate(rows):
		ids[number, width - len(row):] = torch.tensor(row)
		mask[number, width - len(row):] = 1
	inputs = {"input_ids": ids.to(target), "attention_mask": mask.to(target)}
	with torch.no_grad():
		outputs = model.generate(
			**inputs,
			max_new_tokens=max_answer,
			num_beams=count,
			num_return_sequences=count,
			do_sample=False,
			output_scores=True,
			return_dict_in_generate=True,
			pad_token_id=tokenizer.pad_token_id,
			eos_token_id=tokenizer.eos_token_id,
		)
	start = inputs["input_ids"].shape[1]
	decoded = tokenizer.batch_decode(outputs.sequences[:, start:], skip_special_tokens=True)
	scores = outputs.sequences_scores.float().cpu().tolist() if getattr(outputs, "sequences_scores", None) is not None else [0.0] * len(decoded)
	return [list(zip([text.strip() for text in decoded[i * count:(i + 1) * count]], scores[i * count:(i + 1) * count])) for i in range(len(prompts))]
