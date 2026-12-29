# Hybrid Compute vs. Code Mode: Theory, Literature, and Architecture

> **Summary:** Cloudflare's Code Mode, Anthropic's Programmatic Tool Calling, and Block's Goose Code Mode all confirm the same structural flaw we built `zing` and `papz` to solve: classic 1-tool-per-endpoint MCP burns massive turn-1 context on schemas and wastes LLM round-trips acting as a slow loop over raw data. Our **Hybrid Compute** model takes the next step. Instead of forcing the LLM to regenerate ad-hoc orchestration code on every session, we split agent work across three layers: pre-compiled zero-dependency Rust primitives (`zing`), sub-2 ms harness guardrails (`zing hook` + `trace-digest`), and hard-bounded embedded scripting (`papz` QuickJS-ng) only where dynamic state or trust boundaries justify it.

---

## 1. The Convergence: What the Industry and Literature Agree On

Between 2024 and late 2026, independent industry architectures and controlled academic benchmarks converged on four empirical facts about LLM tool use. All third-party metrics below are factual summaries of the authors' published papers and engineering posts, with full citations and source links in the [References](#references) section.

1. **Tool-schema sprawl poisons context before Turn 1.**
   - Cloudflare showed that exposing 2,500+ REST endpoints as individual MCP tools consumes roughly **1.17 million tokens** of upfront definitions. Collapsing them into two meta-tools (`search()` and `execute()` inside a V8 Dynamic Worker isolate) cut that footprint to **~1,000 tokens** (99.9% reduction).
   - **RAG-MCP** (Gan & Sun, May 2025, `arXiv:2505.03275`) found that semantic tool retrieval cuts prompt token overhead by **over 50%** and more than triples tool-selection accuracy on stress tests (13.6% to >43%) by removing distractor schemas.
   - **MCP Tool Descriptions Are Smelly!** (Hasan et al., Feb 2026, `arXiv:2602.14878`) audited **856 tools across 103 MCP servers** and found **97.1%** had structural defects (56% failed to clearly state their core purpose). Writing richer descriptions lifted median task success by **+5.85 percentage points**, yet increased execution steps by **+67.46%** and regressed **16.67%** of tasks due to prompt bloat. Static schema-per-endpoint MCP is trapped in a clarity-versus-tokens Catch-22.

2. **Intermediate outputs and long prefixes cause quadratic cost and context rot.**
   - **Context Rot** (Hong, Troynikov, & Huber, Chroma Research, Jul 2025) demonstrated that reasoning reliability degrades non-uniformly as input length and irrelevant distractors grow, long before hitting nominal context limits. Cleaning data at the ingestion boundary matters far more than buying a larger context window.
   - **Context Engineering for AI Agents** (Manus, 2025) established that **KV-cache hit rate** is the dominant cost and latency lever in multi-turn agent loops. Mutating tool schemas or prefixes mid-session invalidates the cache and triggers expensive cold prefills.

3. **Moving loops and filtering out of LLM turns works, up to a break-even point.**
   - **CodeAct** (Wang et al., ICML 2024, `arXiv:2402.01030`) showed that unified executable Python actions beat JSON/text tool calling by up to **+20% success rate** on complex multi-step tasks because loops, variables, and composition stay in code. It also warned that weaker code models degrade from syntax and state-tracking errors, and arbitrary execution adds heavy sandboxing requirements.
   - **Anthropic's Programmatic Tool Calling** cut billed input tokens by **~38%** on a 75-tool benchmark, while explicitly confirming our own break-even thesis: on simple 1 to 2 call sequential tasks (`tau2-bench`), programmatic code wrappers cost **~8% more** than direct calls.
   - **From Tool Orchestration to Code Execution (CE-MCP)** (Felendler et al., Feb 2026, `arXiv:2602.15945`) benchmarked Context-Coupled MCP against Context-Decoupled Code Execution across 10 MCP-Bench servers. CE-MCP kept context growth nearly constant instead of scaling linearly or exponentially with tool count and intermediate steps.

4. **The scaffolding and interface shape agent cost more than any single protocol.**
   - **The Scaffolding Matters More Than the Interface** (Forment et al., Aug 2026, `arXiv:2608.08654`) tested seven agent scaffoldings across five models. On a 27B model, cost varied **139x** across scaffoldings on the exact same task. CLI-only setups were **5.0x to 28x cheaper** than heavy-MCP setups on routine repo tasks, and failed runs wasted **12.9%** of MCP spend versus **2.2%** on CLI.
   - **MCP vs CLI for AI Agents** (Malik et al., Oct 2026, `arXiv:2610.30157`) concluded that "CLI vs. MCP" is a false dichotomy: CLI delivers a **2x to 5x** operational advantage on local developer workflows, while MCP with progressive disclosure is essential across multi-tenant trust boundaries (RBAC, scoped credentials, structured audit trails).
   - **Matched Capabilities, Different Behaviors (MICA)** (Shi, Pang, & Li, Oct 2026, `arXiv:2610.34298`) proved that exposing identical capabilities via MCP versus CLI caused structured trajectory divergence in **94.3% of 2,004 episodes**, showing that compact, unambiguous ergonomics directly govern agent reliability.

---

## 2. Head-to-Head: Cloudflare Code Mode vs. GTFO Hybrid Compute

Cloudflare's Code Mode (and Block Goose's Boa-based Code Mode) is a smart evolution of MCP for massive external APIs. Our **Hybrid Compute** architecture (`zing` + `papz` + harness hooks) is a broader local-first design built specifically for software engineering loops.

| Dimension | Cloudflare Code Mode (CE-MCP) | GTFO Hybrid Compute (`zing` + `papz`) |
| :--- | :--- | :--- |
| **Core thesis** | Replace 100s/1000s of MCP tools with `search()` + `execute()` over generated TypeScript | Use compiled native CLIs for recurring local work, harness hooks for context hygiene, and sandboxed scripting only where dynamic state or untrusted boundaries require it |
| **Execution model** | LLM writes fresh ad-hoc TypeScript on every session | **Recurring tasks:** fixed deterministic Rust subcommands (`zing`). **Dynamic browser flows:** embedded QuickJS-ng (`papz` `browser_run_code`) |
| **Startup and footprint** | V8 Dynamic Worker isolate per call (remote cloud or local V8 runtime) | `zing`: **1.6 MB**, 0 crates.io deps, **2.0 to 13 ms**, **2.1 MiB RSS**. `papz`: **6 to 7 MB**, **5.7 ms** cold start, **8.0 MB** idle RSS |
| **Codegen reliability tax** | Model must emit valid TS and handle edge cases every run; weaker models fail more often (`CodeAct` ICML 2024) | Zero codegen for `zing` commands (pass flags, get deterministic folded output). QuickJS codegen in `papz` reserved for multi-step DOM loops |
| **Security attack surface** | Expands into **16 attack classes across 5 phases** under MAESTRO (`arXiv:2602.15945`: exception-mediated injection, capability synthesis, sandbox escapes) | `zing` has zero `eval()` or script interpreter. `papz` QuickJS-ng enforces hard 32 MiB heap / 512 KiB stack caps, interrupt timeouts, zero host FS/net/env, and `--read-only` / `--allow-domains` on every `page.*` call |
| **Break-even on tiny tasks** | Wrapper codegen adds ~8% overhead on simple 1 to 2 step calls (Anthropic `tau2-bench`) | Explicit break-even discipline (Article VII): tiny files (`<=500L`) and fast checks bypass `zing` with 0 extra turns |
| **Harness and KV-cache control** | None (server-side MCP pattern only; blind to raw file dumps, build logs, or idle cache busts) | Sub-2 ms `zing hook` guards unbounded `>24 KB` code reads, `>20 KB` step logs, and `>36 KB` 15s parallel read bursts, folds verbose build output via `rtk`, and fires 0-token `user_markdown` `/compact` nudges; `zing trace-digest --fleet` profiles KV-cache busts |
| **Repeatability over time** | Re-writes similar glue scripts session after session | **Article III (3-Session Promotion Rule):** recurring pipelines surfaced by `trace-digest` get promoted into tested native commands |

---

## 3. Why Hybrid Compute Is Stronger as an End-to-End Agent Architecture

Code Mode optimizes **one narrow bottleneck**: how an agent talks to a sprawling remote API catalog over MCP. Hybrid Compute optimizes the **entire coding-agent lifecycle**, and four architectural advantages stand out in the literature:

1. **Compiled determinism beats regenerating glue code for recurring work.**
   In software engineering, 80% of mechanical loops repeat across every project: finding functions in large files, checking cross-repo callers, running parallel lint and test suites, auditing SQL migrations, scanning diffs for anti-patterns, and polling service readiness. Asking an LLM to write ad-hoc TypeScript or Python every time burns decode tokens, risks subtle bugs (especially on smaller or faster executor models), and adds script-runtime latency. A pre-compiled Rust binary (`zing`) finishes in **2.0 to 13 ms** at **2.1 MiB RSS** with identical output every time.
2. **Scaffolding guardrails protect the tokens Code Mode cannot touch.**
   `arXiv:2608.08654` proved scaffolding drives up to a **139x** cost swing, and Chroma's *Context Rot* plus Manus's KV-cache findings show that raw file dumps, verbose compiler logs, and mid-session cache invalidations dominate real token bills. Code Mode sits strictly inside an MCP server and cannot stop an agent from reading a 3,000-line source file raw or dumping 40 KB of `cargo test` output into turn 4. `zing hook` intercepts those at the harness boundary in `<2.2 ms` while keeping the prompt prefix byte-stable.
3. **Zero dynamic-code attack surface where none is needed.**
   `arXiv:2602.15945` cataloged 16 MAESTRO threat classes introduced whenever an agent runs dynamically generated code against capabilities. Keeping code intelligence, diffs, builds, and static audits inside fixed-argument Rust subcommands eliminates code-injection and capability-synthesis vectors on the local filesystem. Where dynamic scripting *is* needed (driving untrusted web pages in `papz`), we isolate it inside a hard-bounded QuickJS-ng VM with explicit per-op policy enforcement.
4. **Local-first speed with zero cloud or Node.js dependency.**
   Cloudflare's Code Mode shines inside Cloudflare's edge V8 Workers fleet, and Block Goose embeds the Rust Boa engine. Both `zing` (zero external crates) and `papz` (single native binary with embedded QuickJS-ng, 158x faster cold start and 16.5x less idle RAM than Node `@playwright/mcp`) run completely offline on a Raspberry Pi, laptop, or CI runner with millisecond startup.

---

## 4. Honest Trade-Offs: Where Code Mode Still Has an Edge (and How We Close the Gap)

To keep our engineering honest, we measured where Cloudflare's Code Mode and CE-MCP had an edge over our initial `v0.1.0` implementations:

1. **`papz` still pays a heavy turn-1 MCP schema tax when tools are mounted directly.**
   Measuring `papz`'s own `tools/list` JSON-RPC response on live builds:
   - Default `core` capability group (currently always enabled): **33 tools, 17,848 bytes (~4,462 tokens)**.
   - Full capability set (`storage,pdf,network,vision,testing,devtools,script`): **85 tools, 42,080 bytes (~10,520 tokens)**.
   We already built the hard part (the sandboxed QuickJS-ng `browser_run_code` engine), yet `script` is opt-in on top of the 33 `core` tools instead of offering a 2-tool Code Mode profile that hides the rest of the catalog.
2. **Multi-step discovery-into-extraction chains previously cost an extra turn in `zing`.**
   In our candid 4-language A/B benchmark ([BENCHMARKS.md](../BENCHMARKS.md)), `v0.1.0` Hybrid `zing` cut `read_file` bytes on `curl` by **37.4%**, yet still used 10 separate `zing` calls across two turns (4x `zing map` on Turn 2, then 4x `zing slice` on Turn 3), emitting 25.8 KB of command output. On Go `gitleaks`, 5 parallel `read_file` calls each slipped under the single-file read guard (43.2 KB combined). We closed both gaps directly in `zing` (Section 5) with `--slice` extraction, declarative parallel `zing batch`, and cumulative burst read budgeting in `zing hook`.
3. **Ad-hoc external REST APIs still belong to Code Mode.**
   For a 2,500-endpoint cloud API that an agent touches once a month (DNS records, WAF rules, billing exports), promoting every permutation into a static Rust CLI makes no sense. Cloudflare's `search()` + `execute()` pattern is legitimately better for sprawling, infrequently combined external APIs.

---

## 5. What We Took From Code Mode (Shipped in `zing` and `papz`)

### Shipped in `zing` (Zero-Dep Rust Local Accelerator)
1. **Single-turn discovery + extraction (`zing map --slice` and `zing impact --slice`):** Collapses the 2-turn `map -> slice` and `impact -> read_file` loop into one bounded Rust call with a strict default output budget (`--max-bytes 4096`), deduplicated line-numbered enclosing symbol bodies, and automatic fallback windows when an enclosing function exceeds 60 lines.
2. **Declarative one-shot batching (`zing batch`):** Accepts read-only `zing` queries (`map`, `slice`, `impact`, `diff-context`, `snap`) as positional args, via `--file`, or newline-delimited on stdin, runs them concurrently in-process via `std::thread::scope`, and folds all output under a single fair-share `--max-bytes 8192` ceiling (small items keep 100%; oversized items split the remainder at line boundaries). This captures Code Mode's "one round-trip for multi-step read plans" win with **zero** script interpreter, **zero** shell eval, **zero** external crates, and **zero** MAESTRO codegen risk.
3. **Cumulative read-burst budgeting in `zing hook`:** Alongside the single-file `>24 KB` code guard and `>20 KB` step-log guard, `zing hook pre-tool-use` now tracks unbounded code reads across a rolling 15-second window (`ZING_READ_BURST_BYTES`, default `36 KB`). Parallel mid-size `read_file` bursts trip once with a compact symbol map and suggestion to use bounded reads, `zing map --slice`, or `zing batch`, while retrying the same path always passes.
4. **Zero embedded JS/Python VMs in `zing`:** `zing` stays 0-dependency offline Rust. Ad-hoc local orchestration belongs to the agent harness's native workflow runner or shell when a task is truly one-off.

### Shipped in `papz` (Native Rust Browser MCP + QA CLI)
1. **Opt-in 2-tool Code Mode profile (`--mode code` / `--caps code-only` / `PAPZ_MODE=code`):** Disables the Classic 33-to-87-tool schema array and exposes just **two meta-tools** (`1,523` bytes / `~381` tokens total, a **96.5% reduction** from `42,907` bytes across all 87 tools):
   - `browser_api_search` (zero-LLM-cost local search over all 24 `page.*` methods, signatures, categories, and `--read-only` awareness).
   - `browser_run_code` (embedded QuickJS-ng sandbox with 32 MiB heap cap, 512 KiB stack cap, interrupt timeouts, and zero host FS/net).
   Full `@playwright/mcp` Classic compatibility stays the default (`--mode classic`) so drop-in configs never break.
2. **Expanded `page.*` inside `src/script.rs` to 24 async methods:** Added `snapshotDiff()`, `auditA11y()`, `auditLayout()`, `annotate()`, `waitFor()`, `pressKey()`, `selectOption()`, `resize()`, `tabs()`, `consoleMessages()`, `networkRequests()`, and `close()` alongside the original 12 methods, letting an agent execute a full login + form + multi-viewport layout + WCAG contrast + console/network QA sweep in **1 MCP round-trip**.
3. **MAESTRO hardening (`src/security.rs`, `src/script.rs`, `src/tools/script.rs`):** Enforces a default 8 KB output cap (`maxBytes = 8192`) with safe `outputDir` JSON spillback and wraps page-originated or script-thrown exceptions inside `[UNTRUSTED_PAGE_EXCEPTION ...]` markers after stripping control characters and truncating length, mitigating the exception-mediated prompt-injection vector flagged by `arXiv:2602.15945`.
4. **Head-to-head Classic MCP vs. `papz --mode code` benchmark (live Chromium, Raspberry Pi 5 `aarch64`):** On the identical 15-step QA sweep, `--mode code` cut Turn-1 `tools/list` schema from `42,907` B (87 tools) / `21,929` B (`--caps testing`, 40 tools) down to `1,523` B (2 tools), collapsed `15` MCP round-trips down to `1` (`2` with cold `browser_api_search`), shrank returned output from `4,777` B to `352` B (**92.6% smaller**), and lowered driver + browser wall time from `441.1 ms` to `235.4 ms` (**1.87x faster**, before counting the 14 eliminated LLM inference turns). Full tables live in `papz/BENCHMARKS.md`.

---

## References

- Wang, X., Chen, Y., Yuan, L., Zhang, Y., Li, Y., Peng, H., & Ji, H. (2024). *Executable Code Actions Elicit Better LLM Agents (CodeAct)*. ICML 2024. [arXiv:2402.01030](https://arxiv.org/abs/2402.01030)
- Gan, T., & Sun, Q. (2025). *RAG-MCP: Mitigating Prompt Bloat in LLM Tool Selection via Retrieval-Augmented Generation*. [arXiv:2505.03275](https://arxiv.org/abs/2505.03275)
- Hong, K., Troynikov, A., & Huber, J. (2025). *Context Rot: How Increasing Input Tokens Impacts LLM Performance*. Chroma Research. [research.trychroma.com/context-rot](https://research.trychroma.com/context-rot)
- Manus Engineering (2025). *Context Engineering for AI Agents: Lessons from Building Manus*. [manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus](https://manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus)
- Varda, K., & Pai, S. (2025, 2026). *Code Mode: The Better Way to Use MCP* ([blog.cloudflare.com/code-mode](https://blog.cloudflare.com/code-mode/)) and *Code Mode: Give Agents an Entire API in 1,000 Tokens* ([blog.cloudflare.com/code-mode-mcp](https://blog.cloudflare.com/code-mode-mcp/)). Cloudflare Engineering Blog.
- Anthropic Engineering (2025, 2026). *Code Execution with MCP* ([anthropic.com/engineering/code-execution-with-mcp](https://www.anthropic.com/engineering/code-execution-with-mcp)) and *Introducing Advanced Tool Use* ([anthropic.com/engineering/advanced-tool-use](https://www.anthropic.com/engineering/advanced-tool-use)).
- Block / Goose Engineering (2025, 2026). *Code Mode Architecture (Boa Embedded JavaScript Engine)*. [block.github.io/goose](https://block.github.io/goose/)
- Hasan, M. M., Li, H., Rajbahadur, G. K., Adams, B., & Hassan, A. E. (2026). *Model Context Protocol (MCP) Tool Descriptions Are Smelly! Towards Improving AI Agent Efficiency with Augmented MCP Tool Descriptions*. [arXiv:2602.14878](https://arxiv.org/abs/2602.14878)
- Felendler, Y., Gandhi, P. A., Habler, I., Elovici, Y., & Shabtai, A. (2026). *From Tool Orchestration to Code Execution: A Study of MCP Design Choices*. [arXiv:2602.15945](https://arxiv.org/abs/2602.15945)
- Forment, M. A., Guerrero, M. J. C., Garcia-Penalvo, F. J., & Pereira, J. (2026). *The Scaffolding Matters More Than the Interface: A Controlled Comparison of MCP and CLI Tool Use Across Seven Agent Scaffoldings, Five Language Models, and One Software Task*. [arXiv:2608.08654](https://arxiv.org/abs/2608.08654)
- Malik, A., et al. (2026). *MCP vs CLI for AI Agents: A Comparative Analysis of Tool Integration Strategies for Autonomous Systems*. [arXiv:2610.30157](https://arxiv.org/abs/2610.30157)
- Shi, Z., Pang, L., & Li, Y. (2026). *Matched Capabilities, Different Behaviors: A Controlled Study of MCP and CLI Interfaces for Language Agents (MICA / DART)*. [arXiv:2610.34298](https://arxiv.org/abs/2610.34298)
