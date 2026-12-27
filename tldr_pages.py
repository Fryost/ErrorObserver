import io
import re
import zipfile
import zlib
from urllib.request import urlopen

# tldr pages (CC BY 4.0, https://github.com/tldr-pages/tldr): short, reviewed examples of everyday commands.
SOURCE = "https://codeload.github.com/tldr-pages/tldr/zip/refs/heads/main"
FOLDERS = ["pages/linux/", "pages/common/"]
TEST_SHARE = 10

PLACEHOLDER = re.compile(r"\{\{(.*?)\}\}")
ALTERNATIVES = re.compile(r"^\[?([^|\]\s]+)\|[^\s]*$")
MNEMONIC = re.compile(r"\[(\w{1,3})\]")
GENERIC = re.compile(r"\b(help|version|manual|usage)\b", re.IGNORECASE)
SKIPPED = {"command", "subcommand", "arguments", "args", "options", "command_arguments", "program"}
VALUES = {
	"file": "file.txt",
	"directory": "folder",
	"file_or_directory": "file.txt",
	"username": "alice",
	"user": "alice",
	"group": "staff",
	"groupname": "staff",
	"password": "secret",
	"port": "8080",
	"host": "example.com",
	"hostname": "example.com",
	"domain": "example.com",
	"ip_address": "192.168.1.10",
	"url": "https://example.com",
	"/dev/sdX": "/dev/sdb",
	"/dev/sdXY": "/dev/sdb1",
	"/dev/sdXN": "/dev/sdb1",
	"process_id": "1234",
	"pid": "1234",
	"n": "5",
	"number": "5",
	"package": "curl",
	"package_name": "curl",
	"name": "example",
	"value": "value",
}


def download():
	with urlopen(SOURCE) as response:
		return zipfile.ZipFile(io.BytesIO(response.read()))


def fill(text):
	# Returns text with every {{placeholder}} replaced by a concrete value, or None if a
	# placeholder stands for a whole command (those examples teach nothing about Bash itself).
	failed = []

	def value_of(match):
		inner = match.group(1).strip()
		followed = text[match.end():match.end() + 1]
		options = ALTERNATIVES.match(inner)
		if options is not None:
			return options.group(1)
		words = []
		for word in inner.split():
			if word == "...":
				continue
			if word.startswith("path/to/"):
				word = word[len("path/to/"):]
			elif word == "path/to":
				word = "folder"
			if word.lower() in SKIPPED:
				failed.append(word)
			if followed in "./" and followed != "" and word in ["file", "directory"]:
				words.append(word)
			else:
				words.append(VALUES.get(word, word))
		if len(words) == 0:
			failed.append(inner)
			return ""
		return " ".join(words)

	result = PLACEHOLDER.sub(value_of, text)
	if len(failed) > 0:
		return None
	return result


def describe(text):
	text = MNEMONIC.sub(r"\1", text.strip())
	text = text.replace("`", "")
	return text.rstrip(":").strip()


def split_for(name):
	# The split is by command, as in the neulab/tldr dataset: test commands never appear in training.
	if zlib.crc32(("tldr:" + name).encode("utf-8")) % 100 < TEST_SHARE:
		return "test"
	return "train"


def parse(name, text):
	rows = []
	description = None
	for line in text.splitlines():
		line = line.strip()
		if line.startswith("- "):
			description = line[2:]
		elif line.startswith("`") and line.endswith("`") and description is not None:
			command = fill(line[1:-1])
			request = fill(describe(description))
			description = None
			if command is None or request is None or command.strip() == "" or command.startswith("tldr "):
				continue
			if name.split("-")[0] not in request.lower() and (GENERIC.search(request) or len(request.split()) < 4):
				request += " using " + name.replace("-", " ")
			rows.append({"request": request, "command": " ".join(command.split()), "split": split_for(name), "source": "tldr"})
	return rows


def load_pages():
	archive = download()
	rows = []
	names = set()
	paths = sorted(archive.namelist(), key=lambda path: 0 if "/" + FOLDERS[0] in path else 1)
	for path in paths:
		inside = path.split("/", 1)[-1]
		folder = next((f for f in FOLDERS if inside.startswith(f)), None)
		if folder is None or not inside.endswith(".md"):
			continue
		name = inside[len(folder):-3]
		if name in names:
			continue
		names.add(name)
		rows.extend(parse(name, archive.read(path).decode("utf-8")))
	return rows
