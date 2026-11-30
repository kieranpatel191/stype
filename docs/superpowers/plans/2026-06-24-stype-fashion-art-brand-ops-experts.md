# Stype Fashion Art and Brand Ops Experts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add two built-in expert style packs, `时尚美术` and `品牌运营`, with role cards, default scene recognition, runtime prompt tests, and local app deployment.

**Architecture:** Stype built-in expert packs are stored in `openless-all/app/src/lib/builtin-expert-style-packs.json` and loaded by Rust through `include_str!`. Runtime behavior is controlled by `ExpertProfile`, default scene recognition rules, pack sorting, and tests in `types.rs` / `persistence.rs`.

**Tech Stack:** Tauri 2, Rust, React/TypeScript, JSON style pack manifests.

---

### Task 1: Add Built-In Expert Pack Definitions

**Files:**
- Modify: `openless-all/app/src/lib/builtin-expert-style-packs.json`

- [ ] **Step 1: Add `builtin.expert.fashion_art`**

Add a built-in expert pack named `时尚美术`. It must be a `hybrid` expert with default length `5`, focused on fashion shoot planning, styling, photography planning, wardrobe, scene, lighting, and optional visual prompt generation.

- [ ] **Step 2: Add `builtin.expert.brand_ops`**

Add a built-in expert pack named `品牌运营`. It must be a `taskGenerator` expert with default length `6`, focused on cross-border brand operations, brand analysis, marketing execution, content/channel/ads/conversion planning, and operational experiments.

- [ ] **Step 3: Preserve Compatibility**

Keep existing 6 built-in expert pack IDs unchanged. Do not remove user custom pack compatibility fields such as `expertProfile`, `examples`, `tags`, and `triggerSuggestions`.

### Task 2: Wire Runtime Constants, Scene Rules, and Sorting

**Files:**
- Modify: `openless-all/app/src-tauri/src/types.rs`
- Modify: `openless-all/app/src-tauri/src/persistence.rs`

- [ ] **Step 1: Add Rust constants**

Add:
- `BUILTIN_STYLE_PACK_EXPERT_FASHION_ART_ID`
- `BUILTIN_STYLE_PACK_EXPERT_BRAND_OPS_ID`

- [ ] **Step 2: Add default scene recognition rules**

Add default rules:
- `builtin.scene.fashion-art` with triggers for fashion styling, shoot planning, outfit matching, magazine editorial, model, makeup, lighting, composition.
- `builtin.scene.brand-ops` with triggers for cross-border operations, brand analysis, marketing, advertising, Listing/A+, independent site, conversion, growth, competitor analysis.

These rules should stay `followGlobal`, so global scene recognition remains user controlled.

- [ ] **Step 3: Update pack sorting**

Place `时尚美术` after `视效 Prompt 专家` and before `PRD/产品需求专家`. Place `品牌运营` after `PRD/产品需求专家` and before `职业制片人`.

### Task 3: Extend Tests and Gates

**Files:**
- Modify: `openless-all/app/src-tauri/src/types.rs`
- Modify as needed: `openless-all/app/scripts/check-expert-style-pack-output.mjs`

- [ ] **Step 1: Update built-in presence tests**

Tests must assert the 8 built-in expert packs exist and have role cards.

- [ ] **Step 2: Update runtime prompt contract tests**

Runtime prompt tests must assert:
- `时尚美术` contains domain phrases such as `时尚美术`, `服装搭配`, `摄影策划`, `拍摄 Brief`.
- `品牌运营` contains domain phrases such as `品牌运营`, `跨境运营`, `营销操盘`, `转化漏斗`.

- [ ] **Step 3: Update output length default tests**

Expected defaults:
- `时尚美术`: `5`
- `品牌运营`: `6`

### Task 4: Sync Local Runtime State

**Files:**
- User data: `~/Library/Application Support/OpenLess/style-packs.json`
- User data: `~/Library/Application Support/OpenLess/preferences.json`

- [ ] **Step 1: Back up user data**

Create timestamped backups of both JSON files before modifying.

- [ ] **Step 2: Restore default built-ins without removing user custom packs**

Ensure the two new built-in packs are present in local `style-packs.json`.

- [ ] **Step 3: Add scene rules without changing global mode**

Add the two scene recognition rules to preferences while preserving `sceneRecognition.globalMode`.

### Task 5: Verify, Build, and Install

**Files:**
- Build output: `openless-all/app/dist`
- App bundle: `/Applications/Stype.app`

- [ ] **Step 1: Run targeted tests**

Run:
```bash
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo test --manifest-path openless-all/app/src-tauri/Cargo.toml expert -- --nocapture
```

- [ ] **Step 2: Run frontend/build gates**

Run:
```bash
npm run check:expert-style-pack-output
npm run check:scene-recognition-router
npm run build
git diff --check
```

- [ ] **Step 3: Build and package local app**

Run:
```bash
DYLD_LIBRARY_PATH=/opt/homebrew/Cellar/openssl@3/3.6.0/lib:/opt/homebrew/Cellar/zstd/1.5.7/lib cargo build --manifest-path src-tauri/Cargo.toml --release
npm run package:macos-local
```

- [ ] **Step 4: Replace installed app with backup**

Quit running Stype, back up `/Applications/Stype.app`, copy the new app bundle, verify codesign, verify installed bundle hash, and restart Stype.

