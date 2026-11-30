//! antirez/qwen-asr 的安全 Rust 包装。
//!
//! 并发安全模型：`qwen_ctx_t` 与其流式回调统一放入 `parking_lot::Mutex<QwenInner>`
//! 内独占访问，不再手写无锁 `unsafe impl Sync`；流式 token 回调采用栈作用域借用 +
//! `SessionResetGuard` RAII 自动解绑，从根源杜绝跨线程并发或异常退出导致的 UAF。

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};
use std::path::Path;
use std::ptr;

use anyhow::{Context, Result};
use parking_lot::Mutex;

use super::qwen_ffi::{
    qwen_free, qwen_load, qwen_set_force_language, qwen_set_prompt, qwen_set_token_callback,
    qwen_supported_languages_csv, qwen_transcribe_audio, qwen_transcribe_stream, QwenCtx,
};

struct QwenInner {
    ctx: *mut QwenCtx,
}

// SAFETY: `QwenInner` 独占由 `qwen_load` 分配的 `QwenCtx`，且外部仅通过
// `parking_lot::Mutex<QwenInner>` 串行访问，不存在跨线程并发重入同一个 C 上下文。
unsafe impl Send for QwenInner {}

impl Drop for QwenInner {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            unsafe {
                qwen_set_token_callback(self.ctx, None, ptr::null_mut());
                qwen_free(self.ctx);
            }
            self.ctx = ptr::null_mut();
        }
    }
}

struct SessionResetGuard(*mut QwenCtx);

impl Drop for SessionResetGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                qwen_set_token_callback(self.0, None, ptr::null_mut());
                let _ = qwen_set_prompt(self.0, ptr::null());
                let _ = qwen_set_force_language(self.0, ptr::null());
            }
        }
    }
}

pub struct QwenAsrEngine {
    inner: Mutex<QwenInner>,
}

impl QwenAsrEngine {
    /// 从模型目录加载（目录里需含 `config.json` / `model.safetensors*` /
    /// `vocab.json` / `merges.txt`，结构见 antirez `download_model.sh`）。
    pub fn load(model_dir: &Path) -> Result<Self> {
        let dir_str = model_dir
            .to_str()
            .with_context(|| format!("model dir 不是合法 UTF-8: {model_dir:?}"))?;
        let c_dir = CString::new(dir_str).context("model dir 含 NUL 字节")?;

        // SAFETY: `c_dir` 在调用期间存活；返回 NULL 表示加载失败。
        let ctx = unsafe { qwen_load(c_dir.as_ptr()) };
        if ctx.is_null() {
            anyhow::bail!("qwen_load 失败：{model_dir:?}");
        }

        Ok(Self {
            inner: Mutex::new(QwenInner { ctx }),
        })
    }

    /// 查询底层 C 引擎编译期支持的强制语种列表（如 `"Chinese"`, `"English"` 等）。
    pub fn supported_languages() -> Vec<String> {
        let raw = unsafe { qwen_supported_languages_csv() };
        if raw.is_null() {
            return Vec::new();
        }
        unsafe { CStr::from_ptr(raw) }
            .to_string_lossy()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    }

    /// 批式转写：一次性给完整音频（mono f32 16kHz）。
    pub fn transcribe_audio(&self, samples: &[f32]) -> Result<String> {
        let guard = self.inner.lock();
        let _reset = SessionResetGuard(guard.ctx);
        let raw =
            unsafe { qwen_transcribe_audio(guard.ctx, samples.as_ptr(), samples.len() as i32) };
        if raw.is_null() {
            anyhow::bail!("qwen_transcribe_audio 返回 NULL");
        }
        let text = unsafe { CStr::from_ptr(raw) }
            .to_string_lossy()
            .into_owned();
        unsafe { libc::free(raw as *mut c_void) };
        Ok(text)
    }

    /// 流式转写：在同一把独占锁内应用可选词库 prompt / 语种提示并绑定栈作用域回调，
    /// 转写返回或 unwind 时通过 `SessionResetGuard` 自动清理 C 端状态与回调指针。
    pub fn transcribe_stream_with_options<F>(
        &self,
        samples: &[f32],
        prompt: Option<&str>,
        force_language: Option<&str>,
        mut on_token: F,
    ) -> Result<String>
    where
        F: FnMut(&str),
    {
        let guard = self.inner.lock();
        let _reset = SessionResetGuard(guard.ctx);

        apply_optional_prompt(guard.ctx, prompt);
        apply_optional_force_language(guard.ctx, force_language);

        let mut cb_dyn: &mut dyn FnMut(&str) = &mut on_token;
        let userdata = (&mut cb_dyn as *mut &mut dyn FnMut(&str)).cast::<c_void>();
        unsafe {
            qwen_set_token_callback(guard.ctx, Some(token_trampoline), userdata);
        }

        let raw =
            unsafe { qwen_transcribe_stream(guard.ctx, samples.as_ptr(), samples.len() as i32) };
        if raw.is_null() {
            anyhow::bail!("qwen_transcribe_stream 返回 NULL");
        }
        let text = unsafe { CStr::from_ptr(raw) }
            .to_string_lossy()
            .into_owned();
        unsafe { libc::free(raw as *mut c_void) };
        Ok(text)
    }
}

fn apply_optional_prompt(ctx: *mut QwenCtx, prompt: Option<&str>) {
    let Some(text) = prompt.map(str::trim).filter(|s| !s.is_empty()) else {
        unsafe {
            let _ = qwen_set_prompt(ctx, ptr::null());
        }
        return;
    };
    let sanitized = text.replace('\0', " ");
    if let Ok(c_str) = CString::new(sanitized) {
        let rc = unsafe { qwen_set_prompt(ctx, c_str.as_ptr()) };
        if rc != 0 {
            log::warn!("[qwen-asr] qwen_set_prompt returned {rc}");
        }
    }
}

fn apply_optional_force_language(ctx: *mut QwenCtx, language: Option<&str>) {
    let Some(lang) = language.map(str::trim).filter(|s| !s.is_empty()) else {
        unsafe {
            let _ = qwen_set_force_language(ctx, ptr::null());
        }
        return;
    };
    if let Ok(c_str) = CString::new(lang) {
        let rc = unsafe { qwen_set_force_language(ctx, c_str.as_ptr()) };
        if rc != 0 {
            log::warn!("[qwen-asr] unsupported force_language={lang} (rc={rc}), falling back to auto");
            unsafe {
                let _ = qwen_set_force_language(ctx, ptr::null());
            }
        }
    }
}

/// C 蹦床：把 `userdata` 解回栈帧上的 `&mut &mut dyn FnMut(&str)` 并转发字符串。
unsafe extern "C" fn token_trampoline(piece: *const c_char, userdata: *mut c_void) {
    if userdata.is_null() || piece.is_null() {
        return;
    }
    // SAFETY: `userdata` 在 `transcribe_stream_with_options` 锁作用域内存活，
    // 且 `SessionResetGuard` 会在栈帧退出前解绑回调。
    let handler = unsafe { &mut *(userdata as *mut &mut dyn FnMut(&str)) };
    let text = unsafe { CStr::from_ptr(piece) }.to_string_lossy();
    handler(&text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn qwen_engine_is_send_and_sync_via_safe_mutex_and_exposes_supported_languages() {
        assert_send_sync::<QwenAsrEngine>();
        let langs = QwenAsrEngine::supported_languages();
        assert!(
            langs.iter().any(|l| l.eq_ignore_ascii_case("Chinese")),
            "expected Chinese in supported languages, got: {langs:?}"
        );
        assert!(
            langs.iter().any(|l| l.eq_ignore_ascii_case("English")),
            "expected English in supported languages, got: {langs:?}"
        );
    }
}
