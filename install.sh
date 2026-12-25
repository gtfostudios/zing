#!/usr/bin/env bash
set -euo pipefail

# zing installer — installs the zero-dependency `zing` CLI and optionally links
# non-conflicting public skills into Antigravity (`~/.gemini/config/skills` or `.agents/skills`).
#
# Usage:
#   bash install.sh [--prefix ~/.local|/usr/local] [--skills-dir <dir>] [--no-skills] [--workspace <dir>]

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [[ "$(id -u)" -eq 0 ]]; then
  PREFIX="${PREFIX:-/usr/local}"
else
  PREFIX="${PREFIX:-$HOME/.local}"
fi
SKILLS_DIR="${SKILLS_DIR:-$HOME/.gemini/config/skills}"
INSTALL_SKILLS=1
WORKSPACE="${PWD}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --prefix) PREFIX="$2"; shift 2 ;;
    --skills-dir) SKILLS_DIR="$2"; shift 2 ;;
    --workspace) WORKSPACE="$2"; shift 2 ;;
    --no-skills) INSTALL_SKILLS=0; shift ;;
    -h|--help)
      echo "Usage: bash install.sh [--prefix ~/.local|/usr/local] [--skills-dir <dir>] [--workspace <dir>] [--no-skills]"
      exit 0
      ;;
    *) echo "Unknown argument: $1" >&2; exit 2 ;;
  esac
done

BIN_DIR="$PREFIX/bin"
SHARE_SKILLS_DIR="$PREFIX/share/zing/skills"

# 1. Build release binary if not already built
if [[ ! -x "$SCRIPT_DIR/target/release/zing" ]]; then
  echo "==> Building zing (zero-dependency Rust release)..."
  (cd "$SCRIPT_DIR" && cargo build --release)
fi

# 2. Install binary + bundled skill catalog
mkdir -p "$BIN_DIR" "$SHARE_SKILLS_DIR"
install -m 0755 "$SCRIPT_DIR/target/release/zing" "$BIN_DIR/zing"
cp -a "$SCRIPT_DIR/skills/." "$SHARE_SKILLS_DIR/"
echo "==> Installed binary: $BIN_DIR/zing"
echo "==> Installed skill catalog: $SHARE_SKILLS_DIR"

# 3. Plugin-aware skill linking (skips skills already owned by installed Antigravity plugins or workspace)
if [[ "$INSTALL_SKILLS" -eq 1 ]]; then
  mkdir -p "$SKILLS_DIR"
  PLUG_JSON="$("$BIN_DIR/zing" plugins --json "$WORKSPACE" 2>/dev/null || echo '{}')"
  LINKED=0
  SKIPPED=0
  for src in "$SHARE_SKILLS_DIR"/*; do
    [[ -d "$src" && -f "$src/SKILL.md" ]] || continue
    name="$(basename "$src")"
    # Always install core `zing` skill unless already present; defer others if already mounted or covered
    if [[ -e "$SKILLS_DIR/$name" ]]; then
      SKIPPED=$((SKIPPED + 1))
      continue
    fi
    if [[ "$name" != "zing" ]] && printf '%s' "$PLUG_JSON" | grep -Fq "\"$name\""; then
      echo "  [skip] $name (already provided by an installed Antigravity plugin or workspace)"
      SKIPPED=$((SKIPPED + 1))
      continue
    fi
    ln -s "$src" "$SKILLS_DIR/$name"
    LINKED=$((LINKED + 1))
  done
  echo "==> Skills linked into $SKILLS_DIR: $LINKED added, $SKIPPED skipped (conflict-free)"
fi

echo "==> Verify: $BIN_DIR/zing --version && $BIN_DIR/zing plugins \"$WORKSPACE\""
if [[ ":$PATH:" != *":$BIN_DIR:"* ]]; then
  echo "==> Note: $BIN_DIR is not on your PATH yet. Add this to your shell profile (~/.bashrc or ~/.zshrc):"
  echo "    export PATH=\"$BIN_DIR:\$PATH\""
fi
echo "==> Checking fast companion CLIs on this machine:"
"$BIN_DIR/zing" env-audit "$WORKSPACE" | grep -E '^(3\.|   (Missing|Install|Build/Linters))' || true
