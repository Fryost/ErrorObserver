#!/usr/bin/env bash
# Installs ErrorObserver from an unpacked release folder.
# Usage: ./install.sh          (system-wide, into /usr/local; needs sudo)
#        ./install.sh --user   (for this user only, into ~/.local)
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
PREFIX="/usr/local"
if [ "${1:-}" = "--user" ]; then
	PREFIX="$HOME/.local"
fi

mkdir -p "$PREFIX/bin" "$PREFIX/share"
rm -rf "$PREFIX/share/errorobserver"
cp -r "$HERE/share/errorobserver" "$PREFIX/share/"
cp "$HERE/bin/errorobserver" "$PREFIX/bin/"
chmod +x "$PREFIX/bin/errorobserver"
echo "Installed: $PREFIX/bin/errorobserver"

if [ ! -d "$PREFIX/share/errorobserver/models/bash_model" ]; then
	echo "English-to-Bash model not included: errorobserver --bash will show similar examples only."
else
	echo "For errorobserver --bash, install the Python packages once:"
	echo "  python3 -m pip install --user -r $PREFIX/share/errorobserver/requirements-bash.txt"
fi
