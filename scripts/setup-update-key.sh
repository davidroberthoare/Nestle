#!/usr/bin/env bash
# One-time: create the update signing key, commit-ready public half, and the GitHub secret.
# Needs: minisign (sudo apt install minisign) and gh (logged in). Run it yourself; keep the key file backed up.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v minisign >/dev/null || { echo "Install minisign first: sudo apt install minisign"; exit 1; }
command -v gh >/dev/null || { echo "Install the GitHub CLI (gh) first"; exit 1; }
DIR="${XDG_CONFIG_HOME:-$HOME/.config}/nestle-release"
PUB=rust/crates/nestle-update/update-public-key.pub
[ -e "$DIR/update.key" ] && { echo "$DIR/update.key already exists; not overwriting."; exit 1; }
mkdir -p "$DIR" && chmod 700 "$DIR"
# -W: no password, so the release workflow can use it unattended
minisign -G -W -p "$DIR/update.key.pub" -s "$DIR/update.key"
chmod 600 "$DIR/update.key"
cp "$DIR/update.key.pub" "$PUB"
gh secret set UPDATE_SIGNING_KEY < "$DIR/update.key"
echo
echo "Done. Back up $DIR/update.key somewhere safe: without it, installed copies can't be updated."
echo "Now commit $PUB."
