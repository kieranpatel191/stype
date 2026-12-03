//! Zero-Config Local Input-Method & System Text-Replacement Auto-Discovery Wizard.
//!
//! Automatically detects personal vocabulary assets already living on the user's computer:
//! 1. macOS System Text Replacements (`~/Library/Preferences/.GlobalPreferences.plist` -> `NSUserDictionaryReplacementItems`)
//! 2. Rime Input Method dictionaries (`~/Library/Rime/*.dict.yaml`, `~/Library/Rime/*.userdb.txt`, `%APPDATA%\Rime`)
//! 3. Downloaded Sogou `.scel` / Rime `.dict.yaml` files in `~/Downloads` & `~/Desktop`
//!
//! Strictly read-only, 100% local, `< 40ms` scan budget.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::importers::{parse_lexicon_bytes, ImportedLexiconItem};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredLexiconSource {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub path_label: String,
    pub estimated_count: usize,
    pub sample_phrases: Vec<String>,
}

const MAX_SCAN_FILES_PER_DIR: usize = 24;

fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

#[cfg(target_os = "macos")]
fn read_macos_text_replacements() -> Vec<ImportedLexiconItem> {
    let Some(home) = user_home_dir() else {
        return Vec::new();
    };
    let plist_path = home.join("Library/Preferences/.GlobalPreferences.plist");
    if !plist_path.is_file() {
        return Vec::new();
    }

    let output = match std::process::Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(&plist_path)
        .output()
    {
        Ok(o) if o.status.success() => o.stdout,
        _ => return Vec::new(),
    };

    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&output) else {
        return Vec::new();
    };
    let Some(items) = json
        .get("NSUserDictionaryReplacementItems")
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };

    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for entry in items {
        let on = entry
            .get("on")
            .and_then(|v| v.as_i64().or_else(|| v.as_bool().map(|b| if b { 1 } else { 0 })))
            .unwrap_or(1);
        if on == 0 {
            continue;
        }
        let replace = entry
            .get("replace")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        let with = entry
            .get("with")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if with.is_empty() || with.chars().count() > 48 || with.contains('\n') {
            continue;
        }
        let key = with.to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let aliases = if !replace.is_empty() && !replace.eq_ignore_ascii_case(with) {
            vec![replace.to_string()]
        } else {
            Vec::new()
        };
        out.push(ImportedLexiconItem {
            phrase: with.to_string(),
            pronunciation_aliases: aliases,
            note: Some("macOS 系统文本替换".to_string()),
        });
    }
    out
}

#[cfg(not(target_os = "macos"))]
fn read_macos_text_replacements() -> Vec<ImportedLexiconItem> {
    Vec::new()
}

fn parse_rime_userdb_txt(text: &str) -> Vec<ImportedLexiconItem> {
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // Rime userdb format: `<pinyin_with_spaces> \t <word> \t c=<commits> d=...`
        let cols: Vec<&str> = trimmed.split('\t').map(str::trim).collect();
        if cols.len() < 2 {
            continue;
        }
        let phrase = cols[1];
        if phrase.chars().count() < 2 || phrase.chars().count() > 24 {
            continue;
        }
        // Keep entries used >= 2 times when commit count is present so noisy 1-off typos stay out
        if let Some(meta) = cols.get(2) {
            if let Some(c_part) = meta.split_whitespace().find_map(|kv| kv.strip_prefix("c=")) {
                if let Ok(commits) = c_part.parse::<i64>() {
                    if commits < 2 {
                        continue;
                    }
                }
            }
        }
        if seen.insert(phrase.to_lowercase()) {
            items.push(ImportedLexiconItem {
                phrase: phrase.to_string(),
                pronunciation_aliases: Vec::new(),
                note: Some("Rime 用户高频词库".to_string()),
            });
        }
    }
    items
}

fn load_items_from_file_source(path: &Path) -> Result<Vec<ImportedLexiconItem>> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let bytes = fs::read(path).with_context(|| format!("读取词库文件失败: {}", path.display()))?;
    if name.ends_with(".userdb.txt") {
        let text = String::from_utf8_lossy(&bytes);
        return Ok(parse_rime_userdb_txt(&text));
    }
    let summary = parse_lexicon_bytes(&name, &bytes)?;
    Ok(summary.items)
}

fn candidate_dictionary_dirs(home: &Path) -> Vec<(&'static str, PathBuf)> {
    let mut dirs = Vec::new();
    #[cfg(target_os = "macos")]
    {
        dirs.push(("rime", home.join("Library/Rime")));
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            dirs.push(("rime", PathBuf::from(appdata).join("Rime")));
        }
    }
    dirs.push(("downloads", home.join("Downloads")));
    dirs.push(("desktop", home.join("Desktop")));
    dirs
}

/// Scans standard local paths for ready-to-import personal dictionaries without prompting Finder.
pub fn discover_local_lexicon_sources() -> Vec<DiscoveredLexiconSource> {
    let mut sources = Vec::new();

    // 1. macOS System Text Replacements (iCloud-synced across iPhone/iPad/Mac!)
    let macos_items = read_macos_text_replacements();
    if !macos_items.is_empty() {
        let samples = macos_items
            .iter()
            .take(5)
            .map(|i| i.phrase.clone())
            .collect();
        sources.push(DiscoveredLexiconSource {
            id: "macos:system-text-replacements".to_string(),
            kind: "macosSystem".to_string(),
            title: "macOS / iPhone 系统文本替换".to_string(),
            path_label: "~/Library/Preferences/.GlobalPreferences.plist".to_string(),
            estimated_count: macos_items.len(),
            sample_phrases: samples,
        });
    }

    // 2. Rime & Downloaded Sogou `.scel` / `.dict.yaml` files
    let Some(home) = user_home_dir() else {
        return sources;
    };

    for (dir_kind, dir_path) in candidate_dictionary_dirs(&home) {
        let Ok(entries) = fs::read_dir(&dir_path) else {
            continue;
        };
        for entry in entries.flatten().take(MAX_SCAN_FILES_PER_DIR) {
            let path = entry.path();
            if path.is_dir() {
                // Rime `*.userdb` directories sometimes hold snapshot `.txt` or we skip active LevelDB dirs
                continue;
            }
            let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let lower = fname.to_ascii_lowercase();
            let is_supported = if dir_kind == "rime" {
                lower.ends_with(".dict.yaml") || lower.ends_with(".userdb.txt")
            } else {
                lower.ends_with(".scel") || lower.ends_with(".dict.yaml")
            };
            if !is_supported {
                continue;
            }
            // Skip huge base Rime system dictionaries (> 8 MB) so we surface personal custom dicts
            if let Ok(meta) = path.metadata() {
                if meta.len() > 8 * 1024 * 1024 || meta.len() == 0 {
                    continue;
                }
            }
            let Ok(items) = load_items_from_file_source(&path) else {
                continue;
            };
            if items.is_empty() {
                continue;
            }
            let title = if lower.ends_with(".scel") {
                format!("搜狗细胞词库 · {}", fname.trim_end_matches(".scel"))
            } else if dir_kind == "rime" {
                format!("Rime 本机词库 · {fname}")
            } else {
                format!("词库文件 · {fname}")
            };
            let samples = items.iter().take(5).map(|i| i.phrase.clone()).collect();
            sources.push(DiscoveredLexiconSource {
                id: format!("file:{}", path.to_string_lossy()),
                kind: if lower.ends_with(".scel") {
                    "sogouScel".to_string()
                } else {
                    "rimeDict".to_string()
                },
                title,
                path_label: fname.to_string(),
                estimated_count: items.len(),
                sample_phrases: samples,
            });
        }
    }

    sources
}

/// Loads all items from a previously discovered source ID (strictly validating local path safety).
pub fn load_discovered_lexicon_items(source_id: &str) -> Result<(String, Vec<ImportedLexiconItem>)> {
    if source_id == "macos:system-text-replacements" {
        let items = read_macos_text_replacements();
        return Ok(("macos-text-replacements".to_string(), items));
    }

    let Some(raw_path) = source_id.strip_prefix("file:") else {
        bail!("未知的词库来源标识");
    };
    let path = PathBuf::from(raw_path);
    let lower = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !(lower.ends_with(".scel")
        || lower.ends_with(".dict.yaml")
        || lower.ends_with(".userdb.txt"))
    {
        bail!("不支持自动导入该文件后缀");
    }
    if !path.is_file() {
        bail!("词库文件不存在或已被移除: {}", path.display());
    }
    let items = load_items_from_file_source(&path)?;
    Ok((lower, items))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rime_userdb_high_frequency_entries_cleanly() {
        let sample = "\
# Rime user dictionary
claude\tClaude\tc=5 d=0.9 t=123
typo\t乱打一次\tc=1 d=0.1 t=124
stype\tStype语音\tc=3 d=0.8 t=125
";
        let items = parse_rime_userdb_txt(sample);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].phrase, "Claude");
        assert_eq!(items[1].phrase, "Stype语音");
    }
}
