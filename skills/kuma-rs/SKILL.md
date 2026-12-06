---
name: kuma-rs
description: Monitor HTTP/HTTPS endpoints and TCP services, run one-shot CI health checks, or launch a lightweight monochrome Status Page using the single-binary Rust kuma-rs CLI (<5 MB RAM alternative to Uptime Kuma). Use when the user asks to set up uptime monitoring, verify service endpoints, or generate monitors.toml configs.
license: MIT
metadata:
  version: "1.0.0"
  author: "rm-rf-enjoyer163"
  repository: "https://github.com/rm-rf-enjoyer163/kuma-rs"
---

# kuma-rs — Lightweight Rust Uptime Monitor

## Step 1 — Resolve Binary
```bash
node skills/kuma-rs/scripts/ensure-binary.mjs
```

## Step 2 — Run Checks or Launch Status Page
```bash
# Generate starter monitors.toml
kuma-rs init

# Run one-shot parallel health check (exits 2 if any endpoint is down)
kuma-rs check monitors.toml --exit-code

# Launch background monitoring + monochrome Status Page + SVG uptime badges
kuma-rs serve monitors.toml --port 3001 --data history.jsonl
```
