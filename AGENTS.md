# AGENTS.md

This file provides authoritative engineering guidance to AI coding agents (Codex, Antigravity, Claude Code, Cursor) when working in this repository.

## 0. Progressive-Disclosure Documentation Entry (Read First)

Current engineering baseline: **Stype v1.4.0 (Phase 4 Milestone · Git Tag `v1.4.0-phase4-milestone` · 2026-11-30)**.

Before changing product behavior, state transitions, or module boundaries, navigate via the **4-Layer Documentation Hub**:
- **L0 Master Hub**: [`docs/README.md`](docs/README.md) & [`HANDOFF.md`](HANDOFF.md)
- **L1 Product & System Blueprint**: [`docs/system/PRD.md`](docs/system/PRD.md), [`docs/system/HLD.md`](docs/system/HLD.md) (full architecture + structural upgrade roadmap), and [`architecture.md`](architecture.md) (100-line quick overview)
- **L2 Developer & Gate Handbook**: [`docs/system/DEVELOPER_GUIDE.md`](docs/system/DEVELOPER_GUIDE.md)
- **L3 Progress, Rollback & Historical Archive**: [`docs/system/PROGRESS_AND_ITERATION_LOG.md`](docs/system/PROGRESS_AND_ITERATION_LOG.md), [`docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md`](docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md), and [`docs/system/ARCHIVE_INDEX.md`](docs/system/ARCHIVE_INDEX.md)

## 1. Project & Clean-Room License Boundary

**Stype** (official site: `https://stype.sopc.club`) is a local-first menu-bar/tray AI voice-input & desktop productivity suite forked from MIT-licensed OpenLess `1.3.x`.
- **Clean-Room MIT Rule**: Upstream OpenLess relicensed to `AGPL-3.0` starting in `v2.0.0`. Never copy, cherry-pick, or port code, SQLite schemas, or UI implementations from upstream `v2.0+`. All Stype evolutions are clean-room MIT implementations.
- **Active Codebase**: `openless-all/app/` (**Tauri 2 + Rust backend + React 18 / TypeScript frontend**), targeting macOS 12+ and Windows 10+. Official static website source lives at `website/`.
- **Design Reference**: `openless-all/design_handoff_openless/*.jsx` is visual reference only and is never imported at runtime.

## 2. Build, Run, and Mandatory Quality Gates

```bash
export SHERPA_ONNX_ARCHIVE_DIR="$PWD/build-deps/sherpa-onnx-archives"
cd "openless-all/app"
npm ci

# Dev: Vite at :1420 + Tauri shell (quit installed /Applications/Stype.app first due to single-instance lock)
npm run tauri dev

# Build signed macOS Stype.app + DMG WITHOUT overwriting /Applications or resetting TCC
INSTALL=0 ./scripts/build-mac.sh

# Default ./scripts/build-mac.sh installs to /Applications/Stype.app AND resets TCC permissions!
# To upgrade /Applications/Stype.app in-place while preserving TCC & Keychain:
# pkill -x openless || true && ditto src-tauri/target/release/bundle/macos/Stype.app /Applications/Stype.app

# Frontend TS + Vite multi-window chunk build
npm run build

# Rust zero-warning check & unit/integration test suites
RUSTFLAGS="-D warnings" cargo test --locked --manifest-path src-tauri/Cargo.toml --lib
cargo test --manifest-path src-tauri/backend-tests/Cargo.toml
```

Generated macOS artifacts:
- `openless-all/app/src-tauri/target/release/bundle/macos/Stype.app`
- `openless-all/app/src-tauri/target/release/bundle/dmg/Stype_<version>_aarch64.dmg`

Logs: `~/Library/Logs/OpenLess/openless.log` (macOS) / `%LOCALAPPDATA%\OpenLess\Logs\openless.log` (Windows).

Before committing, verify relevant gates in `openless-all/app/`:
`npm run check:i18n-visible-copy`, `npm run check:privacy-logs`, `npm run check:scene-recognition-router`, `npm run check:style-pack-archive-compat`, `npm run check:recommendations`, `npm run check:phase23-static-contracts`, and `npm run check:worktree-hygiene`.

## 3. Architecture & Core Invariants

`coordinator::Coordinator` is the **single owner of all runtime session state** — main dictation (`Idle → Starting → Listening → Processing → Inserting`), rapid back-to-back background queue (`FinalizeOrderGuard`), Selection QA (`coordinator/qa.rs`), and Voice Assistant (`coordinator/assistant_panel.rs`).

```text
Rust (openless-all/app/src-tauri/src)            Purpose
──────────────────────────────────────────       ────────────────────────────────
types.rs                                          Shared domain structs, preferences, StylePack contracts, errors
coordinator.rs + coordinator_state.rs             Coordinator owner, pure testable state transitions, FIFO order guard
coordinator/{dictation,qa,assistant_panel}.rs     Dictation, Selection QA, and Voice Assistant orchestration
coordinator/{hotkey_registry,hotkey_actions}.rs   Single Condvar thread driving 16 action hotkeys & handlers
coordinator/{providers,resources}.rs              Provider construction/validation & session audio consumer guards
commands.rs + commands/{providers,workspace,      Tauri IPC surface grouped by domain + Doctor status aggregation
  assistant_qa,hotkeys,system}.rs
lib.rs + main.rs + cli.rs                         Host setup, 6-window routing, single-instance CLI forwarding, tray

— Pure Leaf Modules (MUST depend ONLY on types.rs, NEVER on each other) —
hotkey.rs / combo_hotkey.rs / qa_hotkey.rs        CGEventTap (macOS) / WH_KEYBOARD_LL (Win) / global-hotkey runtime
recorder.rs / audio_mute.rs                       CPAL 16 kHz mono PCM + RMS callback + recording mute RAII guard
asr/{mod,volcengine,bailian,whisper,local/*}      Unified ActiveAsr (Volcengine/morewater WS, Bailian, Whisper, Qwen3-ASR)
polish.rs / llm_gemini.rs                         Dual-pool HTTP clients, Byte-0 Prefix KV-Cache prompt, Gemini native
personal_terms.rs / correction.rs                 App-scoped vocabulary hotwords + {num} parameterized corrections
scene_recognition.rs / app_catalog.rs             Deterministic scene router + 6-category 46-app preset catalog
live_clipboard.rs                                 Recording-time copied text redaction anchor & new screenshot guard
style_diff_learner.rs / post_insert_learner.rs    Zero-LLM LCS edit diff learner + 8s post-insert AX focus edit observer
network_doctor.rs                                 IP_BOUND_IF physical NIC TUN probe, dual-route race, TTFT/thinking probe
insertion.rs / unicode_keystroke.rs /             macOS AXSelectedText verified write -> multi-UTI pasteboard restore;
  windows_ime_{ipc,profile,protocol,session}.rs     Windows x86/x64 TSF IME named-pipe injection
selection.rs / speech.rs / screenshot.rs          3-tier selection capture, MeloTTS/Volcengine/OS TTS, freeze annotate
assistant/{engine,tools,store,memory,skills}.rs   Multi-turn tool-calling assistant engine & isolated storage
persistence.rs / permissions.rs                   Write-through RAM JSON stores, Keychain vault (warm_cache), TCC checks

Frontend (openless-all/app/src)
src/main.tsx                                      Lazy multi-window entry (?window=main|capsule|panel|qa|assistant|annotate)
src/components/{Capsule,ResultCard,SpeedDoctor*}  Floating capsule, inline diff-learn result card, speed/proxy doctor
src/pages/*                                       Workspace pages (_atoms.tsx holds pure UI primitives, NOT Recoil)
src/state/*                                       React Context providers (e.g. HotkeySettingsContext.tsx)
src/lib/{ipc,types,recommendations,styleLearning*} Typed IPC bridge (with browser mocks) & pure domain helpers
src/i18n/{zh-CN,zh-TW,en,ja,ko}.ts                5-locale i18n resources (zh-CN.ts is source of truth)
```

### Non-Negotiable Runtime Invariants
- **"The user's words never get lost"**: Polish/ASR fallbacks are silent (missing/failed LLM → insert raw transcript; blocked target → copy to clipboard as `CopiedFallback`). Never add hard errors that drop dictated speech.
- **Hotkeys**: Supports Toggle, Push-to-Talk, and Double-Click lock, plus 16 event-driven action hotkeys consolidated onto one `Condvar` worker (`HotkeyRegistryControl`).
- **Rapid back-to-back & short-utterance fast path**: Pressing the hotkey while `Processing` detaches the previous polish task into a FIFO `FinalizeOrderGuard` queue and starts recording immediately; clean `≤ 6`-char utterances in `Light` mode bypass cloud LLM.
- **Never `NSApp.activate` on the dictation path**: Stealing focus breaks target-app insertion. Only activate from `show_main_window` or explicit permission prompts.
- **macOS hotkey monitor MUST use native `CGEventTap`, never `rdev`**: `rdev` calls `TSMGetInputSourceProperty` off the main thread and crashes macOS 14+ with `SIGTRAP`.
- **Window capability split**: Keep `src-tauri/capabilities/floating.json` minimal (`capsule`, `panel`, `qa`, `annotate`) and administrative capabilities confined to `default.json` (`main`, `assistant`).

### Protected Compatibility Identifiers & Privacy Rules
- **Frozen IDs**: Bundle ID `com.openless.app`, Keychain service `com.openless.app`, crate name `openless`, and data folder `OpenLess/` (`~/Library/Application Support/OpenLess/` on macOS, `%APPDATA%\OpenLess\` on Windows) MUST NOT be renamed without an explicit migration plan. **Never rename `dictionary.json` to `vocab.json`.**
- **Zero secret/transcript leaks**: Credentials live in OS Keychain; never log raw transcripts, LLM responses, clipboard text, or API keys (`npm run check:privacy-logs`). `post_insert_learner.rs` must always skip `AXSecureTextField`.

## 4. Release & Version Sync Rules

- **Private Stype distribution**: Managed via `.appops/stype.json` → `https://stype.sopc.club` (notarized via `scripts/notarize-macos-release.sh` using `--no-s3-acceleration`).
- **5-File Version Sync**: When bumping versions, update **all five** files together: `openless-all/app/package.json`, `openless-all/app/package-lock.json`, `openless-all/app/src-tauri/tauri.conf.json`, `openless-all/app/src-tauri/Cargo.toml`, and `openless-all/app/src-tauri/Cargo.lock`.
- **Static Contract Files**: Never delete or strip required tokens from `architecture.md` or the 10 archived files in `docs/superpowers/*` guarded by `scripts/check-phase23-static-contracts.mjs` (see [`docs/system/ARCHIVE_INDEX.md`](docs/system/ARCHIVE_INDEX.md)).

### Windows CI Redlines (Do Not Regress)

Before editing `.github/workflows/release-tauri.yml` (Windows job) or `windows-package-msvc.ps1`:
1. **Manual `light.exe` invocation MUST keep `-sice:ICE80`**: `wix/openless-ime.wxs` installs both x64 and x86 `OpenLessIme.dll` into `INSTALLDIR\windows-ime\`. `Repair-TauriMsiBundle` re-links with `-sice:ICE80` by design.
2. **Windows `tauri build` MUST stay split into two passes (NSIS first, MSI second)**: Tauri 2 skips `.exe.sig` updater signatures for *all* bundles if any bundler fails in a single pass. Keep Pass 1 (`--bundles nsis` fail-fast) separate from Pass 2 (`--bundles msi` + Repair).
3. **Windows `tauri build` step shell MUST remain `bash`, not `pwsh`**: `pwsh` strips inner double quotes from JSON config args.
4. **Inspect CI logs before touching workflow scripts**: Compare against known-good `v1.2.13-tauri` and verify whether failure happened in `candle` vs `light` before editing `Repair`.

## 5. Adding a New Module

1. Define shared types in `src-tauri/src/types.rs` (`#[serde(rename_all = "camelCase")]`) and `src/lib/types.ts`.
2. Add `<name>.rs` under `src-tauri/src/` importing **only** from `crate::types` (wrap mutable state in `Arc<parking_lot::Mutex<...>>`).
3. Register `mod <name>;` in `lib.rs`, wire orchestration in `coordinator/*`, and expose commands in `commands/<domain>.rs` + `lib.rs::invoke_handler!`.
4. Add typed wrappers + browser-dev mocks in `src/lib/ipc.ts`, and add user-facing copy to all 5 locale files in `src/i18n/`.

## 6. Third-Party Service & Platform API Research Workflow

Never write external HTTP API, unfamiliar crate, or OS framework (`CoreFoundation`, `ApplicationServices`, `Win32`, `Security`) integration code from memory:
1. **Analyze before coding**: List exact endpoint/signature, auth format, request/response schema, and failure modes.
2. **Delegate doc lookup to a read-only sub-agent**: Focus one sub-agent per external service, prioritizing official vendor docs and matching locked versions in `Cargo.lock` / `package-lock.json`.
3. **Cross-verify at least one structural claim** directly before implementing, and ensure graceful silent degradation when any external service is unreachable.
