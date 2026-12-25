#!/usr/bin/env python3
"""Portable zero-dependency auditor & lifecycle doctor for Antigravity SKILL.md packages.

Enforces:
- Frontmatter validity, built-in Antigravity skill shadow protection, and Tier-1 router budget
- Tier-2 body line/token ceilings and ASD-STE100-inspired imperative conciseness (--telegraphic)
- Relative markdown link existence checks (ignoring fenced/inline code examples)
- Lossless technical-literal preservation across refactors (--diff <before.md> or --check-git)
- Lossless Public + Private skill split verification (--verify-split <orig.md> <public.md> <private.md>)
- Workspace lifecycle health check (--doctor [workspace_dir]):
  1. Antigravity 20,000-token active customization budget & AGENTS.md rules budget meter
  2. Dead repo script / `.agents/skills/` path detection + `.py`/`.sh` helper syntax compile check
  3. Official Antigravity `.agents/hooks.json` event & handler schema validation
  4. Positive trigger keyword overlap / router collision detection across active skills
  5. Verbatim directive duplication between workspace `AGENTS.md` and `.agents/skills/`
"""
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys

BUILTIN = {
    "agy-customizations", "antigravity-guide", "antigravity_guide", "automation",
    "conversations", "document-deliverables", "document_deliverables", "generative-ui",
    "generative_ui", "mcp-app-development", "memory", "migrate-agent-settings",
    "migrate-workflows", "native-swarm", "native_swarm", "native_swarm_coordination",
    "native_swarm_sizing", "permissioned-github", "plugin", "run-workflow", "swarm",
    "swarm-monitor", "swarm_monitor", "swarm-narrator", "swarm_narrator", "swarm-pane",
    "swarm_pane", "theme", "ui-plugin-navigation",
}
FILLER = (
    "you should ", "make sure to ", "remember to ",
    "it is important ", "it's important ", "please ensure ",
    "in order to ", "this helps ensure", "be sure to ",
)
TRIGGER_STOPWORDS = {
    "trigger", "only", "when", "editing", "creating", "writing", "updating", "auditing",
    "running", "using", "working", "building", "testing", "reviewing", "inspecting",
    "files", "file", "code", "standards", "standard", "module", "modules", "service",
    "services", "project", "projects", "changes", "tasks", "task", "work", "rules",
    "before", "after", "across", "inside", "for", "with", "and", "the", "or", "in",
    "to", "of", "on", "via", "from", "into", "that", "this", "any", "all",
}
OCTAL_RE = re.compile(r"^0[0-7]{3}$")
PORT_RE = re.compile(r"^:[0-9]{2,5}$")
IPV4_RE = re.compile(r"^(?:[0-9]{1,3}\.){3}[0-9]{1,3}(?::[0-9]{2,5})?$")
CLI_FLAG_RE = re.compile(r"^--[a-z0-9][a-z0-9_-]{1,}$")
LINK_RE = re.compile(r"\]\(([^)]+)\)")
SCRIPT_REF_RE = re.compile(
    r"(?:python3|bash|sh|php|node|bun)\s+((?:\.agents/skills|scripts|bin|tests)/[A-Za-z0-9._/-]+)"
)
AGENTS_PATH_RE = re.compile(r"(?<![A-Za-z0-9_/])(\.agents/skills/[A-Za-z0-9._/-]+)")
AGY_CUSTOMIZATION_BUDGET_TOKENS = 20_000
AGY_RULES_BUDGET_TOKENS = 20_000
AGY_GROUPED_HOOK_EVENTS = {"PreToolUse", "PostToolUse"}
AGY_FLAT_HOOK_EVENTS = {"SessionStart", "PreInvocation", "PostInvocation", "Stop"}
AGY_ALL_HOOK_EVENTS = AGY_GROUPED_HOOK_EVENTS | AGY_FLAT_HOOK_EVENTS
PORTABLE_HOOKS_SCHEMA_1_1 = "https://agent-plugins.org/schemas/1.1.0/hooks.schema.json"
PORTABLE_HOOK_EVENTS_1_1 = {"SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "Stop"}


def parse_fm(text: str) -> tuple[str | None, str, str]:
    m = re.match(r"^\ufeff?---\r?\n(.*?)\r?\n---\r?\n?(.*)$", text, re.DOTALL)
    if not m:
        return None, "", text
    yaml, body = m.group(1), m.group(2)
    name, desc, in_desc = "", [], False
    for raw in yaml.splitlines():
        t = raw.strip()
        if in_desc:
            if raw.startswith((" ", "\t")):
                desc.append(t)
                continue
            in_desc = False
        if t.startswith("name:"):
            name = t[5:].strip().strip("\"'")
        elif t.startswith("description:"):
            v = t[12:].strip()
            if v in ("", ">-", ">", "|", "|-"):
                in_desc = True
            else:
                desc.append(v.strip("\"'"))
    return name, " ".join(desc), body


def check_relative_links(body: str, skill_dir: pathlib.Path) -> list[str]:
    errs = []
    in_fence = False
    for line in body.splitlines():
        if line.lstrip().startswith("```"):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        stripped = re.sub(r"`[^`]*`", "", line)
        for target in LINK_RE.findall(stripped):
            t = target.strip()
            if (
                not t
                or t.startswith(("#", "mailto:"))
                or "://" in t
                or any(c in t for c in ("<", "{", "*"))
            ):
                continue
            clean = t.split("#", 1)[0]
            if clean and not (skill_dir / clean).exists():
                errs.append(f"Broken relative link target: '{clean}'")
    return errs


def is_technical_span(span: str) -> bool:
    if len(span) < 2 or len(span) > 80:
        return False
    if "<" in span or ">" in span or "..." in span or span in {"foo", "bar", "baz", "example", "true", "false"}:
        return False
    has_punct = any(p in span for p in ("/", "_", "::", "--", "=", ":", ".")) or span.startswith(("$", "@"))
    has_camel_or_digit = any(c.isdigit() for c in span) or (
        any(c.isupper() for c in span) and any(c.islower() for c in span) and " " not in span
    )
    return (has_punct or has_camel_or_digit) and len(span.split()) <= 6


def extract_technical_literals(body: str) -> set[str]:
    lits: set[str] = set()
    for line in body.splitlines():
        if line.lstrip().startswith("```"):
            continue
        for span in re.findall(r"`([^`]+)`", line):
            s = span.strip()
            if is_technical_span(s):
                lits.add(s)
        for raw in line.split():
            tok = raw.strip("()[]{},;\"'`").rstrip(".")
            flag_tok = tok.split("=", 1)[0] if tok.startswith("--") else tok
            if (
                OCTAL_RE.match(tok)
                or PORT_RE.match(tok)
                or IPV4_RE.match(tok)
                or CLI_FLAG_RE.match(flag_tok)
                or (
                    tok.startswith(("/var/", "/home/", "/etc/", "/usr/", "/run/"))
                    and not any(c in tok for c in ("<", "*", "{"))
                )
            ):
                lits.add(flag_tok if CLI_FLAG_RE.match(flag_tok) and "=" in tok else tok)
    return lits


def load_package_text(skill_dir: pathlib.Path, main_txt: str) -> str:
    parts = [main_txt]
    for sub in ("references", "scripts", "examples", "resources"):
        d = skill_dir / sub
        if d.is_dir():
            for p in sorted(d.rglob("*")):
                if p.is_file():
                    try:
                        parts.append(p.read_text(encoding="utf-8"))
                    except UnicodeDecodeError:
                        pass
    return "\n".join(parts)


def read_git_head(sk: pathlib.Path) -> str | None:
    try:
        canon = sk.resolve()
        top = subprocess.run(
            ["git", "-C", str(canon.parent), "rev-parse", "--show-toplevel"],
            check=True, capture_output=True, text=True,
        ).stdout.strip()
        rel = canon.relative_to(pathlib.Path(top))
        res = subprocess.run(
            ["git", "-C", top, "show", f"HEAD:{rel.as_posix()}"],
            check=True, capture_output=True, text=True,
        )
        return res.stdout
    except (subprocess.CalledProcessError, ValueError, FileNotFoundError):
        return None


def audit_one(
    sk: pathlib.Path,
    telegraphic: bool,
    check_git: bool,
    diff_before_text: str | None,
):
    txt = sk.read_text(encoding="utf-8")
    lines = len(txt.splitlines())
    name, desc, body = parse_fm(txt)
    errs, warns = [], []

    if name is None:
        errs.append("Missing YAML frontmatter")
        name, desc = sk.parent.name, ""
    elif not name:
        errs.append("Missing 'name:' in frontmatter")
        name = sk.parent.name
    else:
        if not re.match(r"^[a-z0-9-]+$", name):
            errs.append(f"Frontmatter name '{name}' must be lowercase hyphenated")
        if sk.name == "SKILL.md" and name != sk.parent.name:
            errs.append(f"Frontmatter name '{name}' != directory '{sk.parent.name}' (causes silent routing/shadow bugs)")

    if name in BUILTIN:
        errs.append(f"Shadows built-in agy skill '{name}'")

    dc = len(desc)
    if dc == 0:
        errs.append("Missing 'description:' in frontmatter")
    elif dc > 380:
        errs.append(f"Tier-1 description {dc}c > 380c")
    elif dc > 260:
        warns.append(f"Tier-1 description {dc}c > 260c (target <=240c)")
    elif dc < 40:
        warns.append(f"Tier-1 description too short ({dc}c)")

    dlow = desc.lower()
    if desc and not any(k in dlow for k in ("when ", "trigger", "use to ", "use for ", "activate", "load ", "only for")):
        warns.append("Tier-1 description lacks explicit trigger ('Trigger ONLY when...')")
    if desc and not any(k in dlow for k in ("only", "never", "skip", "do not", "don't", "not for", "defer ")):
        warns.append("Tier-1 description lacks negative boundary (ONLY/never/skip)")

    btok = (len(body) + 3) // 4
    lwarn, twarn = (120, 1100) if telegraphic else (180, 1800)
    if lines > 300:
        errs.append(f"Tier-2 body {lines}L > 300L")
    elif lines > lwarn or btok > twarn:
        warns.append(f"Tier-2 body {lines}L (~{btok}t) exceeds {lwarn}L/{twarn}t")

    if telegraphic:
        clean = re.sub(r"```.*?```", "", body, flags=re.DOTALL).lower()
        hits = [f.strip() for f in FILLER if f in clean]
        if hits:
            warns.append(f"Conversational filler detected: {', '.join(hits)}")

    errs.extend(check_relative_links(body, sk.parent))

    before_src = diff_before_text if diff_before_text is not None else (read_git_head(sk) if check_git else None)
    if before_src is not None:
        _, _, before_body = parse_fm(before_src)
        pkg_after = load_package_text(sk.parent, txt)
        lost = sorted(lit for lit in extract_technical_literals(before_body) if lit not in pkg_after)
        if lost:
            preview = ", ".join(f"`{x}`" for x in lost[:12])
            extra = f" (+{len(lost) - 12} more)" if len(lost) > 12 else ""
            warns.append(
                f"Lossless guardrail: {len(lost)} technical literal(s) missing in SKILL.md + references/: {preview}{extra}"
            )

    return name or sk.parent.name, lines, dc, btok, errs, warns


def positive_trigger_keywords(desc: str) -> set[str]:
    positive = re.split(r";\s*(?:skip|never|do not|don't|defer)\b", desc.lower(), maxsplit=1)[0]
    tokens = re.findall(r"[a-z0-9][a-z0-9_-]{2,}", positive)
    return {t for t in tokens if t not in TRIGGER_STOPWORDS}


def validate_agy_hooks_file(hooks_path: pathlib.Path, label: str) -> list[str]:
    """Validate Antigravity hooks.json against official named-hook -> PascalCase-event schema."""
    errs: list[str] = []
    try:
        doc = json.loads(hooks_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        return [f"{label}: invalid JSON ({exc})"]
    if not isinstance(doc, dict) or not doc:
        return [f"{label}: top-level JSON value must be a non-empty object mapping '<hook-name>' -> event config"]

    # Agent Plugins 1.1.0 portable hooks.json (agy 1.6.1+):
    if doc.get("$schema") == PORTABLE_HOOKS_SCHEMA_1_1:
        hooks_map = doc.get("hooks")
        if not isinstance(hooks_map, dict):
            return [f"{label}: Agent Plugins 1.1.0 hooks.json requires a top-level 'hooks' object"]
        for top_key in doc:
            if top_key not in ("$schema", "hooks", "extensions"):
                errs.append(f"{label}: unexpected top-level key {top_key!r} in Agent Plugins 1.1.0 hooks.json")
        for ev, items in hooks_map.items():
            if ev not in PORTABLE_HOOK_EVENTS_1_1:
                errs.append(
                    f"{label}.hooks: unknown portable 1.1.0 event {ev!r} "
                    f"(valid: {', '.join(sorted(PORTABLE_HOOK_EVENTS_1_1))})"
                )
                continue
            if not isinstance(items, list):
                errs.append(f"{label}.hooks.{ev} must be a list of handlers")
                continue
            for idx, h in enumerate(items):
                ctx = f"{label}.hooks.{ev}[{idx}]"
                if not isinstance(h, dict):
                    errs.append(f"{ctx} must be a handler object")
                    continue
                cmd = h.get("command")
                if not isinstance(cmd, str) or not cmd.strip():
                    errs.append(f"{ctx}: missing non-empty 'command' string")
                if "args" in h and (not isinstance(h["args"], list) or not all(isinstance(x, str) for x in h["args"])):
                    errs.append(f"{ctx}: 'args' must be a list of strings")
                if "extensions" in h and not isinstance(h["extensions"], dict):
                    errs.append(f"{ctx}: 'extensions' must be an object")
                if "matcher" in h:
                    errs.append(f"{ctx}: portable 1.1.0 hooks do not support 'matcher'")
        return errs

    def check_handler(h: object, ctx: str) -> None:
        if not isinstance(h, dict):
            errs.append(f"{ctx} must be a handler object")
            return
        htype = h.get("type", "command")
        if htype != "command":
            errs.append(f"{ctx}: unsupported hook type {htype!r} (only 'command' is supported)")
        cmd = h.get("command")
        if not isinstance(cmd, str) or not cmd.strip():
            errs.append(f"{ctx}: missing non-empty 'command' string")
        timeout = h.get("timeout")
        if timeout is not None and (isinstance(timeout, bool) or not isinstance(timeout, int) or timeout <= 0):
            errs.append(f"{ctx}: 'timeout' must be a positive integer")

    for hook_name, spec in doc.items():
        if not isinstance(spec, dict):
            errs.append(f"{label}['{hook_name}']: must map to an event configuration object")
            continue
        if hook_name == "hooks" and any(k in AGY_ALL_HOOK_EVENTS for k in spec):
            errs.append(
                f"{label}: top-level 'hooks' wrapper detected; Antigravity maps top-level '<hook-name>' -> "
                f"{{'<Event>': [...]}}, not a Claude/Codex top-level 'hooks' key"
            )
            continue
        for key, val in spec.items():
            if key == "enabled":
                if not isinstance(val, bool):
                    errs.append(f"{label}['{hook_name}'].enabled must be a boolean")
                continue
            if key not in AGY_ALL_HOOK_EVENTS:
                errs.append(
                    f"{label}['{hook_name}']: unknown event {key!r} "
                    f"(valid: {', '.join(sorted(AGY_ALL_HOOK_EVENTS))})"
                )
                continue
            if not isinstance(val, list):
                errs.append(f"{label}['{hook_name}'].{key} must be a list")
                continue
            if key in AGY_GROUPED_HOOK_EVENTS:
                for idx, grp in enumerate(val):
                    ctx = f"{label}['{hook_name}'].{key}[{idx}]"
                    if not isinstance(grp, dict) or not isinstance(grp.get("hooks"), list) or not grp.get("hooks"):
                        errs.append(f"{ctx} requires a grouped object with a non-empty 'hooks' list")
                        continue
                    if "matcher" in grp and not isinstance(grp["matcher"], str):
                        errs.append(f"{ctx}.matcher must be a string")
                    for h_idx, h in enumerate(grp["hooks"]):
                        check_handler(h, f"{ctx}.hooks[{h_idx}]")
            else:
                for idx, h in enumerate(val):
                    ctx = f"{label}['{hook_name}'].{key}[{idx}]"
                    if isinstance(h, dict) and "hooks" in h and "command" not in h:
                        errs.append(f"{ctx}: {key} takes flat handler objects directly, not matcher/hooks groups")
                        continue
                    check_handler(h, ctx)
    return errs


def check_helper_scripts_compile(skills_dir: pathlib.Path) -> list[str]:
    errs: list[str] = []
    if not skills_dir.is_dir():
        return errs
    bash_bin = shutil.which("bash")
    for sub in sorted(skills_dir.iterdir()):
        sdir = sub / "scripts"
        if not (sub.is_dir() and sdir.is_dir()):
            continue
        for p in sorted(sdir.rglob("*")):
            if not p.is_file():
                continue
            if p.suffix == ".py":
                try:
                    compile(p.read_bytes(), str(p), "exec")
                except (SyntaxError, ValueError) as exc:
                    errs.append(f"{sub.name}: Python syntax error in '{p.name}': {exc}")
            elif p.suffix == ".sh" and bash_bin:
                res = subprocess.run([bash_bin, "-n", str(p)], capture_output=True, text=True, check=False)
                if res.returncode != 0:
                    msg = (res.stderr or "").strip().splitlines()
                    errs.append(f"{sub.name}: Bash syntax error in '{p.name}': {msg[0] if msg else 'syntax check failed'}")
    return errs


def resolve_skill_md_arg(p: pathlib.Path) -> pathlib.Path:
    return (p / "SKILL.md") if p.is_dir() else p


def run_verify_split(
    orig_arg: pathlib.Path,
    pub_arg: pathlib.Path,
    priv_arg: pathlib.Path,
    strict: bool,
    telegraphic: bool,
) -> int:
    orig_sk = resolve_skill_md_arg(orig_arg)
    pub_sk = resolve_skill_md_arg(pub_arg)
    priv_sk = resolve_skill_md_arg(priv_arg)
    for label, p in (("original", orig_sk), ("public", pub_sk), ("private", priv_sk)):
        if not p.is_file():
            print(f"audit_skill.py: --verify-split {label} skill file not found: {p}", file=sys.stderr)
            return 2

    pub_name, pub_lines, pub_dc, pub_btok, pub_errs, pub_warns = audit_one(pub_sk, telegraphic, False, None)
    priv_name, priv_lines, priv_dc, priv_btok, priv_errs, priv_warns = audit_one(priv_sk, telegraphic, False, None)

    split_errs: list[str] = []
    split_warns: list[str] = []
    if pub_name == priv_name:
        split_errs.append(
            f"Public and private skills share identical frontmatter name '{pub_name}' (one will shadow the other)"
        )

    _, pub_desc, _ = parse_fm(pub_sk.read_text(encoding="utf-8"))
    _, priv_desc, _ = parse_fm(priv_sk.read_text(encoding="utf-8"))
    s_pub = positive_trigger_keywords(pub_desc)
    s_priv = positive_trigger_keywords(priv_desc)
    if len(s_pub) >= 4 and len(s_priv) >= 4:
        inter = s_pub & s_priv
        union = s_pub | s_priv
        jacc = len(inter) / len(union) if union else 0.0
        if len(inter) >= 4 and jacc >= 0.55:
            split_warns.append(
                f"Router trigger overlap ({jacc:.0%}) between '{pub_name}' and '{priv_name}' on: "
                f"{', '.join(sorted(inter)[:6])} (narrow private description to repo/org-specific cues)"
            )

    _, _, orig_body = parse_fm(orig_sk.read_text(encoding="utf-8"))
    orig_lits = extract_technical_literals(orig_body)
    combined_after = (
        load_package_text(pub_sk.parent, pub_sk.read_text(encoding="utf-8"))
        + "\n"
        + load_package_text(priv_sk.parent, priv_sk.read_text(encoding="utf-8"))
    )
    missing = sorted(lit for lit in orig_lits if lit not in combined_after)
    if missing:
        preview = ", ".join(f"`{x}`" for x in missing[:12])
        extra = f" (+{len(missing) - 12} more)" if len(missing) > 12 else ""
        split_errs.append(
            f"Lossless split violation: {len(missing)} technical literal(s) from original skill missing across "
            f"'{pub_name}' + '{priv_name}': {preview}{extra}"
        )

    for nm, ln, dc, btok, es, ws in (
        (pub_name, pub_lines, pub_dc, pub_btok, pub_errs, pub_warns),
        (priv_name, priv_lines, priv_dc, priv_btok, priv_errs, priv_warns),
    ):
        st = "FAIL" if es else ("WARN" if ws else "PASS")
        print(f"{st} {nm:<26} {ln:>3}L (~{btok:>4}t) | {dc:>3}c desc")
        for e in es:
            print(f"  [ERROR] {e}")
        for w in ws:
            print(f"  [WARN] {w}")

    has_err = bool(pub_errs or priv_errs or split_errs)
    has_warn = bool(pub_warns or priv_warns or split_warns)
    for e in split_errs:
        print(f"  [ERROR] {e}")
    for w in split_warns:
        print(f"  [WARN] {w}")

    if not has_err and not (strict and has_warn):
        print(
            f"PASS verify-split: 100% lossless ({len(orig_lits)} technical literals preserved across "
            f"'{pub_name}' + '{priv_name}')"
        )
        return 0
    return 1


def run_doctor(workspace: pathlib.Path, strict: bool) -> int:
    root = workspace.resolve()
    local_dir = root / ".agents" / "skills"
    local_plugins_dir = root / ".agents" / "plugins"
    home_env = os.environ.get("HOME", "")
    global_dir = pathlib.Path(home_env) / ".gemini" / "config" / "skills" if home_env else None

    def is_model_invocable(raw_md: str) -> bool:
        m = re.match(r"^\ufeff?---\r?\n(.*?)\r?\n---", raw_md, re.DOTALL)
        if not m:
            return True
        for ln in m.group(1).splitlines():
            if re.match(r"^\s*disable-model-invocation\s*:\s*true\s*$", ln, re.IGNORECASE):
                return False
        return True

    active: list[tuple[str, str, str, pathlib.Path, bool, bool, bool]] = []
    seen_names: set[str] = set()

    if local_dir.is_dir():
        for sub in sorted(local_dir.iterdir()):
            sk = sub / "SKILL.md"
            if sub.is_dir() and sk.is_file():
                txt = sk.read_text(encoding="utf-8", errors="ignore")
                nm, desc, body = parse_fm(txt)
                eff_name = nm or sub.name
                seen_names.add(eff_name)
                managed = (sub / ".managed-skill").is_file() or any(
                    p.is_file() and p.name.startswith(".managed-by-") for p in sub.iterdir()
                )
                active.append((eff_name, desc, body, sk, True, managed, is_model_invocable(txt)))

    if local_plugins_dir.is_dir():
        for pdir in sorted(local_plugins_dir.iterdir()):
            if not pdir.is_dir() or not (pdir / "plugin.json").is_file():
                continue
            p_managed = any(p.is_file() and p.name.startswith(".managed-by-") for p in pdir.iterdir())
            pskills = pdir / "skills"
            if pskills.is_dir():
                for sub in sorted(pskills.iterdir()):
                    sk = sub / "SKILL.md"
                    if sub.is_dir() and sk.is_file():
                        txt = sk.read_text(encoding="utf-8", errors="ignore")
                        nm, desc, body = parse_fm(txt)
                        eff_name = nm or sub.name
                        if eff_name not in seen_names:
                            seen_names.add(eff_name)
                            active.append((eff_name, desc, body, sk, True, p_managed, is_model_invocable(txt)))

    if global_dir and global_dir.is_dir():
        for sub in sorted(global_dir.iterdir()):
            sk = sub / "SKILL.md"
            if sub.is_dir() and sk.is_file():
                txt = sk.read_text(encoding="utf-8", errors="ignore")
                nm, desc, body = parse_fm(txt)
                eff_name = nm or sub.name
                if eff_name not in seen_names:
                    seen_names.add(eff_name)
                    active.append((eff_name, desc, body, sk, False, False, is_model_invocable(txt)))

    errs: list[str] = []
    warns: list[str] = []

    # 1. Antigravity 20,000-token active customization & rules budget meter
    router_tokens = sum(
        ((len(nm) + len(desc) + 3) // 4) + 14
        for nm, desc, _b, _sk, _loc, _mg, inv in active
        if inv
    )
    pct = (router_tokens * 100.0) / AGY_CUSTOMIZATION_BUDGET_TOKENS
    if router_tokens > 19_000:
        errs.append(f"Active skill router budget {router_tokens}t / 20000t ({pct:.1f}%) risks immediate description eviction")
    elif router_tokens > 14_000:
        warns.append(f"Active skill router budget {router_tokens}t / 20000t ({pct:.1f}%) exceeds 70% threshold")

    rules_bytes = 0
    ws_agents_lines: set[str] = set()
    ws_agents = root / "AGENTS.md"
    if ws_agents.is_file():
        raw_agents = ws_agents.read_text(encoding="utf-8", errors="ignore")
        ws_bytes = len(raw_agents.encode("utf-8"))
        rules_bytes += ws_bytes
        if ws_bytes > 12_288:
            warns.append(f"Workspace AGENTS.md is {ws_bytes} bytes (>12 KB lean target)")
        for ln in raw_agents.splitlines():
            s = ln.strip()
            if len(s) >= 65 and s.startswith(("-", "*")):
                ws_agents_lines.add(s)

    if home_env:
        g_agents = pathlib.Path(home_env) / ".gemini" / "config" / "AGENTS.md"
        if g_agents.is_file():
            rules_bytes += g_agents.stat().st_size
    rules_tokens = (rules_bytes + 3) // 4
    if rules_tokens > 18_000:
        warns.append(f"Combined AGENTS.md rules ~{rules_tokens}t / {AGY_RULES_BUDGET_TOKENS}t approaches 20k ceiling")

    # 2. Dead workspace script / `.agents/skills/` path checks + AGENTS.md verbatim duplication
    for nm, _desc, body, sk, is_local, is_managed, _inv in active:
        if not is_local:
            continue
        checked_paths: set[str] = set()
        for m in AGENTS_PATH_RE.findall(body):
            rel = m.rstrip(".,;:)`'\"")
            if any(c in rel for c in ("<", ">", "*", "{")) or rel.endswith("/"):
                continue
            checked_paths.add(rel)
            if not (root / rel).exists():
                warns.append(f"{nm}: missing referenced skill asset '{rel}'")

        if not is_managed:
            for m in SCRIPT_REF_RE.findall(body):
                rel = m.rstrip(".,;:)`'\"")
                if rel in checked_paths or any(c in rel for c in ("<", ">", "*", "{")):
                    continue
                if not (root / rel).exists():
                    warns.append(f"{nm}: missing workspace script '{rel}' ({sk})")

        if ws_agents_lines:
            dups = [ln.strip() for ln in body.splitlines() if ln.strip() in ws_agents_lines]
            if len(dups) >= 2:
                warns.append(f"{nm}: {len(dups)} long directive bullets duplicate workspace AGENTS.md verbatim")

    # 2b. Helper script compile check (.py / .sh), hooks.json, custom agents & settings.json hygiene
    errs.extend(check_helper_scripts_compile(local_dir))
    if local_plugins_dir.is_dir():
        errs.extend(check_helper_scripts_compile(local_plugins_dir))
        for pdir in sorted(local_plugins_dir.iterdir()):
            phooks = pdir / "hooks.json"
            if pdir.is_dir() and phooks.is_file():
                errs.extend(validate_agy_hooks_file(phooks, f".agents/plugins/{pdir.name}/hooks.json"))
    ws_hooks = root / ".agents" / "hooks.json"
    if ws_hooks.is_file():
        errs.extend(validate_agy_hooks_file(ws_hooks, ".agents/hooks.json"))
    if home_env:
        g_hooks = pathlib.Path(home_env) / ".gemini" / "config" / "hooks.json"
        if g_hooks.is_file():
            errs.extend(validate_agy_hooks_file(g_hooks, "~/.gemini/config/hooks.json"))

    valid_tools = {
        "ask_question", "call_mcp_tool", "define_subagent", "edit_file", "finish",
        "generate_image", "invoke_subagent", "list_resources", "manage_subagents",
        "manage_task", "post_message", "read_board", "read_file", "read_resource",
        "run_command", "run_workflow", "schedule", "search_marketplace", "search_web",
        "send_message", "swarm", "swarm_wait", "update_steps", "write_file",
    }
    agent_dirs = [(root / ".agents" / "agents", ".agents/agents")]
    if home_env:
        agent_dirs.append((pathlib.Path(home_env) / ".gemini" / "config" / "agents", "~/.gemini/config/agents"))
    for adir, albl in agent_dirs:
        if not adir.is_dir():
            continue
        for entry in sorted(adir.iterdir()):
            md = entry if (entry.is_file() and entry.suffix == ".md") else (entry / "agent.md" if (entry.is_dir() and (entry / "agent.md").is_file()) else None)
            if md is None:
                continue
            raw_ag = md.read_text(encoding="utf-8", errors="ignore")
            ag_name, ag_desc, _ = parse_fm(raw_ag)
            rel_lbl = f"{albl}/{md.relative_to(adir)}"
            if not ag_name:
                errs.append(f"{rel_lbl}: missing required 'name' in frontmatter")
            if not ag_desc:
                errs.append(f"{rel_lbl}: missing required 'description' in frontmatter")
            m_fm = re.match(r"^\ufeff?---\r?\n(.*?)\r?\n---", raw_ag, re.DOTALL)
            if m_fm:
                yml = m_fm.group(1)
                tools_found: list[str] = []
                in_tools = False
                for ln in yml.splitlines():
                    t = ln.strip()
                    if in_tools:
                        if ln.startswith((" ", "\t")) and t.startswith("-"):
                            item = t[1:].strip().strip("\"'")
                            if item:
                                tools_found.append(item)
                            continue
                        if not ln.startswith((" ", "\t")):
                            in_tools = False
                    if t.startswith("tools:"):
                        v = t[6:].strip()
                        if not v:
                            in_tools = True
                        elif v.startswith("[") and v.endswith("]"):
                            tools_found.extend(x.strip().strip("\"'") for x in v[1:-1].split(",") if x.strip())
                for tf in tools_found:
                    if tf not in valid_tools and not tf.startswith(("mcp_", "browser_")):
                        errs.append(f"{rel_lbl}: unknown/retired tool '{tf}' in tools list (can hang subagents)")

    if home_env:
        cli_settings = pathlib.Path(home_env) / ".gemini" / "antigravity-cli" / "settings.json"
        if cli_settings.is_file():
            try:
                sdoc = json.loads(cli_settings.read_text(encoding="utf-8", errors="ignore"))
                allow_rules = (sdoc.get("permissions") or {}).get("allow") or []
                sec_re = re.compile(r"x-auth-key|authorization:\s*bearer\s+|cf_api_token=|api_key=|ghp_|github_pat_|sk-ant-|sk-proj-|AIzaSy", re.I)
                for idx, rule in enumerate(allow_rules):
                    if isinstance(rule, str) and sec_re.search(rule):
                        errs.append(f"~/.gemini/antigravity-cli/settings.json: permissions.allow[{idx}] contains an inline API key/token pattern")
            except (OSError, ValueError):
                pass

    # 3. Positive trigger keyword overlap / router collision check
    kw_sets = [(nm, positive_trigger_keywords(desc)) for nm, desc, *_ in active if desc]
    for idx, (n1, s1) in enumerate(kw_sets):
        if len(s1) < 4:
            continue
        for n2, s2 in kw_sets[idx + 1:]:
            if len(s2) < 4:
                continue
            inter = s1 & s2
            union = s1 | s2
            jacc = len(inter) / len(union) if union else 0.0
            if len(inter) >= 4 and jacc >= 0.55:
                shared = ", ".join(sorted(inter)[:6])
                warns.append(f"Router trigger overlap ({jacc:.0%}) between '{n1}' and '{n2}' on: {shared}")

    local_cnt = sum(1 for *_, loc, _, _ in active if loc)
    global_cnt = len(active) - local_cnt
    print(f"[skill-doctor] Workspace: {root}")
    print(f"  Active skills: {len(active)} ({local_cnt} workspace, {global_cnt} global)")
    print(f"  Tier-1 customization budget: ~{router_tokens} / {AGY_CUSTOMIZATION_BUDGET_TOKENS} tok ({pct:.1f}%)")
    print(f"  Combined AGENTS.md rules budget: ~{rules_tokens} / {AGY_RULES_BUDGET_TOKENS} tok ({rules_bytes} bytes)")
    for e in errs:
        print(f"  [ERROR] {e}")
    for w in warns:
        print(f"  [WARN] {w}")
    if not errs and not warns:
        print("  Status: HEALTHY (0 dead paths, scripts compile, hooks valid, 0 trigger collisions, budgets lean)")
    return 1 if (errs or (strict and warns)) else 0


def main() -> int:
    args = sys.argv[1:]
    strict = False
    telegraphic = False
    check_git = False
    doctor = False
    diff_before: pathlib.Path | None = None
    verify_split_args: tuple[pathlib.Path, pathlib.Path, pathlib.Path] | None = None
    paths: list[pathlib.Path] = []

    i = 0
    while i < len(args):
        a = args[i]
        if a == "--strict":
            strict = True
        elif a == "--telegraphic":
            telegraphic = True
        elif a == "--check-git":
            check_git = True
        elif a == "--doctor":
            doctor = True
        elif a == "--diff" and i + 1 < len(args):
            i += 1
            diff_before = pathlib.Path(args[i])
        elif a == "--verify-split":
            if i + 3 >= len(args):
                print(
                    "audit_skill.py: --verify-split requires 3 paths: <original.md> <public.md> <private.md>",
                    file=sys.stderr,
                )
                return 2
            verify_split_args = (
                pathlib.Path(args[i + 1]),
                pathlib.Path(args[i + 2]),
                pathlib.Path(args[i + 3]),
            )
            i += 3
        elif a in ("-h", "--help"):
            print(
                "Usage: audit_skill.py [--strict] [--telegraphic] [--check-git] [--diff <before.md>] "
                "[--verify-split <orig.md> <public.md> <private.md>] [--doctor [workspace]] [dir_or_SKILL.md...]"
            )
            return 0
        else:
            paths.append(pathlib.Path(a))
        i += 1

    if verify_split_args is not None:
        return run_verify_split(*verify_split_args, strict=strict, telegraphic=telegraphic)

    if doctor:
        ws = paths[0] if paths else pathlib.Path(".")
        return run_doctor(ws, strict)

    if not paths:
        paths = [pathlib.Path(".agents/skills")]
    if diff_before is not None and len(paths) != 1:
        print("audit_skill.py: --diff <before.md> requires exactly 1 target skill", file=sys.stderr)
        return 2

    diff_text = diff_before.read_text(encoding="utf-8") if diff_before is not None else None
    files: list[pathlib.Path] = []
    for p in paths:
        if p.is_file():
            files.append(p)
        elif (p / "SKILL.md").is_file():
            files.append(p / "SKILL.md")
        elif p.is_dir():
            files.extend(
                sorted(sub / "SKILL.md" for sub in p.iterdir() if sub.is_dir() and (sub / "SKILL.md").is_file())
            )

    bad = 0
    for f in files:
        name, lines, dc, btok, errs, warns = audit_one(f, telegraphic, check_git, diff_text)
        status = "FAIL" if errs else ("WARN" if warns else "PASS")
        if errs or (strict and warns):
            bad += 1
        print(f"{status} {name:<26} {lines:>3}L (~{btok:>4}t) | {dc:>3}c desc")
        for e in errs:
            print(f"  [ERROR] {e}")
        for w in warns:
            print(f"  [WARN] {w}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
