//! 跨平台主流应用六大分类预设目录（AppCatalog）。
//!
//! 免去用户手工查询 macOS Bundle ID（如 `com.todesktop.230313mzl4w4u92`）或 Windows
//! 进程名的繁琐步骤，支持在风格路由页一键将整类软件（编程/聊天/邮件/笔记/办公/浏览器）
//! 绑定到任意风格包，并在纯应用绑定模式下无需口述特定触发词即可自动切换风格。
//!
//! 叶子模块约束：仅依赖 `crate::types`。

use crate::types::{AppCatalogCategory, AppCatalogEntry};

pub fn builtin_app_catalog() -> Vec<AppCatalogCategory> {
    vec![
        AppCatalogCategory {
            id: "coding_ide".into(),
            matchers: vec![
                "cursor".into(),
                "com.todesktop.230313mzl4w4u92".into(),
                "visual studio code".into(),
                "com.microsoft.vscode".into(),
                "antigravity".into(),
                "windsurf".into(),
                "zed".into(),
                "dev.zed.zed".into(),
                "xcode".into(),
                "com.apple.dt.xcode".into(),
                "jetbrains".into(),
                "intellij".into(),
                "pycharm".into(),
                "webstorm".into(),
                "goland".into(),
                "iterm".into(),
                "warp".into(),
                "ghostty".into(),
                "terminal".into(),
                "com.apple.terminal".into(),
                "codex".into(),
                "claude".into(),
            ],
            apps: vec![
                entry("Cursor", "com.todesktop.230313mzl4w4u92"),
                entry("VS Code", "com.microsoft.VSCode"),
                entry("Antigravity", "antigravity"),
                entry("Windsurf", "windsurf"),
                entry("Zed", "dev.zed.Zed"),
                entry("Xcode", "com.apple.dt.Xcode"),
                entry("JetBrains IDEs", "com.jetbrains"),
                entry("iTerm2 / Warp / Ghostty / Terminal", "terminal"),
            ],
        },
        AppCatalogCategory {
            id: "instant_messaging".into(),
            matchers: vec![
                "微信".into(),
                "wechat".into(),
                "com.tencent.xinwechat".into(),
                "飞书".into(),
                "feishu".into(),
                "lark".into(),
                "com.electron.lark".into(),
                "钉钉".into(),
                "dingtalk".into(),
                "slack".into(),
                "com.tinyspeck.slackmacgap".into(),
                "discord".into(),
                "telegram".into(),
                "qq".into(),
                "messages".into(),
                "com.apple.mobilesms".into(),
            ],
            apps: vec![
                entry("WeChat / 微信", "com.tencent.xinWeChat"),
                entry("Feishu / 飞书", "com.electron.lark"),
                entry("DingTalk / 钉钉", "dingtalk"),
                entry("Slack", "com.tinyspeck.slackmacgap"),
                entry("Discord", "com.hnc.Discord"),
                entry("Telegram", "ru.keepcoder.Telegram"),
                entry("iMessage", "com.apple.MobileSMS"),
            ],
        },
        AppCatalogCategory {
            id: "email_client".into(),
            matchers: vec![
                "mail".into(),
                "com.apple.mail".into(),
                "outlook".into(),
                "com.microsoft.outlook".into(),
                "spark".into(),
                "readdle.smartemail".into(),
                "thunderbird".into(),
                "foxmail".into(),
                "mimestream".into(),
            ],
            apps: vec![
                entry("Apple Mail", "com.apple.mail"),
                entry("Microsoft Outlook", "com.microsoft.Outlook"),
                entry("Spark", "com.readdle.smartemail-Mac"),
                entry("Mimestream", "com.mimestream.Mimestream"),
                entry("Thunderbird / Foxmail", "thunderbird"),
            ],
        },
        AppCatalogCategory {
            id: "notes_knowledge".into(),
            matchers: vec![
                "notion".into(),
                "notion.id".into(),
                "obsidian".into(),
                "md.obsidian".into(),
                "notes".into(),
                "备忘录".into(),
                "com.apple.notes".into(),
                "craft".into(),
                "logseq".into(),
                "bear".into(),
                "typora".into(),
                "语雀".into(),
                "yuque".into(),
            ],
            apps: vec![
                entry("Notion", "notion.id"),
                entry("Obsidian", "md.obsidian"),
                entry("Apple Notes / 备忘录", "com.apple.Notes"),
                entry("Craft", "com.lukilabs.lukiapp"),
                entry("Logseq / Bear / Typora", "typora"),
            ],
        },
        AppCatalogCategory {
            id: "docs_collab".into(),
            matchers: vec![
                "word".into(),
                "com.microsoft.word".into(),
                "wps".into(),
                "com.kingsoft.wpsoffice.mac".into(),
                "pages".into(),
                "com.apple.iwork.pages".into(),
                "linear".into(),
                "com.linear".into(),
                "figma".into(),
                "com.figma.desktop".into(),
                "keynote".into(),
                "powerpoint".into(),
            ],
            apps: vec![
                entry("Microsoft Word", "com.microsoft.Word"),
                entry("WPS Office", "com.kingsoft.wpsoffice.mac"),
                entry("Apple Pages / Keynote", "com.apple.iWork.Pages"),
                entry("Linear", "com.linear"),
                entry("Figma", "com.figma.Desktop"),
            ],
        },
        AppCatalogCategory {
            id: "web_browser".into(),
            matchers: vec![
                "google chrome".into(),
                "com.google.chrome".into(),
                "arc".into(),
                "company.thebrowser.browser".into(),
                "safari".into(),
                "com.apple.safari".into(),
                "microsoft edge".into(),
                "com.microsoft.edgemac".into(),
                "brave".into(),
                "firefox".into(),
                "org.mozilla.firefox".into(),
            ],
            apps: vec![
                entry("Google Chrome", "com.google.Chrome"),
                entry("Arc", "company.thebrowser.Browser"),
                entry("Safari", "com.apple.Safari"),
                entry("Microsoft Edge", "com.microsoft.edgemac"),
                entry("Brave / Firefox", "org.mozilla.firefox"),
            ],
        },
    ]
}

fn entry(name: &str, matcher: &str) -> AppCatalogEntry {
    AppCatalogEntry {
        name: name.to_string(),
        matcher: matcher.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_covers_six_core_categories_with_non_empty_lowercase_matchers() {
        let categories = builtin_app_catalog();
        assert_eq!(categories.len(), 6);
        let ids: Vec<&str> = categories.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "coding_ide",
                "instant_messaging",
                "email_client",
                "notes_knowledge",
                "docs_collab",
                "web_browser"
            ]
        );
        for cat in &categories {
            assert!(!cat.matchers.is_empty());
            assert!(!cat.apps.is_empty());
            for m in &cat.matchers {
                assert_eq!(m, &m.to_lowercase(), "matcher `{m}` must be lowercase");
            }
        }
    }
}
