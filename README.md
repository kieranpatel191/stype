<p align="center">
  <img src="openless-all/app/src-tauri/icons/128x128@2x.png" alt="Stype" width="144" />
</p>

<h1 align="center">Stype</h1>

<p align="center">
  <strong>Local-first AI Voice Input &amp; Desktop Productivity Suite for macOS &amp; Windows (v1.4.0).</strong><br/>
  Press one global hotkey, speak naturally, and insert context-aware, self-learning polished text straight at your cursor.
</p>

<p align="center">
  <a href="https://stype.sopc.club"><strong>🌐 Official Website &amp; Notarized Download — stype.sopc.club</strong></a>
  &nbsp;·&nbsp;
  <a href="docs/README.md"><strong>📚 Documentation Hub (PRD / HLD / Dev &amp; Rollback)</strong></a>
  &nbsp;·&nbsp;
  <a href="README.zh.md">中文文档</a>
</p>

<p align="center">
  <img alt="version" src="https://img.shields.io/badge/Stype-v1.4.0_Phase_4-1e3ba5?style=flat-square" />
  <img alt="license" src="https://img.shields.io/badge/License-MIT-2f855a?style=flat-square" />
  <img alt="macOS" src="https://img.shields.io/badge/macOS-12%2B_(Notarized)-1f425f?style=flat-square" />
  <img alt="Windows" src="https://img.shields.io/badge/Windows-10%2B_(TSF_IME)-0078d4?style=flat-square" />
  <img alt="Tauri" src="https://img.shields.io/badge/Tauri-2-24c8db?style=flat-square" />
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2021-ce422b?style=flat-square" />
</p>

---

## 1. Overview

**Stype** is a clean-room MIT evolution of the open-source OpenLess (`1.3.x` MIT) voice-input foundation, engineered for speed-of-thought dictation, automatic scene routing, local style learning, and lossless cursor insertion across any desktop app (Cursor, Claude, Codex, Antigravity, Terminal, Figma, Notion, Slack, WeChat, Mail).

### Core Product Invariants
- **Zero Lost Words**: Missing/unreachable cloud LLMs degrade silently to raw transcripts; blocked target fields fall back to clipboard (`CopiedFallback`) so dictated speech is never lost.
- **Speed of Thought & Rapid Back-to-Back FIFO**: Clean `≤ 6`-character phrases bypass cloud roundtrips; pressing the hotkey while the previous utterance is still polishing immediately starts the next recording and inserts results in strict FIFO order.
- **Local-First Privacy**: API keys live exclusively in the OS Keychain (`com.openless.app`); pre-existing clipboard contents are never uploaded; newly copied text during recording is locally redacted for secrets; password fields (`AXSecureTextField`) are strictly skipped.

---

## 2. Progressive-Disclosure Documentation Hub

All engineering, product, and operational documents are organized into four progressive layers:

| Layer | Document | Scope |
|---|---|---|
| **L0 Hub** | **[`docs/README.md`](docs/README.md)** · [`HANDOFF.md`](HANDOFF.md) | 30-second role-based navigation & source-of-truth rules |
| **L1 Specs** | **[`docs/system/PRD.md`](docs/system/PRD.md)** · **[`docs/system/HLD.md`](docs/system/HLD.md)** · [`architecture.md`](architecture.md) | Product requirements, 6-WebView host architecture, state machines & structural upgrade roadmap |
| **L2 Dev** | **[`docs/system/DEVELOPER_GUIDE.md`](docs/system/DEVELOPER_GUIDE.md)** · [`AGENTS.md`](AGENTS.md) | Native dependencies, Rust/TS module directory, IPC/CLI surfaces & 10 mandatory quality gates |
| **L3 Ops** | **[`docs/system/PROGRESS_AND_ITERATION_LOG.md`](docs/system/PROGRESS_AND_ITERATION_LOG.md)** · **[`docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md`](docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md)** | Milestone changelog, verified offline rollback vault & [`ARCHIVE_INDEX.md`](docs/system/ARCHIVE_INDEX.md) |

---

## 3. What Ships in Stype v1.4.0 (Phase 4 Baseline)

- **Lossless Cursor Insertion & Screenshot Protection**: Verified zero-clipboard `AXSelectedText` direct write on macOS native controls, lossless multi-UTI `NSPasteboard` snapshot/restore on Electron/browsers, automatic preservation of screenshots captured mid-recording, and Windows x86/x64 TSF `OpenLessIme.dll` injection.
- **StylePacks & Scene Recognition (`AppCatalog`)**: 4 core modes + 8 built-in expert packs (Coding Agent Brief, Web Design, Product PRD, VFX, Film, Social Reply, Fashion, Brand Ops), 6-category 46-app `AppCatalog` with triggerless app-bound routing, single-utterance mid-recording bypass, and deterministic `format-only repair`.
- **StyleMemory 2.0 & Live Clipboard Anchor**: Zero-LLM local LCS diff learning from both inline `ResultCard` / `History` edits and an 8-second post-insertion macOS Accessibility focus observer, plus Byte-0 static system-prompt alignment for high LLM Prefix KV-Cache hit rates.
- **Speed & Proxy Smart Doctor**: Detects system proxies, Clash/Surge TUN interfaces, Fake-IP (`198.18.0.0/15`), and `redir-host` TUN hijacking via macOS `IP_BOUND_IF` physical NIC RTT probes, alongside live LLM TTFT/reasoning token detection and 4-stage P50/P90 latency waterfalls.
- **Desktop Suite**: Dedicated Translation hotkey, 3-tier Selection Voice QA (`Cmd/Ctrl+Shift+;`), Multi-turn Tool-Calling Voice Assistant, bundled offline `MeloTTS` (`sherpa-onnx`) read-aloud, and freeze-screen Screenshot Annotation.

---

## 4. Quick Build & Verification

```bash
export SHERPA_ONNX_ARCHIVE_DIR="$PWD/build-deps/sherpa-onnx-archives"
cd openless-all/app
npm ci

npm run build
RUSTFLAGS="-D warnings" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib
INSTALL=0 ./scripts/build-mac.sh
```

See **[`docs/system/DEVELOPER_GUIDE.md`](docs/system/DEVELOPER_GUIDE.md)** for full environment setup and the 10 mandatory verification gates.

## 5. License & Attribution

Released under the **MIT License** ([`LICENSE`](LICENSE)). Built upon the MIT-licensed OpenLess `1.3.x` foundation with gratitude to the original open-source authors and contributors; evolved independently as a clean-room MIT codebase.
