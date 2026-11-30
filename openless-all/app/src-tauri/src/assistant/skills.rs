use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};

use crate::persistence::{atomic_write, data_dir};

const ASSISTANT_DIR: &str = "assistant";
const SKILLS_DIR: &str = "skills";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AssistantSkillSummary {
    pub name: String,
    pub description: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AssistantSkill {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub allowed_commands: Vec<String>,
    pub enabled: bool,
    pub body: String,
    pub path: PathBuf,
}

pub struct AssistantSkillStore {
    root: PathBuf,
}

impl AssistantSkillStore {
    pub fn new() -> Result<Self> {
        Self::new_at(data_dir()?.join(ASSISTANT_DIR).join(SKILLS_DIR))
    }

    pub fn new_at(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root)
            .with_context(|| format!("create skills dir failed: {}", root.display()))?;
        Ok(Self { root })
    }

    /// skills 目录绝对路径(供"在 Finder 中打开"等 UI 操作用)。
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn list(&self) -> Result<Vec<AssistantSkillSummary>> {
        let mut skills = Vec::new();
        for entry in fs::read_dir(&self.root)
            .with_context(|| format!("read skills dir failed: {}", self.root.display()))?
        {
            let entry = entry?;
            let path = entry.path().join("SKILL.md");
            if !path.exists() {
                continue;
            }
            let skill = parse_skill_file(&path)?;
            if skill.enabled {
                skills.push(AssistantSkillSummary {
                    name: skill.name,
                    description: skill.description,
                    enabled: skill.enabled,
                });
            }
        }
        skills.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(skills)
    }

    pub fn list_all(&self) -> Result<Vec<AssistantSkill>> {
        let mut skills = Vec::new();
        for entry in fs::read_dir(&self.root)
            .with_context(|| format!("read skills dir failed: {}", self.root.display()))?
        {
            let entry = entry?;
            let path = entry.path().join("SKILL.md");
            if path.exists() {
                skills.push(parse_skill_file(&path)?);
            }
        }
        skills.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(skills)
    }

    pub fn view(&self, name: &str) -> Result<AssistantSkill> {
        let path = self.skill_path(name)?;
        parse_skill_file(&path)
    }

    pub fn save(&self, name: &str, content: &str) -> Result<AssistantSkill> {
        validate_skill_name(name)?;
        let dir = self.root.join(name);
        fs::create_dir_all(&dir).with_context(|| format!("create skill dir failed: {name}"))?;
        let path = dir.join("SKILL.md");
        atomic_write(&path, content.as_bytes())?;
        parse_skill_file(&path)
    }

    fn skill_path(&self, name: &str) -> Result<PathBuf> {
        validate_skill_name(name)?;
        let path = self.root.join(name).join("SKILL.md");
        if !path.exists() {
            return Err(anyhow!("skill not found: {name}"));
        }
        Ok(path)
    }
}

pub fn parse_skill_file(path: &Path) -> Result<AssistantSkill> {
    let text =
        fs::read_to_string(path).with_context(|| format!("read failed: {}", path.display()))?;
    let (frontmatter, body) = split_frontmatter(&text);
    let mut name = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("skill")
        .to_string();
    let mut description = String::new();
    let mut allowed_commands = Vec::new();
    let mut enabled = true;

    if let Some(fm) = frontmatter {
        let lines: Vec<&str> = fm.lines().collect();
        let mut idx = 0;
        while idx < lines.len() {
            let line = lines[idx].trim();
            idx += 1;
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(value) = line.strip_prefix("name:") {
                name = unquote(value.trim()).to_string();
                continue;
            }
            if let Some(value) = line.strip_prefix("description:") {
                description = unquote(value.trim()).to_string();
                continue;
            }
            if let Some(value) = line.strip_prefix("enabled:") {
                enabled = !matches!(value.trim(), "false" | "False" | "FALSE" | "0");
                continue;
            }
            if let Some(value) = line.strip_prefix("allowed-commands:") {
                let trimmed = value.trim();
                if trimmed.starts_with('[') && trimmed.ends_with(']') {
                    allowed_commands.extend(parse_inline_list(trimmed));
                    continue;
                }
                while idx < lines.len() {
                    let item = lines[idx].trim();
                    if let Some(value) = item.strip_prefix('-') {
                        allowed_commands.push(unquote(value.trim()).to_string());
                        idx += 1;
                    } else if item.is_empty() {
                        idx += 1;
                    } else {
                        break;
                    }
                }
            }
        }
    }

    if description.is_empty() {
        description = body.lines().find_map(non_empty_line).unwrap_or_default();
    }
    allowed_commands.retain(|cmd| !cmd.trim().is_empty());
    allowed_commands.sort();
    allowed_commands.dedup();

    Ok(AssistantSkill {
        name,
        description,
        allowed_commands,
        enabled,
        body: text,
        path: path.to_path_buf(),
    })
}

fn split_frontmatter(text: &str) -> (Option<&str>, &str) {
    let Some(rest) = text.strip_prefix("---") else {
        return (None, text);
    };
    let rest = rest.strip_prefix('\n').unwrap_or(rest);
    if let Some(end) = rest.find("\n---") {
        let body = &rest[end + "\n---".len()..];
        return (Some(&rest[..end]), body.strip_prefix('\n').unwrap_or(body));
    }
    (None, text)
}

fn parse_inline_list(value: &str) -> Vec<String> {
    value
        .trim_matches(|c| c == '[' || c == ']')
        .split(',')
        .map(|item| unquote(item.trim()).to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

fn unquote(value: &str) -> &str {
    value.trim().trim_matches('"').trim_matches('\'').trim()
}

fn non_empty_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        None
    } else {
        Some(trimmed.chars().take(120).collect())
    }
}

fn validate_skill_name(name: &str) -> Result<()> {
    let valid = !name.trim().is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    if valid {
        Ok(())
    } else {
        Err(anyhow!("invalid skill name"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_frontmatter_name_description_allowed_commands_and_enabled() {
        let root =
            std::env::temp_dir().join(format!("openless-assistant-skill-{}", std::process::id()));
        let dir = root.join("mchat");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("SKILL.md");
        fs::write(
            &path,
            r#"---
name: mchat
description: 发送 mchat 消息
enabled: true
allowed-commands:
  - mchat send
  - mchat unread
---
# MChat
正文
"#,
        )
        .unwrap();

        let skill = parse_skill_file(&path).unwrap();
        assert_eq!(skill.name, "mchat");
        assert_eq!(skill.description, "发送 mchat 消息");
        assert_eq!(skill.allowed_commands, vec!["mchat send", "mchat unread"]);
        assert!(skill.enabled);
        assert!(skill.body.contains("# MChat"));
        let _ = fs::remove_dir_all(root);
    }
}
