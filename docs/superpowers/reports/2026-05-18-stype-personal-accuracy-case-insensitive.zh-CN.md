# Stype 个人准确性：大小写漂移收口

**日期:** 2026-05-18  
**范围:** 个人词条匹配、accuracy eval runner、真实口述错词样本  
**状态:** JS 门禁通过；Rust 工具链验证受本机 Homebrew 动态库权限阻塞

## 目标

让已确认的个人词条在 ASR 产生英文大小写漂移时仍能命中，例如：

- `Code X -> Codex`
- `右Option -> 右 Option`
- `Agent brief -> Agent Brief`

本轮不做自动学习，不改变 `rawTranscript` 语义，不新增数据库字段。

## 改动

- `personal_terms.rs`：对包含 ASCII 字母的 source 做大小写不敏感匹配；纯中文 source 保持原有精确替换。
- `check-accuracy-eval.mjs`：同步 runner 逻辑，避免 JS 门禁和 Rust 实现语义分叉。
- `personal-accuracy-v0.json`：新增 3 条真实口述相关样本，评测集从 `12 cases / 11 corrections` 扩到 `15 cases / 14 corrections`。

## 验证

```text
npm run check:accuracy-eval
# accuracy eval ok: 15 cases, 14 corrections

npm run check:vocab-prefill
# vocab prefill helper ok

node --check scripts/check-accuracy-eval.mjs
# pass
```

Rust 验证未能完成：

```text
cargo test --manifest-path src-tauri/Cargo.toml personal_terms
cargo fmt --manifest-path src-tauri/Cargo.toml --check
rustfmt --check src-tauri/src/personal_terms.rs
```

失败原因均为本机 Homebrew 动态库权限问题，分别卡在 `openssl@3/libssl.3.dylib` 或 `zstd/libzstd.1.dylib` 的 `errno=13`。这与 v0.4 报告中记录的 Rust toolchain 环境问题一致，不代表源码验证通过。

## 风险

- 当前匹配仍是替换式规则，不做语义判断；如果用户把 `style` 同时当作普通英文词和 `Stype` 错词，需要通过应用范围或冲突词条 fail-closed 来约束。
- 公开发布前仍需要在 Rust toolchain 正常的环境复跑 `cargo test ... personal_terms` 和 `cargo fmt --check`。
