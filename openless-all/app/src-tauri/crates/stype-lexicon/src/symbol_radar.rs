//! Active Workspace Code Symbol Radar.
//!
//! Scans active coding project directories with a strict 250-file / 30-second TTL budget
//! to extract high-signal CamelCase / snake_case identifiers for zero-config hotword biasing.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRadarInspection {
    pub enabled: bool,
    pub detected_app: Option<String>,
    pub active_root: Option<String>,
    pub active_file: Option<String>,
    pub symbols: Vec<String>,
    pub configured_roots: Vec<String>,
}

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
        if is_unbounded_system_dir(root, None) {
            return Vec::new();
        }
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

    pub fn invalidate_cache(&self) {
        *self.cache.lock() = None;
    }

    /// Resolves the best active workspace project root + exported identifiers using:
    /// 1. Active editor file (`AXDocument`) walking up to `.git` / `Cargo.toml` / `package.json`
    /// 2. Active IDE window title (`AXTitle`, e.g. `"dictation.rs — Stype-1.3.22"`) matched against
    ///    user-pinned `configured_roots` and common dev folders (`~/Desktop/myappcode`, `~/Developer`, etc.)
    /// 3. User-pinned `configured_roots`
    /// 4. Process `cwd` ONLY when it is a real project directory (never `"/"` or bare `$HOME`).
    pub fn collect_for_ide_context(
        &self,
        configured_roots: &[String],
        active_file: Option<&Path>,
        window_title: Option<&str>,
        home_dir: Option<&Path>,
    ) -> (Option<PathBuf>, Vec<String>) {
        let mut combined = Vec::new();

        if let Some(file_path) = active_file.filter(|p| p.is_file()) {
            for sym in extract_file_exported_symbols(file_path) {
                if !combined.iter().any(|s: &String| s.eq_ignore_ascii_case(&sym)) {
                    combined.push(sym);
                }
            }
        }

        let resolved_root = resolve_workspace_root_from_hints(
            configured_roots,
            active_file,
            window_title,
            home_dir,
        );

        if let Some(ref root) = resolved_root {
            for sym in self.collect_symbols_for_root(root) {
                if !combined.iter().any(|s| s.eq_ignore_ascii_case(&sym)) {
                    combined.push(sym);
                }
                if combined.len() >= MAX_RETURNED_SYMBOLS {
                    break;
                }
            }
        }

        combined.truncate(MAX_RETURNED_SYMBOLS);
        (resolved_root, combined)
    }
}

const PROJECT_ROOT_MARKERS: &[&str] = &[
    ".git",
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "CMakeLists.txt",
];

fn is_unbounded_system_dir(path: &Path, home_dir: Option<&Path>) -> bool {
    let clean = path.as_os_str();
    if clean.is_empty() || path == Path::new("/") || path == Path::new("/Users") || path == Path::new("/Applications") {
        return true;
    }
    if let Some(home) = home_dir {
        if path == home {
            return true;
        }
    }
    false
}

pub fn find_project_root_upward(start: &Path, home_dir: Option<&Path>) -> Option<PathBuf> {
    let mut cur = if start.is_file() {
        start.parent()?
    } else {
        start
    };
    for _ in 0..10 {
        if is_unbounded_system_dir(cur, home_dir) {
            break;
        }
        if PROJECT_ROOT_MARKERS.iter().any(|m| cur.join(m).exists()) {
            return Some(cur.to_path_buf());
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }
    start
        .parent()
        .filter(|p| !is_unbounded_system_dir(p, home_dir) && p.is_dir())
        .map(Path::to_path_buf)
}

pub fn resolve_workspace_root_from_hints(
    configured_roots: &[String],
    active_file: Option<&Path>,
    window_title: Option<&str>,
    home_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(file) = active_file.filter(|p| p.exists()) {
        if let Some(root) = find_project_root_upward(file, home_dir) {
            return Some(root);
        }
    }

    let cleaned_configured: Vec<PathBuf> = configured_roots
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir() && !is_unbounded_system_dir(p, home_dir))
        .collect();

    if let Some(title) = window_title.map(str::trim).filter(|t| !t.is_empty()) {
        let tokens: Vec<String> = title
            .split(['—', '–', '|', '·', '/', '\\', '[', ']', '(', ')'])
            .flat_map(|seg| seg.split(" - "))
            .map(|s| s.trim())
            .filter(|s| s.len() >= 2 && s.len() <= 64)
            .map(|s| s.to_string())
            .collect();

        for cfg_root in &cleaned_configured {
            if let Some(name) = cfg_root.file_name().and_then(|n| n.to_str()) {
                if tokens.iter().any(|tok| tok.eq_ignore_ascii_case(name)) {
                    return Some(cfg_root.clone());
                }
            }
            for tok in &tokens {
                let child = cfg_root.join(tok);
                if child.is_dir() {
                    return Some(child);
                }
            }
        }

        if let Some(home) = home_dir {
            let search_bases = [
                home.join("Desktop/myappcode"),
                home.join("Desktop"),
                home.join("Developer"),
                home.join("Projects"),
                home.join("Code"),
                home.join("Documents"),
                home.join("workspace"),
            ];
            for base in &search_bases {
                if !base.is_dir() {
                    continue;
                }
                for tok in &tokens {
                    let candidate = base.join(tok);
                    if candidate.is_dir() && !is_unbounded_system_dir(&candidate, home_dir) {
                        return Some(candidate);
                    }
                }
            }
        }
    }

    if let Some(first_cfg) = cleaned_configured.into_iter().next() {
        return Some(first_cfg);
    }

    if let Ok(cwd) = std::env::current_dir() {
        if !is_unbounded_system_dir(&cwd, home_dir)
            && PROJECT_ROOT_MARKERS.iter().any(|m| cwd.join(m).exists())
        {
            return Some(cwd);
        }
    }

    // Fallback for AI Coding Hubs (e.g. Antigravity Agent Manager) whose window title is a
    // conversation title rather than a folder name: pick the most recently modified git project
    // among direct children of `~/Desktop/myappcode` or `~/Developer` (bounded non-recursive stat).
    if let Some(home) = home_dir {
        let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
        for base in [
            home.join("Desktop/myappcode"),
            home.join("Developer"),
            home.join("Projects"),
        ] {
            let Ok(entries) = std::fs::read_dir(&base) else {
                continue;
            };
            for entry in entries.flatten().take(30) {
                let candidate = entry.path();
                if !candidate.is_dir() || is_unbounded_system_dir(&candidate, home_dir) {
                    continue;
                }
                if !PROJECT_ROOT_MARKERS
                    .iter()
                    .any(|m| candidate.join(m).exists())
                {
                    continue;
                }
                let mtime = candidate
                    .join(".git")
                    .metadata()
                    .or_else(|_| entry.metadata())
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                if newest.as_ref().is_none_or(|(best, _)| mtime > *best) {
                    newest = Some((mtime, candidate));
                }
            }
        }
        if let Some((_, best_dir)) = newest {
            return Some(best_dir);
        }
    }

    None
}

pub fn extract_file_exported_symbols(file_path: &Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(file_path) else {
        return Vec::new();
    };
    let slice = if bytes.len() > 65_536 {
        &bytes[..65_536]
    } else {
        &bytes[..]
    };
    let text = String::from_utf8_lossy(slice);
    let mut found = BTreeSet::new();
    const KEYWORDS: &[&str] = &[
        "struct ",
        "enum ",
        "trait ",
        "fn ",
        "interface ",
        "type ",
        "class ",
        "function ",
        "const ",
        "def ",
    ];

    for line in text.lines().take(900) {
        let trimmed = line.trim();
        if trimmed.starts_with("//") || trimmed.starts_with('#') || trimmed.starts_with('*') {
            continue;
        }
        for kw in KEYWORDS {
            if let Some(pos) = trimmed.find(kw) {
                let after = &trimmed[pos + kw.len()..];
                let ident: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if is_high_signal_identifier(&ident) {
                    found.insert(ident);
                }
            }
        }
        if found.len() >= 24 {
            break;
        }
    }
    found.into_iter().collect()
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

    #[test]
    fn resolves_project_root_from_active_file_and_extracts_code_symbols() {
        let this_file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/symbol_radar.rs");
        let radar = WorkspaceSymbolRadar::new();
        let (root, syms) = radar.collect_for_ide_context(&[], Some(&this_file), None, None);
        assert!(root.is_some());
        assert!(syms.contains(&"WorkspaceSymbolRadar".to_string()));
        assert!(syms.contains(&"WorkspaceRadarInspection".to_string()));
        // Never scans root `/`
        assert!(radar.collect_symbols_for_root(Path::new("/")).is_empty());
    }
}
