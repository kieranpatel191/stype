//! 截图链路:系统 `screencapture` 做交互选区(零依赖、原生手感、无录屏权限弹窗),
//! 本模块只管调度与剪贴板。三个动作:
//! - 区域→剪贴板(⌘4):`screencapture -i -c -x`,系统直接写剪贴板
//! - 区域→标注窗(⌘5):`screencapture -i -x -t png <tmp>`,落盘后开标注窗
//! - 全屏→剪贴板(⌘6):`screencapture -c -x`
//! 标注完成后前端回传 PNG bytes,走 NSPasteboard 写 PNG(复用 objc2,不引 arboard)。
//! 判定成功用「文件是否落盘」而非 exit code:用户按 Esc 取消时不落盘,静默结束。

#[cfg(target_os = "macos")]
use std::process::Command;

/// 冻屏截取:整个主屏瞬间落盘,供冻屏蒙层(原位选区+就地标注)做底。
/// 需要屏幕录制权限(首次系统会自动弹授权;拒绝时文件不落盘,只记日志)。
#[cfg(target_os = "macos")]
pub fn capture_screen_to_file() -> Option<std::path::PathBuf> {
    // 清扫上一轮的冻屏临时文件(全屏 PNG 每张数 MB,不清会在 temp 里越积越多)
    if let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("openless-shot-") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let path = std::env::temp_dir().join(format!(
        "openless-shot-freeze-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_file(&path);
    // -m 只截主屏(多显示器 v1 限主屏);-x 静音
    let status = Command::new("screencapture")
        .args(["-x", "-m", "-t", "png"])
        .arg(&path)
        .status();
    if let Err(e) = status {
        log::warn!("[shot] screencapture 启动失败: {e}");
        return None;
    }
    if path.exists() {
        log::info!("[shot] freeze ok: {}", path.display());
        Some(path)
    } else {
        log::warn!("[shot] 冻屏失败(大概率缺屏幕录制权限:系统设置→隐私与安全性→屏幕录制 勾选 Stype)");
        None
    }
}

/// 全屏截图:进剪贴板 + 可选落盘。
#[cfg(target_os = "macos")]
pub fn capture_full_to_clipboard(save_dir: &str) {
    if save_dir.trim().is_empty() {
        let status = Command::new("screencapture").args(["-c", "-x"]).status();
        match status {
            Ok(s) => log::info!("[shot] full→clipboard done (exit={:?})", s.code()),
            Err(e) => log::warn!("[shot] screencapture 启动失败: {e}"),
        }
        return;
    }
    let tmp = std::env::temp_dir().join(format!("openless-shot-full-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let status = Command::new("screencapture")
        .args(["-x", "-t", "png"])
        .arg(&tmp)
        .status();
    if status.is_err() || !tmp.exists() {
        log::warn!("[shot] 全屏截图失败");
        return;
    }
    finish_capture_with_save(&tmp, save_dir);
}

/// 临时截图 → 剪贴板 + 保存目录,清理临时文件。
#[cfg(target_os = "macos")]
fn finish_capture_with_save(tmp: &std::path::Path, save_dir: &str) {
    match std::fs::read(tmp) {
        Ok(bytes) => {
            if let Err(e) = copy_png_to_clipboard(&bytes) {
                log::warn!("[shot] 剪贴板写入失败: {e}");
            }
            save_png_to_dir(&bytes, save_dir);
        }
        Err(e) => log::warn!("[shot] 读临时截图失败: {e}"),
    }
    let _ = std::fs::remove_file(tmp);
}

/// PNG 落盘到用户指定目录,文件名带时间戳。目录不存在时尝试创建;失败只记日志
/// (剪贴板已成功,保存是增量能力,不打断主链)。
pub fn save_png_to_dir(bytes: &[u8], save_dir: &str) {
    let dir = save_dir.trim();
    if dir.is_empty() {
        return;
    }
    let dir_path = std::path::PathBuf::from(dir);
    if let Err(e) = std::fs::create_dir_all(&dir_path) {
        log::warn!("[shot] 创建保存目录失败 {dir}: {e}");
        return;
    }
    let name = format!("Stype-{}.png", chrono::Local::now().format("%Y%m%d-%H%M%S"));
    let target = dir_path.join(&name);
    match std::fs::write(&target, bytes) {
        Ok(()) => log::info!("[shot] saved {}", target.display()),
        Err(e) => log::warn!("[shot] 保存失败 {}: {e}", target.display()),
    }
}

/// PNG bytes 写系统剪贴板(NSPasteboard,声明 public.png)。
/// 标注窗「复制」用:前端 canvas.toBlob 的 PNG 原样进剪贴板,无需解码。
#[cfg(target_os = "macos")]
pub fn copy_png_to_clipboard(png: &[u8]) -> Result<(), String> {
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    autoreleasepool(|_| unsafe {
        let data_cls = class!(NSData);
        let data: *mut AnyObject =
            msg_send![data_cls, dataWithBytes: png.as_ptr() as *const std::ffi::c_void, length: png.len()];
        if data.is_null() {
            return Err("NSData 创建失败".to_string());
        }
        let pb_cls = class!(NSPasteboard);
        let pasteboard: *mut AnyObject = msg_send![pb_cls, generalPasteboard];
        let _: i64 = msg_send![pasteboard, clearContents];
        let type_str = objc2_foundation::NSString::from_str("public.png");
        let ok: bool = msg_send![pasteboard, setData: data, forType: &*type_str];
        if ok {
            Ok(())
        } else {
            Err("NSPasteboard 写入失败".to_string())
        }
    })
}

#[cfg(not(target_os = "macos"))]
pub fn capture_screen_to_file() -> Option<std::path::PathBuf> {
    None
}
#[cfg(not(target_os = "macos"))]
pub fn capture_full_to_clipboard(_save_dir: &str) {}
#[cfg(not(target_os = "macos"))]
pub fn copy_png_to_clipboard(_png: &[u8]) -> Result<(), String> {
    Err("仅支持 macOS".to_string())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    /// 落盘行为:目录自动创建、文件名 Stype- 前缀、内容原样。
    #[test]
    fn save_png_creates_dir_and_writes_file() {
        let dir = std::env::temp_dir().join(format!("openless-shot-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        super::save_png_to_dir(b"fake-png-bytes", dir.to_str().unwrap());
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .expect("目录应被自动创建")
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(entries.len(), 1);
        let name = entries[0].file_name().to_string_lossy().to_string();
        assert!(name.starts_with("Stype-") && name.ends_with(".png"), "命名不符: {name}");
        assert_eq!(std::fs::read(entries[0].path()).unwrap(), b"fake-png-bytes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 空目录配置 = 不落盘(剪贴板-only 模式)。
    #[test]
    fn save_png_skips_when_dir_empty() {
        super::save_png_to_dir(b"x", "  "); // 只要不 panic、不产生文件即可
    }

    /// 真写剪贴板冒烟(会覆盖用户剪贴板,默认 ignored,手动 --ignored 跑)。
    /// 验证意图:objc2 msg_send 路径真的能把 PNG 放进 NSPasteboard。
    #[test]
    #[ignore]
    fn copy_png_reaches_pasteboard() {
        // 最小合法 1x1 PNG
        let png: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x62, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        super::copy_png_to_clipboard(png).expect("写剪贴板应成功");
        let out = std::process::Command::new("osascript")
            .args(["-e", "clipboard info"])
            .output()
            .expect("osascript");
        let info = String::from_utf8_lossy(&out.stdout);
        assert!(info.contains("PNGf") || info.contains("png"), "剪贴板应含 PNG,实际: {info}");
    }
}
