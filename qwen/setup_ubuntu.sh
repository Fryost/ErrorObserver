#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
PROJECT="$(dirname "$HERE")"
VENV="$HERE/.venv"

sudo apt-get update
sudo apt-get install -y python3 python3-venv python3-pip

python3 -m venv "$VENV"
"$VENV/bin/pip" install --upgrade pip
"$VENV/bin/pip" install torch --index-url https://download.pytorch.org/whl/cpu
"$VENV/bin/pip" install -r "$HERE/requirements.txt"

for folder in models/qwen_bash models/qwen_fix; do
	if [ ! -d "$PROJECT/$folder" ]; then
		echo "Missing: $PROJECT/$folder (copy the trained model folder here)"
	fi
done
for file in output/nl2bash.csv output/fix_pairs.csv data/manual.jsonl.gz data/file_packages.tsv.gz data/command_packages.tsv data/ubuntu_packages.txt; do
	if [ ! -e "$PROJECT/$file" ]; then
		echo "Missing: $PROJECT/$file"
	fi
done
if ! command -v errorobserver >/dev/null; then
	echo "errorobserver is not installed; the demo will show only the Qwen answers for errors."
fi

echo "Start the demo with:"
echo "  $VENV/bin/python $HERE/demo.py"
