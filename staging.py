import re
import zlib
from pathlib import Path

import pandas as pd
import torch

TRANSLATOR_PAIRS = Path(__file__).parent / "output" / "nl2bash.csv"

ANCHORS = ["<|request|>", "<|commands|>", "<|manual|>", "<|error|>", "<|facts|>", "<|similar|>", "<|answer|>"]
ANCHOR_WORDS = {
	"<|request|>": "request",
	"<|commands|>": "commands",
	"<|manual|>": "manual",
	"<|error|>": "error",
	"<|facts|>": "facts",
	"<|similar|>": "similar",
	"<|answer|>": "answer",
}
BASH_STAGES = "man:1,tldr:1,nl2bash:2,nl2sh-alfa:2"
FIX_STAGES = "man:1,superuser:2,unix:2,askubuntu:3"


def with_anchors(text):
	text = str(text)
	text = re.sub(r"^Bash: ", "<|request|> ", text)
	text = re.sub(r"^Request: ", "<|request|> ", text)
	text = re.sub(r"^Error: ", "<|error|> ", text)
	text = text.replace("\nCommands: ", " <|commands|> ")
	text = re.sub(r"\nManual ([^:\n]+): ", r" <|manual|> \1: ", text)
	text = text.replace("\nFacts: ", " <|facts|> ")
	text = text.replace("\nSimilar: ", " <|similar|> ")
	return text


def add_anchor_tokens(tokenizer, model):
	missing = [anchor for anchor in ANCHORS if anchor not in tokenizer.get_vocab()]
	if not missing:
		return 0
	tokenizer.add_special_tokens({"additional_special_tokens": ANCHORS})
	if model.get_input_embeddings().weight.shape[0] < len(tokenizer):
		model.resize_token_embeddings(len(tokenizer))
	embeddings = model.get_input_embeddings()
	with torch.no_grad():
		for anchor in missing:
			word_ids = tokenizer(ANCHOR_WORDS[anchor], add_special_tokens=False)["input_ids"]
			anchor_id = tokenizer.convert_tokens_to_ids(anchor)
			if word_ids:
				embeddings.weight[anchor_id] = embeddings.weight[word_ids].mean(dim=0)
	return len(missing)


def parse_stages(spec):
	stages = []
	for part in str(spec).split(","):
		part = part.strip()
		if not part:
			continue
		name, _, epochs = part.partition(":")
		stages.append((name.strip(), int(epochs) if epochs else 1))
	return stages


def stage_tables(table, stages):
	plan = []
	for name, epochs in stages:
		part = table[table["source"] == name]
		if len(part) == 0:
			print("Stage", name, "has no pairs; skipped")
			continue
		plan.append((name, part, epochs))
	return plan


def describe(plan):
	return ", ".join(f"{name} ({len(part)} pairs, {epochs} epochs)" for name, part, epochs in plan)


def man_pairs(split):
	empty = pd.DataFrame(columns=["input", "target", "source"])
	if not TRANSLATOR_PAIRS.exists():
		return empty
	table = pd.read_csv(TRANSLATOR_PAIRS)
	if "source" not in table.columns:
		return empty
	table = table[(table["source"] == "man") & (table["split"] == "train")]
	is_validation = table["command"].apply(lambda command: zlib.crc32(("v" + str(command)).encode("utf-8")) % 100 < 5)
	table = table[is_validation == (split == "validation")]
	return pd.DataFrame({"input": "Request: " + table["request"].astype(str), "target": table["command"].astype(str), "source": "man"})
