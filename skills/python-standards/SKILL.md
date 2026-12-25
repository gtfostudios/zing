---
name: python-standards
description: >-
  Python 3.12+ typing, pathlib, safe subprocess, uv wheel caching, and ruff lint/format standards.
  Trigger ONLY when writing, editing, or auditing Python (`.py`, `pyproject.toml`); skip for other stacks.
---

# `python-standards` — Modern Python 3.12+ (`uv` + `ruff`)

**BLUF**: Write typed Python 3.12+ using `pathlib.Path`, context managers, argument-list `subprocess.run`, cached `uv` environments, and zero-warning `ruff check` + `ruff format`.

## 1. Idioms & Safety Matrix (`IF / THEN`)

| Domain | Required Pattern | Forbidden |
| :--- | :--- | :--- |
| Dependencies & envs | `uv` (`uv run`, `uv sync` global wheel cache) or isolated `.venv` | System-wide `pip install` (`--break-system-packages`) |
| Paths & file writes | `pathlib.Path` with explicit `encoding="utf-8"`; atomic temp-file + `os.replace()` for critical configs/state | String-concatenated paths, locale-dependent default encodings, or partial in-place config overwrites |
| Subprocesses / root helpers | `subprocess.run(["cmd", arg], check=True, capture_output=True, text=True)` + strict allowlist validation | `shell=True`, `os.system()`, or unvalidated path arguments |
| HTTP, async & DB I/O | Explicit `timeout=` on all network requests (`httpx.AsyncClient` + `asyncio.timeout()` in `async def`, `asyncio.to_thread` for sync I/O, always re-raise `asyncio.CancelledError`); parameterized SQL (`?` / `%s`); `with` context managers | Blocking `requests.get()`/`time.sleep` inside `async def`, swallowing `CancelledError`, hanging timeout-free `requests.get()`, or f-string SQL |
| Time, types & data models | Timezone-aware `datetime.now(datetime.UTC)`; PEP 695 generics (`def f[T](...)`), built-in `list[str]` / `X | None`, `@dataclass(slots=True)` or `TypedDict`; `None` sentinel defaults | Deprecated naive `datetime.utcnow()`, mutable default arguments (`def f(x=[])`), bare `except:`, or untyped dict soup |

## 2. Commenting & Cache Discipline
- Preserve `.venv/`, `.mypy_cache/`, and `.ruff_cache/`; **NEVER** commit `__pycache__/` or secrets.
- Add a 1–2 line module docstring BLUF at the top of scripts/daemons, `//`-equivalent `# Why:` notes on non-obvious thresholds/workarounds, and `# 1.` numbered landmarks in >40-line pipelines.

## 3. Verification Gate
```bash
# Run ruff lint + format (with UP/B bugbear rules) + static typecheck (mypy/pyright/ty if configured):
ruff check <files.py> && ruff format --check <files.py> || python3 -m py_compile <files.py>
```
