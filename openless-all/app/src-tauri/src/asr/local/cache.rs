//! 本地双档离线 ASR 引擎缓存（主力引擎槽 + 双擎实时流式预览槽）。
//!
//! 职责：
//! 1. 主力槽（`SenseVoiceEngine` 或 `QwenAsrEngine`）按需加载并驻留，避免每次按热键重加载；
//! 2. 双擎协同槽：当主力模型为 `Qwen3-ASR` 且本机同时已下载 `SenseVoice-Small` 时，
//!    额外驻留轻量 `SenseVoiceEngine` 专供录音期毫秒级实时胶囊字幕（Two-Pass Live Preview）；
//!    若主力本身就是 `SenseVoice-Small`，零拷贝复用同一份 `Arc<SenseVoiceEngine>`；
//! 3. 空闲超时回收：遵守 `local_asr_keep_loaded_secs` 自动释放并调用 macOS `malloc_zone_pressure_relief`。

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use parking_lot::Mutex;

use super::models::ModelId;
#[cfg(target_os = "macos")]
use super::{QwenAsrEngine, SenseVoiceEngine};

#[cfg(target_os = "macos")]
#[derive(Clone)]
pub enum LoadedLocalEngine {
    SenseVoice(Arc<SenseVoiceEngine>),
    Qwen3(Arc<QwenAsrEngine>),
}

#[cfg(target_os = "macos")]
impl LoadedLocalEngine {
    pub fn as_sensevoice(&self) -> Option<Arc<SenseVoiceEngine>> {
        match self {
            LoadedLocalEngine::SenseVoice(sv) => Some(Arc::clone(sv)),
            LoadedLocalEngine::Qwen3(_) => None,
        }
    }
}

pub struct LocalAsrCache {
    #[cfg(target_os = "macos")]
    inner: Mutex<CacheSlots>,
    #[cfg(not(target_os = "macos"))]
    _phantom: (),
}

#[cfg(target_os = "macos")]
#[derive(Default)]
struct CacheSlots {
    primary: Option<CachedPrimary>,
    preview_sensevoice: Option<Arc<SenseVoiceEngine>>,
    last_used: Option<Instant>,
}

#[cfg(target_os = "macos")]
struct CachedPrimary {
    model_id: String,
    engine: LoadedLocalEngine,
}

impl Default for LocalAsrCache {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalAsrCache {
    pub fn new() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            inner: Mutex::new(CacheSlots::default()),
            #[cfg(not(target_os = "macos"))]
            _phantom: (),
        }
    }

    #[cfg(target_os = "macos")]
    pub fn get_or_load_model(
        &self,
        model_id: ModelId,
        model_dir: &Path,
        language_hint: Option<&str>,
    ) -> Result<LoadedLocalEngine> {
        let target_id = model_id.as_str();
        {
            let mut slots = self.inner.lock();
            if let Some(hit) = slots
                .primary
                .as_ref()
                .filter(|p| p.model_id == target_id)
                .map(|p| p.engine.clone())
            {
                slots.last_used = Some(Instant::now());
                log::info!("[local-asr cache] reuse primary engine: {target_id}");
                return Ok(hit);
            }
            if let Some(primary) = slots.primary.as_ref() {
                log::info!(
                    "[local-asr cache] primary model changed {} -> {}, dropping previous",
                    primary.model_id,
                    target_id
                );
                slots.primary = None;
            }
            // 若新主力本身就是 SenseVoice 且已有 preview 缓存，直接提升复用！
            if model_id.is_sensevoice() {
                if let Some(existing_sv) = slots.preview_sensevoice.take() {
                    let eng = LoadedLocalEngine::SenseVoice(existing_sv);
                    slots.primary = Some(CachedPrimary {
                        model_id: target_id.to_string(),
                        engine: eng.clone(),
                    });
                    slots.last_used = Some(Instant::now());
                    log::info!("[local-asr cache] promoted preview SenseVoice to primary");
                    return Ok(eng);
                }
            }
        }

        log::info!(
            "[local-asr cache] loading {target_id} from {}",
            model_dir.display()
        );
        let loaded = if model_id.is_sensevoice() {
            LoadedLocalEngine::SenseVoice(Arc::new(SenseVoiceEngine::load(
                model_dir,
                language_hint,
            )?))
        } else {
            LoadedLocalEngine::Qwen3(Arc::new(QwenAsrEngine::load(model_dir)?))
        };

        let mut slots = self.inner.lock();
        slots.primary = Some(CachedPrimary {
            model_id: target_id.to_string(),
            engine: loaded.clone(),
        });
        slots.last_used = Some(Instant::now());
        log::info!("[local-asr cache] loaded {target_id}");
        Ok(loaded)
    }

    /// 获取供录音期实时上屏预览的轻量 SenseVoice 引擎（若已下载）。
    #[cfg(target_os = "macos")]
    pub fn get_or_load_live_preview_sensevoice(
        &self,
        language_hint: Option<&str>,
    ) -> Option<Arc<SenseVoiceEngine>> {
        if !super::models::is_downloaded(ModelId::SenseVoiceSmall) {
            return None;
        }
        {
            let mut slots = self.inner.lock();
            if let Some(sv) = slots.primary.as_ref().and_then(|p| p.engine.as_sensevoice()) {
                slots.last_used = Some(Instant::now());
                return Some(sv);
            }
            if let Some(sv) = slots.preview_sensevoice.as_ref().cloned() {
                slots.last_used = Some(Instant::now());
                return Some(sv);
            }
        }
        let dir = super::models::model_dir(ModelId::SenseVoiceSmall).ok()?;
        match SenseVoiceEngine::load(&dir, language_hint) {
            Ok(engine) => {
                let arc = Arc::new(engine);
                let mut slots = self.inner.lock();
                slots.preview_sensevoice = Some(Arc::clone(&arc));
                slots.last_used = Some(Instant::now());
                log::info!("[local-asr cache] loaded SenseVoice live-preview companion engine");
                Some(arc)
            }
            Err(err) => {
                log::warn!("[local-asr cache] failed to load SenseVoice preview engine: {err:#}");
                None
            }
        }
    }

    pub fn touch(&self) {
        #[cfg(target_os = "macos")]
        {
            let mut slots = self.inner.lock();
            if slots.primary.is_some() || slots.preview_sensevoice.is_some() {
                slots.last_used = Some(Instant::now());
            }
        }
    }

    pub fn release_if_idle(&self, idle_threshold: Duration) -> bool {
        #[cfg(target_os = "macos")]
        {
            let should_release = {
                let slots = self.inner.lock();
                match slots.last_used {
                    Some(ts)
                        if (slots.primary.is_some() || slots.preview_sensevoice.is_some())
                            && ts.elapsed() >= idle_threshold =>
                    {
                        true
                    }
                    _ => false,
                }
            };
            if should_release {
                self.release_now();
                return true;
            }
        }
        let _ = idle_threshold;
        false
    }

    pub fn release_now(&self) {
        #[cfg(target_os = "macos")]
        {
            let (old_primary, old_preview) = {
                let mut slots = self.inner.lock();
                slots.last_used = None;
                (slots.primary.take(), slots.preview_sensevoice.take())
            };
            if old_primary.is_some() || old_preview.is_some() {
                log::info!("[local-asr cache] released cached local ASR engine(s)");
                drop(old_primary);
                drop(old_preview);
                pressure_relief_macos();
            }
        }
    }

    pub fn loaded_model_id(&self) -> Option<String> {
        #[cfg(target_os = "macos")]
        {
            return self
                .inner
                .lock()
                .primary
                .as_ref()
                .map(|c| c.model_id.clone());
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    pub fn is_two_pass_preview_loaded(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            let slots = self.inner.lock();
            return slots.preview_sensevoice.is_some()
                || slots
                    .primary
                    .as_ref()
                    .and_then(|p| p.engine.as_sensevoice())
                    .is_some();
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }
}

#[cfg(target_os = "macos")]
fn pressure_relief_macos() {
    extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    }
    unsafe {
        let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}
