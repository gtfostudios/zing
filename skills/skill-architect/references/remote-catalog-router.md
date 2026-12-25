# Remote Catalog Router Pattern (Zero-Bloat Scaling >30 Skills)

Use this clean-room pattern only when a skill catalog grows large enough (>30 skills) that shipping every `description` upfront threatens the 20,000-token customization budget.

## Security & Hygiene Rules
1. **Fetch byte-exactly into a disposable temp dir** with guaranteed cleanup (`trap 'rm -rf "$d"' EXIT HUP INT TERM`).
2. **Never disable TLS verification** (no `curl -k`, `--insecure`, or certificate callback overrides). A TLS error is a final failure — stop immediately.
3. **Validate structure before trusting**: Require non-empty valid JSON containing the expected catalog array before reading entries; reject HTML error pages or malformed payloads.
4. **Filter once, shortlist `<=3`**: Narrow the index in one command (`jq`), read descriptions (including `"Don't use"` exclusions), and fetch **only** the `<=3` exact matches.
5. **No relative path traversal**: Skip any relative link containing `..` or pointing to another host, and never pipe fetched content into a shell interpreter.

## Retrieval Honesty Contract (External Docs / APIs)
- A response arriving is not automatically a valid answer: HTTP `401`, `403`, `429`, timeouts, or empty result sets count as **failed lookups**.
- On `429` quota exhaustion against a QA endpoint, retry once using a focused 2–5 keyword search endpoint before giving up.
- If lookup still fails, state plainly that retrieval failed — **never** present recalled memory as a retrieved/verified result.
