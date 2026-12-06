# kuma-rs

[![CI](https://github.com/rm-rf-enjoyer163/kuma-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/rm-rf-enjoyer163/kuma-rs/actions/workflows/ci.yml)
[![Live Preview](https://img.shields.io/badge/Live_Preview-Status_Page-111111.svg)](https://rm-rf-enjoyer163.github.io/kuma-rs/)
[![Release](https://img.shields.io/github/v/release/rm-rf-enjoyer163/kuma-rs?color=111111&label=release)](https://github.com/rm-rf-enjoyer163/kuma-rs/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-111111.svg)](LICENSE)

**Ultra-lightweight Uptime Kuma alternative rewritten in Rust — single native binary using <5 MB RAM vs ~400 MB Node.js.**

Built for low-RAM VPS servers, homelabs, and CI pipelines: drop one binary and a 20-line `monitors.toml`, and get HTTP/HTTPS/TCP monitoring, a monochrome 90-bar Status Page, p50/p95 latency tracking, embeddable SVG uptime badges, JSONL history logging, and Discord/Slack/generic webhook alerts — with zero Docker, zero Node.js, and zero OpenSSL dependencies (`rustls`).

**[Open the Interactive Status Page Preview →](https://rm-rf-enjoyer163.github.io/kuma-rs/)**

![kuma-rs monochrome status page](docs/preview.png)

## Why kuma-rs?

| | **kuma-rs (Rust)** | **Uptime Kuma (Node.js)** |
| --- | --- | --- |
| **Idle Memory** | **~4 MB RAM** | ~300 – 500 MB RAM |
| **Install Footprint** | **Single native binary** | Node.js + npm + Docker (~450 MB image) |
| **Config Style** | **Git-friendly `monitors.toml`** | Stateful SQLite click-ops |
| **CI One-Shot Check** | **`kuma-rs check --exit-code`** | Daemon only |
| **Live SVG Badges** | **`/api/monitors/<id>/badge.svg`** | Included |

## Quick Start

### Option A — Prebuilt Native Binary (Windows / macOS / Linux)

Download from **[GitHub Releases](https://github.com/rm-rf-enjoyer163/kuma-rs/releases)** (`kuma-rs-windows-x86_64.exe`, `kuma-rs-macos-aarch64.tar.gz`, `kuma-rs-linux-x86_64.tar.gz`).

### Option B — Cargo

```bash
cargo install --git https://github.com/rm-rf-enjoyer163/kuma-rs
```

### Option C — AI Agent Skill

```bash
npx skills add rm-rf-enjoyer163/kuma-rs
```

## Usage

```bash
# 1. Create a starter monitors.toml
kuma-rs init

# 2. Launch background monitoring + monochrome Status Page on http://127.0.0.1:3001
kuma-rs serve monitors.toml --data history.jsonl

# Or test immediately with bundled sample monitors
kuma-rs serve --demo

# 3. One-shot parallel CI check (returns exit code 2 if any monitor is DOWN)
kuma-rs check monitors.toml --exit-code

# 4. Benchmark local HTTP probe throughput
kuma-rs benchmark --checks 200
```

## License

MIT
