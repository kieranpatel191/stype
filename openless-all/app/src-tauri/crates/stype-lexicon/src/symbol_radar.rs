//! Active Workspace Code Symbol Radar.
//!
//! Scans active coding project directories with a strict 250-file / 30-second TTL budget
//! to extract high-signal CamelCase / snake_case identifiers for zero-config hotword biasing.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

const CACHE_TTL: Duration = Duration::from_secs(30);
const MAX_SCANNED_ENTRIES: usize = 250;
const MAX_RETURNED_SYMBOLS: usize = 40;

const CODING_APP_KEYWORDS: &[&str] = &[
    "cursor",
    "code",
    "vscode",
    "visual studio",
    "zed",
    "xcode",
    "antigravity",
    "terminal",
    "iterm",
    "warp",
    "ghostty",
    "alacritty",
    "wezterm",
    "intellij",
    "rustrover",
    "pycharm",
    "webstorm",
];

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".venv",
    "venv",
    "__pycache__",
];

const CODE_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "py", "go", "swift", "kt", "java", "c", "cpp", "h", "vue",
    "svelte",
];

struct CachedScan {
    root: PathBuf,
    scanned_at: Instant,
    symbols: Vec<String>,
}

pub struct WorkspaceSymbolRadar {
    cache: Mutex<Option<CachedScan>>,
}

impl Default for WorkspaceSymbolRadar {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceSymbolRadar {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(None),
        }
    }

    pub fn is_coding_app(app_name: Option<&str>, bundle_id: Option<&str>) -> bool {
        let name = app_name.unwrap_or_default().to_ascii_lowercase();
        let bundle = bundle_id.unwrap_or_default().to_ascii_lowercase();
        CODING_APP_KEYWORDS
            .iter()
            .any(|kw| name.contains(kw) || bundle.contains(kw))
    }

    pub fn collect_symbols_for_root(&self, root: &Path) -> Vec<String> {
        {
            let guard = self.cache.lock();
            if let Some(cached) = guard.as_ref() {
                if cached.root == root && cached.scanned_at.elapsed() < CACHE_TTL {
                    return cached.symbols.clone();
                }
            }
        }

        let symbols = scan_directory_symbols(root);
        *self.cache.lock() = Some(CachedScan {
            root: root.to_path_buf(),
            scanned_at: Instant::now(),
            symbols: symbols.clone(),
        });
        symbols
    }
}

fn scan_directory_symbols(root: &Path) -> Vec<String> {
    if !root.is_dir() {
        return Vec::new();
    }
    let mut visited = 0usize;
    let mut stack = vec![(root.to_path_buf(), 0u8)];
    let mut found = BTreeSet::new();

    while let Some((dir, depth)) = stack.pop() {
        if visited >= MAX_SCANNED_ENTRIES || depth > 3 {
            break;
        }
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            visited += 1;
            if visited > MAX_SCANNED_ENTRIES {
                break;
            }
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                if !IGNORED_DIRS.contains(&name) {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !CODE_EXTENSIONS.contains(&ext) {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if is_high_signal_identifier(stem) {
                    found.insert(stem.to_string());
                }
            }
        }
    }

    found.into_iter().take(MAX_RETURNED_SYMBOLS).collect()
}

fn is_high_signal_identifier(stem: &str) -> bool {
    let trimmed = stem.trim_start_matches('_');
    if trimmed.len() < 4 || trimmed.len() > 40 {
        return false;
    }
    if matches!(
        trimmed,
        "index" | "main" | "types" | "utils" | "common" | "tests" | "test" | "config"
    ) {
        return false;
    }
    let has_upper = trimmed.chars().any(|c| c.is_ascii_uppercase());
    let has_sep = trimmed.contains('_') || trimmed.contains('-');
    has_upper || has_sep || trimmed.len() >= 6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_coding_apps_and_extracts_file_stems() {
        assert!(WorkspaceSymbolRadar::is_coding_app(Some("Cursor"), None));
        assert!(!WorkspaceSymbolRadar::is_coding_app(Some("WeChat"), None));

        let radar = WorkspaceSymbolRadar::new();
        let symbols = radar.collect_symbols_for_root(Path::new(env!("CARGO_MANIFEST_DIR")));
        assert!(symbols.contains(&"symbol_radar".to_string()));
        assert!(symbols.contains(&"importers".to_string()));
    }
}
