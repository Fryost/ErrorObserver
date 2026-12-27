import gzip
import json
import math
import random
import re
from pathlib import Path

from bash_check import WRAPPERS, programs_in

# Gives the translator the manual: for a request it finds the likely commands (BM25 over their man
# page summaries and the training requests that used them) and the man page paragraphs that match
# the request best. The result is added to the model's input.
MANUAL_FILE = Path(__file__).parent / "data" / "manual.jsonl.gz"
COMMANDS_SHOWN = 5
MANUALS_SHOWN = 2
BUDGETS = [800, 400]
PARAGRAPH_LENGTH = 220
SUMMARY_LENGTH = 70
NEIGHBOURS = 40
MAN_WEIGHT = 0.6
MENTION = re.compile(r"\b(?:using|use|with|via|run|execute|invoke|call|command|tool|program)\s+[`'\"]?([A-Za-z0-9][\w.+-]*)")
STOPWORDS = set("a an the of to in on for from with by and or is are be all any each every that this these those it its into as at under over than then which who whose what when where how do does using use via named called current given specified specific file files".split())
WORD = re.compile(r"[a-z0-9]+")
FLAG = re.compile(r"^--?[A-Za-z0-9][\w-]*")


def stem(word):
	for ending in ["ing", "ed", "es", "s"]:
		if len(word) > len(ending) + 3 and word.endswith(ending):
			return word[:-len(ending)]
	return word


def words_of(text):
	return [stem(word) for word in WORD.findall(str(text).lower()) if word not in STOPWORDS]


class Index:
	# Okapi BM25 over a list of token lists.
	def __init__(self, documents, k1=1.2, b=0.75):
		self.k1 = k1
		self.b = b
		self.lengths = [len(document) for document in documents]
		self.average = max(1.0, sum(self.lengths) / max(1, len(documents)))
		self.postings = {}
		for number, document in enumerate(documents):
			counts = {}
			for word in document:
				counts[word] = counts.get(word, 0) + 1
			for word, count in counts.items():
				self.postings.setdefault(word, []).append((number, count))
		total = len(documents)
		self.weights = {word: math.log(1 + (total - len(found) + 0.5) / (len(found) + 0.5)) for word, found in self.postings.items()}

	def scores(self, query):
		found = {}
		for word in set(query):
			weight = self.weights.get(word)
			if weight is None:
				continue
			for number, count in self.postings[word]:
				norm = count + self.k1 * (1 - self.b + self.b * self.lengths[number] / self.average)
				found[number] = found.get(number, 0.0) + weight * count * (self.k1 + 1) / norm
		return found

	def top(self, query, count):
		found = self.scores(query)
		return [number for number, _ in sorted(found.items(), key=lambda item: -item[1])[:count]]


def main_programs(command):
	try:
		programs = programs_in(command)
	except Exception:
		return []
	found = []
	for program in programs:
		name = program.rsplit("/", 1)[-1]
		if name not in WRAPPERS and name not in found:
			found.append(name)
	return found


def flags_for(command, program):
	flags = []
	for part in re.split(r"\||&&|;|\$\(|`", command):
		words = part.split()
		names = [word.rsplit("/", 1)[-1] for word in words[:4]]
		pairs = [names[i] + "-" + names[i + 1] for i in range(len(names) - 1)]
		if program not in names and program not in pairs:
			continue
		for word in words:
			match = FLAG.match(word)
			if match is None:
				continue
			flag = match.group(0)
			if flag.startswith("--"):
				flags.append(flag)
			else:
				flags.append(flag)
				if len(flag) > 2 and flag[1:].isalpha():
					flags.extend("-" + letter for letter in flag[1:])
	return flags


def mentions(paragraph, flag):
	return re.search(r"(^|[\s,\[(])" + re.escape(flag) + r"($|[\s,=\[\]()])", paragraph[:80]) is not None


def same_text(text):
	return " ".join(str(text).lower().split()).rstrip(".")


def shorten(text, limit):
	if len(text) <= limit:
		return text
	return text[:limit].rsplit(" ", 1)[0] + " ..."


class Manual:
	def __init__(self, pairs=None, path=MANUAL_FILE, common=None):
		# pairs: (request, command) training pairs; their requests describe what each command is used for.
		# common: if given, only these commands are suggested (a request that names another tool still gets it).
		self.pages = {}
		with gzip.open(path, "rt", encoding="utf-8") as file:
			for line in file:
				entry = json.loads(line)
				self.pages[entry["name"]] = entry
		# Two signals: the training requests most like this one vote for the programs they used, and
		# BM25 over the man page names and summaries covers commands with few or no training examples.
		self.examples = []
		self.example_requests = []
		requests = []
		for request, command in pairs or []:
			programs = [program for program in self.programs(command) if common is None or program in common][:2]
			if len(programs) > 0:
				self.examples.append(programs)
				self.example_requests.append(same_text(request))
				requests.append(words_of(request))
		self.example_index = Index(requests)
		self.names = sorted(name for name in self.pages if common is None or name in common)
		documents = []
		for name in self.names:
			entry = self.pages[name]
			text = (name + " " + name.replace("-", " ").replace(".", " ") + " ") * 3 + entry["summary"] + " " + " ".join(entry["paragraphs"][:2])
			documents.append(words_of(text))
		self.index = Index(documents)
		self.paragraph_index = {}
		self.found = {}
		self.shown = {}

	def programs(self, command):
		# The programs in a command that have a manual page. A subcommand with its own page is
		# used instead of the main program (git commit -> git-commit).
		found = []
		for program in main_programs(command):
			match = re.search(r"(?:^|[\s|;&(/])" + re.escape(program) + r"\s+([a-z][\w-]*)", str(command))
			if match is not None and program + "-" + match.group(1) in self.pages:
				program = program + "-" + match.group(1)
			if program in self.pages and program not in found:
				found.append(program)
		return found

	def commands_for(self, request, count=COMMANDS_SHOWN, skip_same=False):
		# skip_same: leave training pairs with this exact request out of the vote. Training uses it,
		# or every training request would find itself and retrieval would look perfect.
		key = (request, count, skip_same)
		if key not in self.found:
			self.found[key] = self.rank_commands(request, count, skip_same)
		return list(self.found[key])

	def rank_commands(self, request, count, skip_same):
		query = words_of(request)
		votes = {}
		found = self.example_index.scores(query)
		ranked = sorted(found.items(), key=lambda item: -item[1])[:NEIGHBOURS + 20]
		if skip_same:
			same = same_text(request)
			ranked = [item for item in ranked if self.example_requests[item[0]] != same]
		ranked = ranked[:NEIGHBOURS]
		if len(ranked) > 0:
			best = ranked[0][1]
			for position, (number, value) in enumerate(ranked):
				for place, program in enumerate(self.examples[number]):
					votes[program] = votes.get(program, 0.0) + (value / best) / (1 + 0.1 * position) / (1 + place)
		total = {}
		if len(votes) > 0:
			top_vote = max(votes.values())
			for program, value in votes.items():
				total[program] = value / top_vote
		man = self.index.scores(query)
		if len(man) > 0:
			top_man = max(man.values())
			for number, value in man.items():
				name = self.names[number]
				total[name] = total.get(name, 0.0) + MAN_WEIGHT * value / top_man
		named = []
		for match in MENTION.finditer(str(request)):
			word = match.group(1).lower().rstrip(".")
			if word in self.pages and word not in named:
				named.append(word)
		for word in re.findall(r"[A-Za-z0-9][\w+]*[.-][\w.+-]*", str(request)):
			word = word.lower().rstrip(".")
			if word in self.pages and word not in named:
				named.append(word)
		ordered = named + [name for name, _ in sorted(total.items(), key=lambda item: -item[1]) if name not in named]
		return ordered[:count]

	def paragraphs_for(self, name, request, budget, flags=()):
		key = (name, request, budget, tuple(flags))
		if key not in self.shown:
			self.shown[key] = self.pick_paragraphs(name, request, budget, flags)
		return self.shown[key]

	def pick_paragraphs(self, name, request, budget, flags):
		entry = self.pages.get(name)
		if entry is None:
			return []
		paragraphs = entry["paragraphs"]
		if name not in self.paragraph_index:
			self.paragraph_index[name] = Index([words_of(paragraph) for paragraph in paragraphs])
		chosen = [number for number in range(len(paragraphs)) if any(mentions(paragraphs[number], flag) for flag in flags)]
		for number in self.paragraph_index[name].top(words_of(request), 12):
			if number not in chosen:
				chosen.append(number)
		shown = []
		used = 0
		for number in chosen:
			text = shorten(paragraphs[number], PARAGRAPH_LENGTH)
			if used + len(text) > budget and len(shown) > 0:
				break
			shown.append(text)
			used += len(text) + 3
		return shown

	def context(self, request, command=None, chance=None):
		# Returns the manual text for a request. During training, command is the correct answer and
		# chance a random.Random: half the time the correct programs are added to what retrieval found
		# (like the oracle manuals in DocPrompting), and sometimes the manual is left out entirely.
		training = command is not None and chance is not None
		names = self.commands_for(request, skip_same=training)
		manuals = names[:MANUALS_SHOWN]
		flags = {}
		if training:
			if chance.random() < 0.1:
				return ""
			if chance.random() < 0.5:
				gold = self.programs(command)[:MANUALS_SHOWN]
				for program in gold:
					flags[program] = flags_for(command, program)
					if program not in names:
						names.insert(chance.randrange(len(names) + 1), program)
				names = [name for name in names if name in gold] + [name for name in names if name not in gold]
				names = names[:COMMANDS_SHOWN]
				chance.shuffle(names)
				manuals = gold + [name for name in manuals if name not in gold]
				manuals = manuals[:MANUALS_SHOWN]
				chance.shuffle(manuals)
		if len(names) == 0:
			return ""
		lines = ["Commands: " + " | ".join(shorten(self.pages[name]["summary"] or name, SUMMARY_LENGTH) for name in names)]
		for position, name in enumerate(manuals):
			paragraphs = self.paragraphs_for(name, request, BUDGETS[position], flags.get(name, ()))
			if len(paragraphs) > 0:
				lines.append("Manual " + name + ": " + " | ".join(paragraphs))
		return "\n".join(lines)


def check(pairs, manual, count=COMMANDS_SHOWN):
	# Share of pairs whose main program is among the commands retrieval shows.
	hits = 0
	total = 0
	for request, command in pairs:
		programs = manual.programs(command)
		if len(programs) == 0:
			continue
		total += 1
		if programs[0] in manual.commands_for(request, count):
			hits += 1
	return hits, total
