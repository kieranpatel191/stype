//! 跨平台「划词捕获」工具：在用户触发 QA 快捷键时尝试拿到当前前台 app 的选区文本。
//!
//! 三级 fallback：
//! 1. **macOS** AX：`AXUIElementCopyAttributeValue(focused, kAXSelectedTextAttribute)`
//!    走辅助功能 API 直读焦点元素的选区，**不**触碰剪贴板。
//! 2. **macOS / Windows** Cmd+C / Ctrl+C：snapshot 用户原剪贴板 → 模拟复制 → 80ms
//!    后读出新内容 → 还原原剪贴板。
//! 3. **Linux**：返回 `None`（X11/Wayland AX 模式不统一，留作 best-effort 后续）。
//!
//! 截断策略：超过 4000 字符的选区只保留首 2000 + 尾 2000 + `[…truncated…]` 标记，
//! 避免给 LLM 灌过长 context。
//!
//! 模块依赖：仅 `arboard`（跨平台剪贴板）+ libc + 平台 native 框架；不依赖其它
//! Rust 模块（与 CLAUDE.md 对齐）。

use std::time::Duration;

const SELECTION_MAX_CHARS: usize = 4000;
const SELECTION_TRUNCATE_HEAD: usize = 2000;
const SELECTION_TRUNCATE_TAIL: usize = 2000;
const SELECTION_TRUNCATED_MARKER: &str = "\n[…truncated…]\n";

/// 从前台 app 读到的选区上下文。
/// `text` 已经过截断处理；`source_app` 是前台 app 的人类可读标签（可空）。
#[derive(Debug, Clone)]
pub struct SelectionContext {
    pub text: String,
    pub source_app: Option<String>,
    /// hover 取词时光标附近的上下文窗口:词义判断交给 LLM,本地只负责带足语境。
    /// 显式划词没有这一项。
    pub context: Option<String>,
}

/// 划词后的语境补采:选区来自剪贴板兜底(AX 树关闭的应用,如 Codex)时
/// 拿不到选区周边文本,从鼠标附近再取一份(AX 窗口,不行走 OCR 整块识别)。
/// 只喂给 LLM 判断语境,前端不展示。
pub fn capture_context_near_mouse() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        macos_ax::read_text_under_mouse()
            .and_then(|(_, c)| c)
            .or_else(|| macos_ocr::read_text_under_mouse_ocr().map(|(_, c)| c))
            .map(|c| truncate_context(&c))
            .filter(|c| !c.is_empty())
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// 「指哪取哪」：不选中，直接读鼠标位置下的文字（划词问答 hover 模式）。
/// 纯 AX 实现，不截屏不 OCR，无需屏幕录制权限：
/// 1. AXUIElementCopyElementAtPosition 拿光标下元素；
/// 2. 参数化属性 AXRangeForPosition → AXStringForRange 取光标附近文本窗口，
///    再本地切出光标所在的词（拉丁）或句子（CJK，句读切分）；
/// 3. 元素不支持参数化属性时回落 AXValue（短文本控件全文）/ AXTitle。
/// PDF 扫描件、图片等 AX 拿不到的场景返回 None（未来 OCR 层再兜）。
pub fn capture_text_under_mouse() -> Option<SelectionContext> {
    #[cfg(target_os = "macos")]
    {
        let source_app = current_front_app();
        // 第一层:AX 直读(真文本,零权限);第二层:OCR 兜底(Codex 等 AX 树
        // 关闭/GPU 渲染的应用,需屏幕录制权限)。两层都返回 焦点+上下文。
        let hit = macos_ax::read_text_under_mouse()
            .or_else(|| macos_ocr::read_text_under_mouse_ocr().map(|(f, c)| (f, Some(c))));
        if let Some((focus, context)) = hit {
            let trimmed = focus.trim().to_string();
            if !trimmed.is_empty() {
                log::info!(
                    "[selection] hover capture OK ({} chars, ctx={} chars){}",
                    trimmed.chars().count(),
                    context.as_deref().map(|c| c.chars().count()).unwrap_or(0),
                    source_app
                        .as_deref()
                        .map(|a| format!(" front_app={a}"))
                        .unwrap_or_default()
                );
                return Some(SelectionContext {
                    text: trimmed,
                    source_app,
                    context: context.filter(|c| !c.trim().is_empty()),
                });
            }
        }
        log::info!("[selection] hover capture miss");
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// 尝试捕获当前选区文本。所有 IO 都在调用线程完成（短小、阻塞但 < 200ms）。
///
/// 返回 `None` 表示真的没拿到东西（用户没选 / 平台不支持 / 权限缺失）。
/// 返回 `Some(ctx)` 时 `ctx.text` **保证非空**。
/// 上下文窗口限长(字符):语境判断够用即可,防 prompt 膨胀。
fn truncate_context(context: &str) -> String {
    const MAX: usize = 300;
    let trimmed = context.trim();
    if trimmed.chars().count() <= MAX {
        return trimmed.to_string();
    }
    trimmed.chars().take(MAX).collect()
}

pub fn capture_selection_ax_only() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        if let Some((text, _)) = macos_ax::read_selected_text_with_context() {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(truncate_selection(trimmed));
            }
        }
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

pub fn capture_selection() -> Option<SelectionContext> {
    let source_app = current_front_app();

    // 1. macOS AX 直读(顺带取选区前后上下文,详见 read_selected_text_with_context)
    #[cfg(target_os = "macos")]
    if let Some((text, context)) = macos_ax::read_selected_text_with_context() {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            log::info!(
                "[selection] AX read OK ({} chars, ctx={} chars){}",
                trimmed.chars().count(),
                context.as_deref().map(|c| c.chars().count()).unwrap_or(0),
                source_app
                    .as_deref()
                    .map(|a| format!(" front_app={a}"))
                    .unwrap_or_default()
            );
            return Some(SelectionContext {
                text: truncate_selection(trimmed),
                source_app,
                context: context.map(|c| truncate_context(&c)),
            });
        }
    }

    // 2. 模拟复制 fallback（macOS / Windows）
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if let Some(text) = simulate_copy_and_read() {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            log::info!(
                "[selection] simulate-copy fallback OK ({} chars){}",
                trimmed.chars().count(),
                source_app
                    .as_deref()
                    .map(|a| format!(" front_app={a}"))
                    .unwrap_or_default()
            );
            return Some(SelectionContext {
                text: truncate_selection(trimmed),
                source_app,
                context: None,
            });
        }
    }

    // 3. Linux：best-effort 读 PRIMARY selection（wl-paste / xclip / xsel）。
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    if let Some(text) = linux_selection::read_selected_text() {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            log::info!(
                "[selection] linux primary selection OK ({} chars){}",
                trimmed.chars().count(),
                source_app
                    .as_deref()
                    .map(|a| format!(" front_app={a}"))
                    .unwrap_or_default()
            );
            return Some(SelectionContext {
                text: truncate_selection(trimmed),
                source_app,
                context: None,
            });
        }
    }

    None
}

/// 长度截断到首 + 尾 + 标记。
fn truncate_selection(text: &str) -> String {
    let total: usize = text.chars().count();
    if total <= SELECTION_MAX_CHARS {
        return text.to_string();
    }
    let head: String = text.chars().take(SELECTION_TRUNCATE_HEAD).collect();
    let tail_start = total.saturating_sub(SELECTION_TRUNCATE_TAIL);
    let tail: String = text.chars().skip(tail_start).collect();
    format!("{head}{SELECTION_TRUNCATED_MARKER}{tail}")
}

// ─────────────────────────── 模拟复制 fallback (mac/win) ───────────────────────────

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn simulate_copy_and_read() -> Option<String> {
    // a) snapshot 当前剪贴板（用作还原原状态的备份）
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(c) => c,
        Err(e) => {
            log::warn!("[selection] clipboard init failed: {e}");
            return None;
        }
    };
    let original = match clipboard.get_text() {
        Ok(t) => Some(t),
        Err(e) => {
            log::info!("[selection] clipboard get_text returned err (likely empty): {e}");
            None
        }
    };

    // b) 写一个 sentinel 进剪贴板 — 之后用来检查模拟复制是否真的有覆盖（如果还是
    //    sentinel 说明 Cmd+C 没生效或目标 app 没选区）。
    let sentinel = format!("__openless_qa_sentinel_{}__", uuid_like_token());
    if let Err(e) = clipboard.set_text(sentinel.clone()) {
        log::warn!("[selection] clipboard set_text(sentinel) failed: {e}");
        // 即使设置 sentinel 失败，也尝试发 Cmd+C 看能不能直接拿到东西
    }

    // c) 模拟 Cmd+C / Ctrl+C
    let post_ok = post_copy_shortcut();
    if !post_ok {
        log::warn!("[selection] post_copy_shortcut failed");
        // 不立刻 return：剪贴板可能已经被某些路径污染，按下方还原流程恢复。
    }

    // d) 等剪贴板更新（macOS / Windows 都需要少量时间让目标 app 把数据 put 进去）
    std::thread::sleep(Duration::from_millis(80));

    // e) 读新值
    let captured = clipboard.get_text().ok();

    // f) 还原原剪贴板
    if let Some(prev) = original {
        if let Err(e) = clipboard.set_text(prev) {
            log::warn!("[selection] clipboard restore failed: {e}");
        }
    } else {
        // 用户原剪贴板就是空 → 把 sentinel / 选区清掉，避免污染。
        if let Err(e) = clipboard.set_text("") {
            log::warn!("[selection] clipboard clear failed: {e}");
        }
    }

    let captured = captured?;
    if captured == sentinel || captured.is_empty() {
        return None;
    }
    Some(captured)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn uuid_like_token() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}")
}

#[cfg(target_os = "macos")]
fn post_copy_shortcut() -> bool {
    macos_paste::post_cmd_c().is_ok()
}

#[cfg(target_os = "windows")]
fn post_copy_shortcut() -> bool {
    windows_paste::send_ctrl_c().is_ok()
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
mod linux_selection {
    use std::process::Command;

    const PRIMARY_SELECTION_COMMANDS: &[(&str, &[&str])] = &[
        ("wl-paste", &["--primary", "--no-newline"]),
        ("xclip", &["-o", "-selection", "primary"]),
        ("xsel", &["--primary", "--output"]),
    ];

    pub fn read_selected_text() -> Option<String> {
        for (bin, args) in PRIMARY_SELECTION_COMMANDS {
            if let Some(text) = run_capture(bin, args) {
                return Some(text);
            }
        }
        log::info!(
            "[selection] linux primary selection unavailable (wl-paste/xclip/xsel all failed)"
        );
        None
    }

    fn run_capture(bin: &str, args: &[&str]) -> Option<String> {
        let output = Command::new(bin).args(args).output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8(output.stdout).ok()?;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        Some(trimmed.to_string())
    }
}

// ─────────────────────────── macOS AX read ───────────────────────────

#[cfg(target_os = "macos")]
mod macos_ocr {
    //! OCR 兜底取词:AX 拿不到文本的应用(Codex 等 Chromium/GPU 渲染、PDF 扫描件、
    //! 图片)最后的路。截鼠标周边一小块屏 → Vision 框架本地识别(不联网) →
    //! 选光标命中/最近的一行 → 复用 extract_focus_text 切焦点词/句。
    //! 需要「屏幕录制」权限:未授权时触发系统请求并返回 None(授权后需重启 App)。

    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::{CGPoint as FoundationPoint, CGRect};

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
        fn CGEventCreate(source: *const std::ffi::c_void) -> *mut std::ffi::c_void;
        fn CGEventGetLocation(event: *mut std::ffi::c_void) -> FoundationPoint;
        fn CFRelease(cf: *const std::ffi::c_void);
    }

    // 截取区域(逻辑点):宽扁窗口贴合文本行,过大反而引入无关行干扰命中判定。
    const REGION_W: f64 = 680.0;
    const REGION_H: f64 = 320.0;

    pub fn read_text_under_mouse_ocr() -> Option<(String, String)> {
        unsafe {
            if !CGPreflightScreenCaptureAccess() {
                // 触发系统授权弹窗(每 App 一次);授权后 macOS 要求重启 App 生效。
                let _ = CGRequestScreenCaptureAccess();
                log::warn!("[selection] OCR 需要屏幕录制权限,已发起系统请求;授权后请重启 Stype");
                return None;
            }
            let event = CGEventCreate(std::ptr::null());
            if event.is_null() {
                return None;
            }
            let mouse = CGEventGetLocation(event);
            CFRelease(event);

            let x = mouse.x - REGION_W / 2.0;
            let y = mouse.y - REGION_H / 2.0;
            let path = std::env::temp_dir().join(format!(
                "openless-hover-ocr-{}.png",
                std::process::id()
            ));
            let path_str = path.to_string_lossy().to_string();
            let status = std::process::Command::new("/usr/sbin/screencapture")
                .args([
                    "-x",
                    "-t",
                    "png",
                    &format!("-R{x:.0},{y:.0},{REGION_W:.0},{REGION_H:.0}"),
                    &path_str,
                ])
                .status()
                .ok()?;
            if !status.success() {
                log::warn!("[selection] OCR 截屏失败 status={status:?}");
                return None;
            }
            let result = recognize_at_center(&path_str);
            let _ = std::fs::remove_file(&path);
            result
        }
    }

    /// Vision 识别整块截图,返回 (光标行焦点文本, 全部识别文本作为上下文)。
    /// 鼠标在截图正中 → 归一化坐标 (0.5, 0.5)(Vision 原点在左下,中心不受影响)。
    unsafe fn recognize_at_center(image_path: &str) -> Option<(String, String)> {
        let ns_path = objc2_foundation::NSString::from_str(image_path);
        let url_cls = AnyClass::get("NSURL")?;
        let url: *mut AnyObject = msg_send![url_cls, fileURLWithPath: &*ns_path];
        if url.is_null() {
            return None;
        }
        let dict_cls = AnyClass::get("NSDictionary")?;
        let empty_opts: *mut AnyObject = msg_send![dict_cls, dictionary];

        let handler_cls = AnyClass::get("VNImageRequestHandler")?;
        let handler: *mut AnyObject = msg_send![handler_cls, alloc];
        let handler: *mut AnyObject = msg_send![handler, initWithURL: url, options: empty_opts];
        if handler.is_null() {
            return None;
        }

        let request_cls = AnyClass::get("VNRecognizeTextRequest")?;
        let request: *mut AnyObject = msg_send![request_cls, alloc];
        let request: *mut AnyObject = msg_send![request, init];
        if request.is_null() {
            let _: () = msg_send![handler, release];
            return None;
        }
        // 识别语言:中英混排。NSMutableArray 动态拼(msg_send 不支持变参)。
        let zh = objc2_foundation::NSString::from_str("zh-Hans");
        let en = objc2_foundation::NSString::from_str("en-US");
        let marr_cls = AnyClass::get("NSMutableArray")?;
        let langs: *mut AnyObject = msg_send![marr_cls, array];
        let _: () = msg_send![langs, addObject: &*zh];
        let _: () = msg_send![langs, addObject: &*en];
        let _: () = msg_send![request, setRecognitionLanguages: langs];

        let arr_cls = AnyClass::get("NSArray")?;
        let requests: *mut AnyObject = msg_send![arr_cls, arrayWithObject: request];
        let ok: bool = msg_send![handler, performRequests: requests, error: std::ptr::null_mut::<*mut AnyObject>()];
        if !ok {
            log::warn!("[selection] OCR Vision 识别失败");
            let _: () = msg_send![request, release];
            let _: () = msg_send![handler, release];
            return None;
        }

        let observations: *mut AnyObject = msg_send![request, results];
        let count: usize = if observations.is_null() {
            0
        } else {
            msg_send![observations, count]
        };

        let mut best: Option<(f64, String, CGRect)> = None; // (中心距, 行文本, box)
        let mut all_lines: Vec<String> = Vec::new();
        for i in 0..count {
            let obs: *mut AnyObject = msg_send![observations, objectAtIndex: i];
            if obs.is_null() {
                continue;
            }
            let candidates: *mut AnyObject = msg_send![obs, topCandidates: 1usize];
            if candidates.is_null() {
                continue;
            }
            let ccount: usize = msg_send![candidates, count];
            if ccount == 0 {
                continue;
            }
            let cand: *mut AnyObject = msg_send![candidates, objectAtIndex: 0usize];
            let text_obj: *mut AnyObject = msg_send![cand, string];
            let Some(line) = super::ns_string_to_rust(text_obj) else {
                continue;
            };
            if line.trim().is_empty() {
                continue;
            }
            let bbox: CGRect = msg_send![obs, boundingBox];
            all_lines.push(line.clone());
            // 与图像中心 (0.5,0.5) 的距离;命中框内距离记 0(直接优先)。
            let cx = 0.5_f64;
            let cy = 0.5_f64;
            let inside = cx >= bbox.origin.x
                && cx <= bbox.origin.x + bbox.size.width
                && cy >= bbox.origin.y
                && cy <= bbox.origin.y + bbox.size.height;
            let dist = if inside {
                0.0
            } else {
                let bx = (bbox.origin.x + bbox.size.width / 2.0 - cx).abs();
                let by = (bbox.origin.y + bbox.size.height / 2.0 - cy).abs();
                // 纵向偏差权重放大:优先取光标所在的那一"行"。
                bx + by * 3.0
            };
            if best.as_ref().map(|(d, _, _)| dist < *d).unwrap_or(true) {
                best = Some((dist, line, bbox));
            }
        }
        let _: () = msg_send![request, release];
        let _: () = msg_send![handler, release];

        let (_, line, bbox) = best?;
        // 光标在行内的字符偏移:按横向比例估算。
        let rel_x = if bbox.size.width > 0.0 {
            ((0.5_f64 - bbox.origin.x) / bbox.size.width).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let char_count = line.chars().count().max(1);
        let offset = ((rel_x * char_count as f64) as usize).min(char_count - 1);
        let focus = super::macos_ax::extract_focus_text(&line, offset);
        if focus.trim().is_empty() {
            return None;
        }
        let context = all_lines.join("\n");
        log::info!(
            "[selection] OCR hover hit: {} lines, focus {} chars",
            all_lines.len(),
            focus.chars().count()
        );
        Some((focus, context))
    }
}

#[cfg(target_os = "macos")]
mod macos_ax {
    use std::ffi::{c_void, CStr};
    use std::os::raw::c_char;

    #[repr(C)]
    struct OpaqueAxRef(c_void);
    type AxUiElementRef = *mut OpaqueAxRef;
    type CFStringRef = *const c_void;
    type CFTypeRef = *const c_void;
    type CFAllocatorRef = *const c_void;
    type AxError = i32;

    const AX_ERROR_SUCCESS: AxError = 0;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCreateSystemWide() -> AxUiElementRef;
        fn AXUIElementCopyAttributeValue(
            element: AxUiElementRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> AxError;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFStringCreateWithCString(
            allocator: CFAllocatorRef,
            cstr: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFStringGetCStringPtr(s: CFStringRef, encoding: u32) -> *const c_char;
        fn CFStringGetCString(
            s: CFStringRef,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> bool;
        fn CFStringGetLength(s: CFStringRef) -> isize;
        fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    }

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CFRange {
        location: isize,
        length: isize,
    }

    const K_AX_VALUE_CGPOINT_TYPE: u32 = 1;
    const K_AX_VALUE_CFRANGE_TYPE: u32 = 4;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXUIElementCopyElementAtPosition(
            application: AxUiElementRef,
            x: f32,
            y: f32,
            element: *mut AxUiElementRef,
        ) -> AxError;
        fn AXUIElementCreateApplication(pid: i32) -> AxUiElementRef;
        fn AXUIElementSetAttributeValue(
            element: AxUiElementRef,
            attribute: CFStringRef,
            value: CFTypeRef,
        ) -> AxError;
        fn AXUIElementGetPid(element: AxUiElementRef, pid: *mut i32) -> AxError;
        fn AXUIElementCopyParameterizedAttributeValue(
            element: AxUiElementRef,
            attribute: CFStringRef,
            parameter: CFTypeRef,
            value: *mut CFTypeRef,
        ) -> AxError;
        fn AXValueCreate(value_type: u32, value_ptr: *const c_void) -> CFTypeRef;
        fn AXValueGetValue(value: CFTypeRef, value_type: u32, value_ptr: *mut c_void) -> bool;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreate(source: *const c_void) -> *mut c_void;
        fn CGEventGetLocation(event: *mut c_void) -> objc2_foundation::CGPoint;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFBooleanTrue: CFTypeRef;
    }

    /// 全局鼠标坐标(左上原点,与 AX 屏幕坐标同系)。
    unsafe fn mouse_location() -> Option<CGPoint> {
        let event = CGEventCreate(std::ptr::null());
        if event.is_null() {
            return None;
        }
        let loc = CGEventGetLocation(event);
        CFRelease(event as CFTypeRef);
        Some(CGPoint { x: loc.x, y: loc.y })
    }

    /// 读元素的普通字符串属性。
    unsafe fn copy_string_attr(element: AxUiElementRef, name: &[u8]) -> Option<String> {
        let attr = cfstring_from_static(name)?;
        let mut value: CFTypeRef = std::ptr::null();
        let err = AXUIElementCopyAttributeValue(element, attr, &mut value);
        CFRelease(attr);
        if err != AX_ERROR_SUCCESS || value.is_null() {
            return None;
        }
        let result = cfstring_to_rust(value);
        CFRelease(value);
        result
    }

    /// 「指哪取哪」核心:光标下元素 → RangeForPosition/StringForRange 取
    /// 文本窗口 → 本地切词/切句;不支持参数化属性时回落 AXValue/AXTitle。
    /// Chromium/Electron 的 AX 文本树默认不挂,首轮取不到时对目标应用置
    /// AXEnhancedUserInterface / AXManualAccessibility 激活后重试一次。
    pub fn read_text_under_mouse() -> Option<(String, Option<String>)> {
        unsafe {
            let point = mouse_location()?;
            if let Some(hit) = read_text_at_point(point) {
                return Some(hit);
            }
            let pid = pid_under_mouse(point).or_else(frontmost_pid)?;
            activate_ax_for_app(pid);
            std::thread::sleep(std::time::Duration::from_millis(140));
            let retry = read_text_at_point(point);
            log::info!(
                "[selection] hover retry after AX activation pid={} hit={}",
                pid,
                retry.is_some()
            );
            retry
        }
    }

    /// 对 Chromium(AXEnhancedUserInterface)与 Electron(AXManualAccessibility)
    /// 声明"有辅助客户端",让它们挂出完整 AX 文本树。幂等,重复设置无害。
    unsafe fn activate_ax_for_app(pid: i32) {
        let app = AXUIElementCreateApplication(pid);
        if app.is_null() {
            return;
        }
        for name in [b"AXEnhancedUserInterface\0" as &[u8], b"AXManualAccessibility\0"] {
            if let Some(attr) = cfstring_from_static(name) {
                let _ = AXUIElementSetAttributeValue(app, attr, kCFBooleanTrue);
                CFRelease(attr);
            }
        }
        CFRelease(app as CFTypeRef);
    }

    unsafe fn pid_under_mouse(point: CGPoint) -> Option<i32> {
        let system = AXUIElementCreateSystemWide();
        if system.is_null() {
            return None;
        }
        let mut element: AxUiElementRef = std::ptr::null_mut();
        let err =
            AXUIElementCopyElementAtPosition(system, point.x as f32, point.y as f32, &mut element);
        CFRelease(system as CFTypeRef);
        if err != AX_ERROR_SUCCESS || element.is_null() {
            return None;
        }
        let mut pid: i32 = 0;
        let perr = AXUIElementGetPid(element, &mut pid);
        CFRelease(element as CFTypeRef);
        (perr == AX_ERROR_SUCCESS && pid > 0).then_some(pid)
    }

    fn frontmost_pid() -> Option<i32> {
        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject};
        unsafe {
            let cls = AnyClass::get("NSWorkspace")?;
            let workspace: *mut AnyObject = msg_send![cls, sharedWorkspace];
            if workspace.is_null() {
                return None;
            }
            let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
            if app.is_null() {
                return None;
            }
            let pid: i32 = msg_send![app, processIdentifier];
            (pid > 0).then_some(pid)
        }
    }

    /// 单轮取词:命中元素 → 选区/参数化窗口/AXValue/标题。
    unsafe fn read_text_at_point(point: CGPoint) -> Option<(String, Option<String>)> {
        let system = AXUIElementCreateSystemWide();
        if system.is_null() {
            return None;
        }
        let mut element: AxUiElementRef = std::ptr::null_mut();
        let err = AXUIElementCopyElementAtPosition(
            system,
            point.x as f32,
            point.y as f32,
            &mut element,
        );
        CFRelease(system as CFTypeRef);
        if err != AX_ERROR_SUCCESS || element.is_null() {
            return None;
        }

        // 该元素恰好有选区 → 与显式划词等价,直接用。
        if let Some(sel) = copy_string_attr(element, b"AXSelectedText\0") {
            if !sel.trim().is_empty() {
                CFRelease(element as CFTypeRef);
                return Some((sel, None));
            }
        }

        // 焦点 + 上下文一起带走:词义判断交给 LLM,本地只负责锚点与语境。
        let precise = read_window_at_point(element, point).map(|(window, offset)| {
            let focus = extract_focus_text(&window, offset);
            (focus, Some(window))
        });
        let result = match precise {
            Some((focus, ctx)) if !focus.trim().is_empty() => Some((focus, ctx)),
            _ => {
                // 回落:短文本控件的全文 / 标题 / 描述(按钮、菜单、标签)。
                copy_string_attr(element, b"AXValue\0")
                    .filter(|v| {
                        let n = v.trim().chars().count();
                        n > 0 && n <= 300
                    })
                    .or_else(|| copy_string_attr(element, b"AXTitle\0"))
                    .or_else(|| copy_string_attr(element, b"AXDescription\0"))
                    .filter(|v| !v.trim().is_empty())
                    .map(|v| (v, None))
            }
        };
        CFRelease(element as CFTypeRef);
        result
    }

    /// 参数化属性取「光标附近 ±240 字符」文本窗口,返回 (窗口, 光标在窗口内的字符偏移)。
    unsafe fn read_window_at_point(
        element: AxUiElementRef,
        point: CGPoint,
    ) -> Option<(String, usize)> {
        let range_attr = cfstring_from_static(b"AXRangeForPosition\0")?;
        let point_value = AXValueCreate(K_AX_VALUE_CGPOINT_TYPE, &point as *const _ as *const c_void);
        if point_value.is_null() {
            CFRelease(range_attr);
            return None;
        }
        let mut range_out: CFTypeRef = std::ptr::null();
        let err = AXUIElementCopyParameterizedAttributeValue(
            element,
            range_attr,
            point_value,
            &mut range_out,
        );
        CFRelease(point_value);
        CFRelease(range_attr);
        if err != AX_ERROR_SUCCESS || range_out.is_null() {
            return None;
        }
        let mut at_point = CFRange { location: 0, length: 0 };
        let ok = AXValueGetValue(
            range_out,
            K_AX_VALUE_CFRANGE_TYPE,
            &mut at_point as *mut _ as *mut c_void,
        );
        CFRelease(range_out);
        if !ok || at_point.location < 0 {
            return None;
        }

        const HALF_WINDOW: isize = 240;
        let start = (at_point.location - HALF_WINDOW).max(0);
        let window_range = CFRange {
            location: start,
            length: HALF_WINDOW * 2,
        };
        let string_attr = cfstring_from_static(b"AXStringForRange\0")?;
        let range_value =
            AXValueCreate(K_AX_VALUE_CFRANGE_TYPE, &window_range as *const _ as *const c_void);
        if range_value.is_null() {
            CFRelease(string_attr);
            return None;
        }
        let mut string_out: CFTypeRef = std::ptr::null();
        let err2 = AXUIElementCopyParameterizedAttributeValue(
            element,
            string_attr,
            range_value,
            &mut string_out,
        );
        CFRelease(range_value);
        CFRelease(string_attr);
        // 请求范围可能越过文本末尾导致失败:退一步只要 location 之前的窗口。
        if err2 != AX_ERROR_SUCCESS || string_out.is_null() {
            return None;
        }
        let window = cfstring_to_rust(string_out)?;
        CFRelease(string_out);
        let offset = (at_point.location - start) as usize;
        Some((window, offset))
    }

    /// 从文本窗口切出光标处的焦点文本:拉丁词直接取词;CJK 取所在句
    /// (句读切分,兜底裁到 160 字);词太短(如标点)也回落到句子。
    pub(super) fn extract_focus_text(window: &str, char_offset: usize) -> String {
        let chars: Vec<char> = window.chars().collect();
        if chars.is_empty() {
            return String::new();
        }
        let pos = char_offset.min(chars.len() - 1);

        let is_word_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.';
        if chars[pos].is_ascii_alphanumeric() {
            let mut a = pos;
            while a > 0 && is_word_char(chars[a - 1]) {
                a -= 1;
            }
            let mut b = pos;
            while b + 1 < chars.len() && is_word_char(chars[b + 1]) {
                b += 1;
            }
            let word: String = chars[a..=b].iter().collect();
            let clean = word.trim_matches(|c: char| c == '.' || c == '-');
            if clean.chars().count() >= 2 {
                return clean.to_string();
            }
        }

        // 句子:向两侧扫到句读/换行。
        let is_boundary = |c: char| matches!(c, '。' | '！' | '？' | '!' | '?' | '\n' | '；' | ';');
        let mut a = pos;
        while a > 0 && !is_boundary(chars[a - 1]) {
            a -= 1;
        }
        let mut b = pos;
        while b + 1 < chars.len() && !is_boundary(chars[b]) {
            b += 1;
        }
        let sentence: String = chars[a..=b].iter().collect();
        let sentence = sentence.trim();
        if sentence.is_empty() {
            return String::new();
        }
        // 兜底裁剪:以光标为中心最多 160 字。
        let sc: Vec<char> = sentence.chars().collect();
        if sc.len() > 160 {
            let center = (pos - a).min(sc.len() - 1);
            let s = center.saturating_sub(80);
            let e = (s + 160).min(sc.len());
            return sc[s..e].iter().collect();
        }
        sentence.to_string()
    }

    /// 读焦点控件的选区,并顺带取选区前后 ±400 字的同控件上下文
    /// (AXSelectedTextRange → 扩窗 AXStringForRange)。上下文只喂给 LLM
    /// 判断语境,前端不展示。控件不支持 range 属性时上下文为 None。
    pub fn read_selected_text_with_context() -> Option<(String, Option<String>)> {
        let selected = read_selected_text()?;
        let context = unsafe { read_selection_context() };
        Some((selected, context))
    }

    unsafe fn read_selection_context() -> Option<String> {
        let system = AXUIElementCreateSystemWide();
        if system.is_null() {
            return None;
        }
        let focused_attr = cfstring_from_static(b"AXFocusedUIElement\0")?;
        let mut focused: CFTypeRef = std::ptr::null();
        let err = AXUIElementCopyAttributeValue(system, focused_attr, &mut focused);
        CFRelease(system as CFTypeRef);
        CFRelease(focused_attr);
        if err != AX_ERROR_SUCCESS || focused.is_null() {
            return None;
        }
        let element = focused as AxUiElementRef;

        // 选区 range → 前后各扩 400 字。
        let range_attr = match cfstring_from_static(b"AXSelectedTextRange\0") {
            Some(a) => a,
            None => {
                CFRelease(focused);
                return None;
            }
        };
        let mut range_value: CFTypeRef = std::ptr::null();
        let err2 = AXUIElementCopyAttributeValue(element, range_attr, &mut range_value);
        CFRelease(range_attr);
        if err2 != AX_ERROR_SUCCESS || range_value.is_null() {
            CFRelease(focused);
            return None;
        }
        let mut sel_range = CFRange { location: 0, length: 0 };
        let ok = AXValueGetValue(
            range_value,
            K_AX_VALUE_CFRANGE_TYPE,
            &mut sel_range as *mut _ as *mut c_void,
        );
        CFRelease(range_value);
        if !ok || sel_range.location < 0 {
            CFRelease(focused);
            return None;
        }

        const CONTEXT_PAD: isize = 150;
        let start = (sel_range.location - CONTEXT_PAD).max(0);
        let window = CFRange {
            location: start,
            length: sel_range.length + CONTEXT_PAD * 2,
        };
        let string_attr = match cfstring_from_static(b"AXStringForRange\0") {
            Some(a) => a,
            None => {
                CFRelease(focused);
                return None;
            }
        };
        let window_value = AXValueCreate(
            K_AX_VALUE_CFRANGE_TYPE,
            &window as *const _ as *const c_void,
        );
        if window_value.is_null() {
            CFRelease(string_attr);
            CFRelease(focused);
            return None;
        }
        let mut out: CFTypeRef = std::ptr::null();
        let err3 = AXUIElementCopyParameterizedAttributeValue(
            element,
            string_attr,
            window_value,
            &mut out,
        );
        CFRelease(window_value);
        CFRelease(string_attr);
        CFRelease(focused);
        if err3 != AX_ERROR_SUCCESS || out.is_null() {
            return None;
        }
        let text = cfstring_to_rust(out);
        CFRelease(out);
        text.filter(|t| !t.trim().is_empty())
    }

    /// 调 system-wide AX 树拿 focused element，再读它的 selected text。
    /// 失败（权限缺失 / 没焦点 / 该控件不支持选区属性）时返回 None。
    pub fn read_selected_text() -> Option<String> {
        unsafe {
            let system = AXUIElementCreateSystemWide();
            if system.is_null() {
                return None;
            }
            // 注意：这里不能直接用 CFSTR 宏（Rust 没有），改用 CFStringCreateWithCString
            // 临时构造 attribute key。
            let focused_attr =
                cfstring_from_static(b"AXFocusedUIElement\0").unwrap_or(std::ptr::null());
            let selected_attr =
                cfstring_from_static(b"AXSelectedText\0").unwrap_or(std::ptr::null());
            if focused_attr.is_null() || selected_attr.is_null() {
                if !system.is_null() {
                    CFRelease(system as CFTypeRef);
                }
                if !focused_attr.is_null() {
                    CFRelease(focused_attr);
                }
                if !selected_attr.is_null() {
                    CFRelease(selected_attr);
                }
                return None;
            }

            let mut focused: CFTypeRef = std::ptr::null();
            let err = AXUIElementCopyAttributeValue(system, focused_attr, &mut focused);
            CFRelease(system as CFTypeRef);
            CFRelease(focused_attr);
            if err != AX_ERROR_SUCCESS || focused.is_null() {
                CFRelease(selected_attr);
                return None;
            }

            let mut selected: CFTypeRef = std::ptr::null();
            let err2 = AXUIElementCopyAttributeValue(
                focused as AxUiElementRef,
                selected_attr,
                &mut selected,
            );
            CFRelease(focused);
            CFRelease(selected_attr);
            if err2 != AX_ERROR_SUCCESS || selected.is_null() {
                return None;
            }

            let result = cfstring_to_rust(selected);
            CFRelease(selected);
            result
        }
    }

    unsafe fn cfstring_from_static(bytes_with_nul: &[u8]) -> Option<CFStringRef> {
        let cstr = CStr::from_bytes_with_nul(bytes_with_nul).ok()?;
        let s =
            CFStringCreateWithCString(std::ptr::null(), cstr.as_ptr(), K_CF_STRING_ENCODING_UTF8);
        if s.is_null() {
            None
        } else {
            Some(s)
        }
    }

    unsafe fn cfstring_to_rust(s: CFStringRef) -> Option<String> {
        let direct = CFStringGetCStringPtr(s, K_CF_STRING_ENCODING_UTF8);
        if !direct.is_null() {
            let cstr = CStr::from_ptr(direct);
            return cstr.to_str().ok().map(|s| s.to_string());
        }
        let length = CFStringGetLength(s);
        if length <= 0 {
            return Some(String::new());
        }
        let max_bytes = CFStringGetMaximumSizeForEncoding(length, K_CF_STRING_ENCODING_UTF8) + 1;
        let mut buf: Vec<u8> = vec![0; max_bytes as usize];
        let ok = CFStringGetCString(
            s,
            buf.as_mut_ptr() as *mut c_char,
            max_bytes,
            K_CF_STRING_ENCODING_UTF8,
        );
        if !ok {
            return None;
        }
        let cstr = CStr::from_ptr(buf.as_ptr() as *const c_char);
        cstr.to_str().ok().map(|s| s.to_string())
    }
}

// ─────────────────────────── macOS Cmd+C post ───────────────────────────

#[cfg(target_os = "macos")]
mod macos_paste {
    use std::ffi::c_void;

    #[repr(C)]
    struct OpaqueCGEvent(c_void);
    type CGEventRef = *mut OpaqueCGEvent;

    #[repr(C)]
    struct OpaqueCGEventSource(c_void);
    type CGEventSourceRef = *mut OpaqueCGEventSource;

    type CGEventTapLocation = u32;
    type CGEventSourceStateID = i32;
    type CGKeyCode = u16;
    type CGEventFlags = u64;

    const KCG_HID_EVENT_TAP: CGEventTapLocation = 0;
    const KCG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE: CGEventSourceStateID = 1;
    const KCG_EVENT_FLAG_MASK_COMMAND: CGEventFlags = 0x0010_0000;
    /// kVK_ANSI_C
    const KEY_C: CGKeyCode = 8;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceCreate(state_id: CGEventSourceStateID) -> CGEventSourceRef;
        fn CGEventCreateKeyboardEvent(
            source: CGEventSourceRef,
            virtual_key: CGKeyCode,
            key_down: bool,
        ) -> CGEventRef;
        fn CGEventSetFlags(event: CGEventRef, flags: CGEventFlags);
        fn CGEventPost(tap: CGEventTapLocation, event: CGEventRef);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    pub fn post_cmd_c() -> Result<(), String> {
        unsafe {
            let source = CGEventSourceCreate(KCG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE);
            let down = CGEventCreateKeyboardEvent(source, KEY_C, true);
            let up = CGEventCreateKeyboardEvent(source, KEY_C, false);
            if down.is_null() || up.is_null() {
                if !source.is_null() {
                    CFRelease(source as *const c_void);
                }
                if !down.is_null() {
                    CFRelease(down as *const c_void);
                }
                if !up.is_null() {
                    CFRelease(up as *const c_void);
                }
                return Err("CGEventCreateKeyboardEvent returned null".into());
            }
            CGEventSetFlags(down, KCG_EVENT_FLAG_MASK_COMMAND);
            CGEventSetFlags(up, KCG_EVENT_FLAG_MASK_COMMAND);
            CGEventPost(KCG_HID_EVENT_TAP, down);
            CGEventPost(KCG_HID_EVENT_TAP, up);
            CFRelease(down as *const c_void);
            CFRelease(up as *const c_void);
            if !source.is_null() {
                CFRelease(source as *const c_void);
            }
        }
        Ok(())
    }
}

// ─────────────────────────── Windows Ctrl+C send ───────────────────────────

#[cfg(target_os = "windows")]
mod windows_paste {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        VIRTUAL_KEY, VK_C, VK_CONTROL,
    };

    pub fn send_ctrl_c() -> Result<(), String> {
        let mut inputs = [
            keyboard_event(VK_CONTROL, false),
            keyboard_event(VK_C, false),
            keyboard_event(VK_C, true),
            keyboard_event(VK_CONTROL, true),
        ];

        let sent = unsafe { SendInput(&mut inputs, std::mem::size_of::<INPUT>() as i32) };
        if (sent as usize) != inputs.len() {
            return Err(format!("SendInput sent {sent}/{}", inputs.len()));
        }
        Ok(())
    }

    fn keyboard_event(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
        let mut flags = KEYBD_EVENT_FLAGS(0);
        if key_up {
            flags |= KEYEVENTF_KEYUP;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }
}

// ─────────────────────────── front-app label ───────────────────────────

#[cfg(target_os = "macos")]
fn current_front_app() -> Option<String> {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    unsafe {
        let cls = AnyClass::get("NSWorkspace")?;
        let workspace: *mut AnyObject = msg_send![cls, sharedWorkspace];
        if workspace.is_null() {
            return None;
        }
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            return None;
        }
        let name_obj: *mut AnyObject = msg_send![app, localizedName];
        let name = ns_string_to_rust(name_obj);
        let bundle_obj: *mut AnyObject = msg_send![app, bundleIdentifier];
        let bundle = ns_string_to_rust(bundle_obj);
        match (name, bundle) {
            (Some(n), Some(b)) => Some(format!("{n} ({b})")),
            (Some(n), None) => Some(n),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }
}

#[cfg(target_os = "macos")]
unsafe fn ns_string_to_rust(ns_string: *mut objc2::runtime::AnyObject) -> Option<String> {
    use objc2::msg_send;
    if ns_string.is_null() {
        return None;
    }
    let utf8: *const std::os::raw::c_char = unsafe { msg_send![ns_string, UTF8String] };
    if utf8.is_null() {
        return None;
    }
    let cstr = unsafe { std::ffi::CStr::from_ptr(utf8) };
    let s = cstr.to_string_lossy().into_owned();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(target_os = "windows")]
fn current_front_app() -> Option<String> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return None;
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, &mut buf);
        if copied <= 0 {
            return None;
        }
        let title = String::from_utf16_lossy(&buf[..copied as usize]);
        if title.is_empty() {
            None
        } else {
            Some(title)
        }
    }
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
fn current_front_app() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_short_passes_through() {
        let text = "hello world";
        assert_eq!(truncate_selection(text), text);
    }

    #[test]
    fn truncate_long_keeps_head_and_tail() {
        let head: String = "a".repeat(SELECTION_TRUNCATE_HEAD);
        let middle: String = "b".repeat(2_000);
        let tail: String = "c".repeat(SELECTION_TRUNCATE_TAIL);
        let combined = format!("{head}{middle}{tail}");
        let out = truncate_selection(&combined);
        assert!(out.contains("[…truncated…]"));
        assert!(out.starts_with(&"a".repeat(50)));
        assert!(out.ends_with(&"c".repeat(50)));
        // 中段 b 应被裁掉
        assert!(!out.contains(&"b".repeat(20)));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod hover_focus_tests {
    use super::macos_ax::extract_focus_text;

    #[test]
    fn latin_word_at_cursor() {
        let window = "the quick sandbox mechanism isolates";
        let offset = window.find("sandbox").unwrap() + 3;
        assert_eq!(extract_focus_text(window, offset), "sandbox");
    }

    #[test]
    fn cjk_falls_back_to_sentence() {
        let window = "前一句到此。沙箱是一种隔离机制！后面还有别的。";
        let offset = window.chars().position(|c| c == '隔').unwrap();
        assert_eq!(extract_focus_text(window, offset), "沙箱是一种隔离机制！");
    }

    #[test]
    fn punctuation_cursor_takes_sentence_and_long_sentence_clamped() {
        let window = "短句，light 词。";
        let offset = window.chars().position(|c| c == '，').unwrap();
        assert!(!extract_focus_text(window, offset).is_empty());
        let long: String = std::iter::repeat('长').take(400).collect();
        let out = extract_focus_text(&long, 200);
        assert_eq!(out.chars().count(), 160);
    }
}
