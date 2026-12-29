#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
VERSION="$(grep -m1 '^version' "$ROOT/core/Cargo.toml" | cut -d'"' -f2)"
NAME="errorobserver-$VERSION-linux-$(uname -m)"
OUT="$ROOT/dist/$NAME"
SHARE="$OUT/share/errorobserver"

for needed in models/classifier.json output/errors.csv output/nl2bash.csv data/command_packages.tsv; do
	if [ ! -e "$ROOT/$needed" ]; then
		echo "Error: $needed is missing." >&2
		exit 1
	fi
done

(cd "$ROOT/core" && cargo build --release)

rm -rf "$OUT"
mkdir -p "$OUT/bin" "$SHARE/models" "$SHARE/data" "$SHARE/output"
cp "$ROOT/core/target/release/errorobserver" "$OUT/bin/"
cp "$ROOT/models/classifier.json" "$SHARE/models/"
cp "$ROOT"/data/*.txt "$ROOT"/data/*.tsv "$SHARE/data/"
cp "$ROOT/output/errors.csv" "$ROOT/output/nl2bash.csv" "$SHARE/output/"
cp "$ROOT/train_bash_model.py" "$ROOT/bash_check.py" "$ROOT/manual.py" "$ROOT/requirements-bash.txt" "$SHARE/"
for extra in manual.jsonl.gz file_packages.tsv.gz; do
	if [ -e "$ROOT/data/$extra" ]; then
		cp "$ROOT/data/$extra" "$SHARE/data/"
	fi
done
cp "$ROOT/install.sh" "$OUT/"
if [ "${1:-}" = "--with-model" ]; then
	cp -r "$ROOT/models/bash_model" "$SHARE/models/"
fi

(cd "$ROOT/dist" && tar -czf "$NAME.tar.gz" "$NAME")
echo "Created: dist/$NAME.tar.gz"
