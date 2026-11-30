# CLAUDE.md

This file provides guidance to Claude Code (`claude.ai/code`) when working in this repository.

## 1. Single Source of Truth (Zero-Drift Routing)

Current baseline: **Stype v1.4.0 (`v1.4.0-phase4-milestone`, 2026-11-30)**.

To prevent instructions from drifting across agent configs, all repository architecture, build commands, module rules, privacy redlines, and Windows CI guardrails are maintained canonically in **[`AGENTS.md`](AGENTS.md)** and the **4-Layer Progressive-Disclosure Documentation Hub**:

1. **[`AGENTS.md`](AGENTS.md)** — Mandatory build/test commands, module boundaries, frozen IDs (`com.openless.app`, `dictionary.json`), macOS `CGEventTap` / focus rules, and Windows CI redlines.
2. **[`docs/README.md`](docs/README.md)** — 30-second role-based documentation router.
3. **[`docs/system/PRD.md`](docs/system/PRD.md)** — Product invariants & specifications across all 8 capability domains.
4. **[`docs/system/HLD.md`](docs/system/HLD.md)** — 6-WebView Tauri 2 host topology, Dictation/FIFO/QA/Assistant state machines, leaf-module graph, and **Section 7: Major Structural Upgrade Roadmap & Hotspots**.
5. **[`docs/system/DEVELOPER_GUIDE.md`](docs/system/DEVELOPER_GUIDE.md)** & **[`docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md`](docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md)** — IPC/CLI maps, 10 quality gates, and 1-command rollback instructions.

Always read [`AGENTS.md`](AGENTS.md) and [`docs/system/HLD.md`](docs/system/HLD.md) before modifying code.

---

## 2. Quick Verification Checklist (Run in `openless-all/app/`)

```bash
export SHERPA_ONNX_ARCHIVE_DIR="$PWD/build-deps/sherpa-onnx-archives"
cd openless-all/app

# TypeScript + Vite multi-window bundle check
npm run build

# Rust zero-warning unit & backend contract tests
RUSTFLAGS="-D warnings" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib
cargo test --manifest-path src-tauri/backend-tests/Cargo.toml

# Static contracts, i18n, privacy & git hygiene gates
npm run check:i18n-visible-copy
npm run check:privacy-logs
npm run check:phase23-static-contracts
npm run check:worktree-hygiene
```

---

## 3. Claude Code Sub-Agent Research Routing (调研先于编码)

When touching third-party HTTP APIs (ASR / LLM endpoints), unfamiliar Rust crates / npm packages, or OS frameworks (`ApplicationServices`, `CoreFoundation`, `Security`, `Win32`), follow [`AGENTS.md` §6](AGENTS.md) using this tool priority:

1. **Existing repo call sites first**: Search `openless-all/app/src-tauri/src/` with `Grep` / `Read` and verify exact locked crate versions in `Cargo.lock` / `package-lock.json`.
2. **Context7 MCP / `documentation-lookup` skill**: Resolve version-matched official library docs first when available.
3. **Read-only research sub-agent (`general-purpose`)**: One service per sub-agent; return concise structured signatures, minimal examples (`<= 20` lines), version compatibility notes, and failure modes — never paste raw documentation walls into the main context.
4. **Direct cross-check**: Verify at least one critical endpoint/header/signature directly via `WebFetch` against official vendor docs before writing production code.
