# Getting Started

This guide covers installing `zing` v0.1.1 via APT, `install.sh`, or Cargo, checking that the binary works, running a 5-minute workflow, enabling Antigravity hooks and skills, and knowing when to skip navigation commands.

## Prerequisites

- Rust 1.80 or newer if building from source (`cargo`, `rustc`)
- Optional companion CLIs: `rg`, `fd`, `ast-grep`, `jaq`, `rtk`, `dust`, `procs`, `tokei`, `gitleaks`, and `osv-scanner` (`zing env-audit` reports what is already installed)

## Install via APT (Debian and Ubuntu, `arm64` and `amd64`)

```sh
curl -fsSL https://apt.gtfostudios.com/gtfo-archive-keyring.gpg \
  | sudo tee /usr/share/keyrings/gtfo-archive-keyring.gpg >/dev/null
sudo tee /etc/apt/sources.list.d/gtfo.sources >/dev/null <<'EOF'
Types: deb
URIs: https://apt.gtfostudios.com/
Suites: stable
Components: main
Signed-By: /usr/share/keyrings/gtfo-archive-keyring.gpg
EOF
sudo chmod 0644 /usr/share/keyrings/gtfo-archive-keyring.gpg /etc/apt/sources.list.d/gtfo.sources
sudo apt-get update && sudo apt-get install -y zing
```

Prebuilt `.deb` and `.rpm` packages for `arm64` and `amd64` are attached to [GitHub Releases](https://github.com/gtfostudios/zing/releases).

## Install from Source with `install.sh`

```sh
git clone https://github.com/gtfostudios/zing.git zing
cd zing
bash install.sh
```

`install.sh` compiles the release binary with zero crates.io downloads, installs it to `~/.local/bin/zing` (or `/usr/local/bin/zing` when run as root), copies the 21 bundled skills to `<prefix>/share/zing/skills/`, and symlinks non-conflicting skills into `~/.gemini/config/skills/`.

Pass `--no-skills` to install only the binary:

```sh
bash install.sh --no-skills
```

Override installation paths when testing in a staging prefix or separate workspace:

```sh
bash install.sh --prefix "$HOME/.local" --skills-dir .agents/skills --workspace .
```

## Build with Cargo Feature Profiles

Default builds enable all four Cargo features (`core`, `audit`, `php`, and `flutter`) and compile all 25 subcommands:

```sh
# All 25 subcommands (default features)
cargo build --release

# Core token-saving commands only (plus plugins, tools, and update)
cargo build --release --no-default-features --features core

# Core plus static auditors and statusline (excludes php and flutter-audit)
cargo build --release --no-default-features --features core,audit

# Run formatter, clippy, and unit tests
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

See [[Configuration and AI Output|Configuration-and-AI-Output]] for the full feature-to-subcommand table.

## Verify the Installation

Check the version, installed companion CLIs, and plugin discovery in one pass:

```sh
zing --version
zing tools
zing plugins .
zing env-audit .
```

If `~/.local/bin` is missing from `PATH`, add it to your shell profile (`~/.bashrc` or `~/.zshrc`):

```sh
export PATH="$HOME/.local/bin:$PATH"
```

## First 5-Minute Workflow

1. Map a large file instead of reading all of it:

```sh
zing map --range --grep "run|parse" src/main.rs
```

2. Slice one function body with exact line numbers:

```sh
zing slice src/main.rs print_usage
```

3. Check callers and references before editing a shared function:

```sh
zing impact -C 2 discover_inventory .
```

4. Run tests and linters in parallel with ANSI noise folded:

```sh
zing check "cargo fmt --check" "cargo test"
```

5. Audit changed hunks and workspace state before committing:

```sh
zing code-audit --diff .
zing snap .
```

## Enable Antigravity Hooks and Skills

The repository ships a root `plugin.json` so Antigravity can load `zing` as a plugin directly. If you installed via `install.sh` (without `--no-skills`), non-conflicting skills from `skills/` are symlinked into `~/.gemini/config/skills/`, skipping any skill already owned by an installed plugin or workspace.

Verify skill health and check for duplicate hooks or plugin collisions:

```sh
zing skill-audit --doctor .
zing plugins .
```

See [[Antigravity Hooks and Statusline|Antigravity-Hooks-and-Statusline]] for wiring `session-start`, `pre-invocation`, `pre-tool-use`, `post-tool-use`, and `stop` hooks, plus the CLI statusline.

## Break-Even Scope Rules

`zing` adds measurable value when it saves turns or truncates noisy logs. On tiny jobs, extra wrapper commands can cost more tokens than reading directly.

| Repository or File Size | Recommended Approach |
| :--- | :--- |
| Small repo (`<20` files or `<5k` LOC) | Use `rg -n` and bounded file reads; skip `map`, `slice`, and `impact` |
| Single file `>500` lines | Use `zing map --grep "a\|b"` and `zing slice <file> <symbol>` |
| Cross-repo or large refactor | Use `zing impact -C 2 --also <sibling_repo> <symbol>` |
| Any repo size | Use `zing check`, `zing verify --diff`, `zing hook`, `zing skill-audit`, and `zing trace-digest` |

## Common Pitfalls

Running `zing` from a minimal build compiled with `--no-default-features --features core` exits with code `2` when you invoke `audit`, `php`, `flutter-audit`, or `statusline`. Rebuild with the needed feature flag.

`install.sh` skips any skill directory name that already exists in your target `--skills-dir`, so existing custom skills are never overwritten.

## See Also

- [[Home]]
- [[Configuration and AI Output|Configuration-and-AI-Output]]
- [[Code Navigation and Batch|Code-Navigation-and-Batch]]
- [[Antigravity Hooks and Statusline|Antigravity-Hooks-and-Statusline]]
- [[Troubleshooting and FAQ|Troubleshooting-and-FAQ]]
