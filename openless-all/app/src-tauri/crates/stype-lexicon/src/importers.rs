//! Multi-format dictionary importer & exporter:
//! - Rime `.dict.yaml` (`word \t pinyin \t weight`)
//! - Sogou Cell Lexicon `.scel` binary format (UTF-16LE word blocks)
//! - CSV / TSV / line-delimited plain text

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedLexiconItem {
    pub phrase: String,
    pub pronunciation_aliases: Vec<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LexiconImportSummary {
    pub detected_format: String,
    pub parsed_count: usize,
    pub items: Vec<ImportedLexiconItem>,
}

pub fn parse_lexicon_bytes(filename_hint: &str, bytes: &[u8]) -> Result<LexiconImportSummary> {
    let lower_name = filename_hint.trim().to_ascii_lowercase();
    if lower_name.ends_with(".scel") || is_sogou_scel_magic(bytes) {
        let items = parse_sogou_scel(bytes)?;
        return Ok(LexiconImportSummary {
            detected_format: "sogou-scel".to_string(),
            parsed_count: items.len(),
            items,
        });
    }

    let text = String::from_utf8_lossy(bytes);
    if lower_name.ends_with(".dict.yaml")
        || lower_name.ends_with(".yaml")
        || text.contains("\n...\n")
        || text.contains("\r\n...\r\n")
    {
        let items = parse_rime_dict_yaml(&text);
        return Ok(LexiconImportSummary {
            detected_format: "rime-dict-yaml".to_string(),
            parsed_count: items.len(),
            items,
        });
    }

    let items = parse_delimited_text(&text);
    Ok(LexiconImportSummary {
        detected_format: "csv-tsv-lines".to_string(),
        parsed_count: items.len(),
        items,
    })
}

pub fn export_rime_dict_yaml(dict_name: &str, entries: &[(String, Vec<String>)]) -> String {
    let mut out = String::new();
    out.push_str("# Rime dictionary exported by Stype 2.0\n");
    out.push_str("---\n");
    out.push_str(&format!("name: {dict_name}\n"));
    out.push_str("version: \"2.0\"\n");
    out.push_str("sort: by_weight\n");
    out.push_str("...\n");
    for (phrase, aliases) in entries {
        let trimmed = phrase.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(py) = aliases.first().filter(|a| !a.trim().is_empty()) {
            out.push_str(&format!("{trimmed}\t{}\t100\n", py.trim()));
        } else {
            out.push_str(&format!("{trimmed}\t\t100\n"));
        }
    }
    out
}

fn parse_rime_dict_yaml(text: &str) -> Vec<ImportedLexiconItem> {
    let mut in_header = text.trim_start().starts_with("---") || text.contains("\n...\n");
    let mut out = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if in_header {
            if line == "..." {
                in_header = false;
            }
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = raw_line.split('\t').collect();
        let phrase = cols[0].trim();
        if phrase.is_empty() || phrase.chars().count() > 64 {
            continue;
        }
        let mut aliases = Vec::new();
        if let Some(code) = cols.get(1).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            aliases.push(code.to_string());
        }
        out.push(ImportedLexiconItem {
            phrase: phrase.to_string(),
            pronunciation_aliases: aliases,
            note: Some("Rime 导入".to_string()),
        });
    }
    out
}

fn parse_delimited_text(text: &str) -> Vec<ImportedLexiconItem> {
    let mut out = Vec::new();
    for (line_idx, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let sep = if line.contains('\t') { '\t' } else { ',' };
        let cols: Vec<&str> = line.split(sep).map(|s| s.trim().trim_matches('"')).collect();
        let phrase = cols[0];
        if line_idx == 0
            && matches!(
                phrase.to_ascii_lowercase().as_str(),
                "phrase" | "term" | "word" | "词条" | "词汇"
            )
        {
            continue;
        }
        if phrase.is_empty() || phrase.chars().count() > 64 {
            continue;
        }
        let aliases: Vec<String> = cols
            .get(1)
            .map(|s| {
                s.split([';', '|', '/'])
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let note = cols
            .get(2)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        out.push(ImportedLexiconItem {
            phrase: phrase.to_string(),
            pronunciation_aliases: aliases,
            note,
        });
    }
    out
}

fn is_sogou_scel_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[0..4] == b"\x40\x15\x00\x00" && (&bytes[4..8] == b"\x44\x43\x53\x01" || &bytes[4..8] == b"\x45\x43\x53\x01")
}

/// Pure-Rust Sogou `.scel` cell lexicon parser.
fn parse_sogou_scel(bytes: &[u8]) -> Result<Vec<ImportedLexiconItem>> {
    if !is_sogou_scel_magic(bytes) {
        bail!("invalid Sogou .scel header magic");
    }
    let word_offset = if &bytes[4..8] == b"\x44\x43\x53\x01" {
        0x2628usize
    } else {
        0x26c4usize
    };
    if bytes.len() <= word_offset {
        bail!(".scel file truncated before word section");
    }

    let dict_title = decode_utf16le_trimmed(&bytes[0x130.min(bytes.len())..0x338.min(bytes.len())]);
    let note_label = if dict_title.is_empty() {
        "搜狗词库导入".to_string()
    } else {
        format!("搜狗词库: {dict_title}")
    };

    let mut pos = word_offset;
    let mut items = Vec::new();
    let max_items = 50_000usize;

    while pos + 4 <= bytes.len() && items.len() < max_items {
        let same_py_count = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        let py_idx_bytes = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
        pos += 4;

        if same_py_count == 0 || same_py_count > 512 || pos + py_idx_bytes > bytes.len() {
            break;
        }
        // Skip pinyin index array
        pos += py_idx_bytes;

        let mut aborted = false;
        for _ in 0..same_py_count {
            if pos + 2 > bytes.len() {
                aborted = true;
                break;
            }
            let word_byte_len = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
            pos += 2;
            if word_byte_len == 0 || word_byte_len > 256 || pos + word_byte_len > bytes.len() {
                aborted = true;
                break;
            }
            let word = decode_utf16le_trimmed(&bytes[pos..pos + word_byte_len]);
            pos += word_byte_len;

            if pos + 2 > bytes.len() {
                aborted = true;
                break;
            }
            let ext_len = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
            pos += 2;
            if ext_len > 1024 || pos + ext_len > bytes.len() {
                aborted = true;
                break;
            }
            pos += ext_len;

            if !word.is_empty() && items.len() < max_items {
                items.push(ImportedLexiconItem {
                    phrase: word,
                    pronunciation_aliases: Vec::new(),
                    note: Some(note_label.clone()),
                });
            }
        }
        if aborted {
            break;
        }
    }

    Ok(items)
}

fn decode_utf16le_trimmed(raw: &[u8]) -> String {
    let units: Vec<u16> = raw
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rime_dict_yaml_cleanly() {
        let yaml = "---\nname: custom\nversion: \"1.0\"\n...\nClaude\tkelao de\t100\nFinalizeOrderGuard\t\t50\n";
        let summary = parse_lexicon_bytes("custom.dict.yaml", yaml.as_bytes()).unwrap();
        assert_eq!(summary.detected_format, "rime-dict-yaml");
        assert_eq!(summary.parsed_count, 2);
        assert_eq!(summary.items[0].phrase, "Claude");
        assert_eq!(summary.items[0].pronunciation_aliases, vec!["kelao de"]);
    }

    #[test]
    fn parses_synthetic_sogou_scel_binary() {
        let mut scel = vec![0u8; 0x2628];
        scel[0..4].copy_from_slice(b"\x40\x15\x00\x00");
        scel[4..8].copy_from_slice(b"\x44\x43\x53\x01");
        // Write 1 homophone group with 1 word ("千问" in UTF-16LE)
        scel.extend_from_slice(&1u16.to_le_bytes()); // same_py_count = 1
        scel.extend_from_slice(&4u16.to_le_bytes()); // py_idx_bytes = 4
        scel.extend_from_slice(&[1, 0, 2, 0]); // dummy py indices
        let word_utf16: Vec<u8> = "千问"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        scel.extend_from_slice(&(word_utf16.len() as u16).to_le_bytes());
        scel.extend_from_slice(&word_utf16);
        scel.extend_from_slice(&10u16.to_le_bytes()); // ext_len = 10
        scel.extend_from_slice(&[0u8; 10]);

        let summary = parse_lexicon_bytes("ai_terms.scel", &scel).unwrap();
        assert_eq!(summary.detected_format, "sogou-scel");
        assert_eq!(summary.parsed_count, 1);
        assert_eq!(summary.items[0].phrase, "千问");
    }
}
