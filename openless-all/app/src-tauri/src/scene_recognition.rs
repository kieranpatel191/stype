use std::cmp::Ordering;
use std::time::Instant;

use crate::types::{
    SceneRecognitionMode, SceneRecognitionPrefs, SceneRecognitionRouteSnapshot,
    SceneRecognitionRule, SceneRecognitionRuleMode, StylePack,
    BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID, BUILTIN_STYLE_PACK_EXPERT_FASHION_ART_ID,
    BUILTIN_STYLE_PACK_EXPERT_VISUAL_PROMPT_ID, BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID,
};

pub struct SceneRecognitionInput<'a> {
    pub prefs: &'a SceneRecognitionPrefs,
    pub base_style_pack_id: &'a str,
    pub raw_text: &'a str,
    pub front_app: Option<&'a str>,
    pub app_profile_id: Option<&'a str>,
    pub enabled_packs: &'a [StylePack],
}

pub fn route_scene_recognition(
    input: SceneRecognitionInput<'_>,
) -> Option<SceneRecognitionRouteSnapshot> {
    let started_at = Instant::now();
    if input.prefs.global_mode == SceneRecognitionMode::Off {
        return None;
    }

    let normalized_text = normalize(input.raw_text);
    if normalized_text.is_empty() {
        return None;
    }
    let normalized_app = normalize(
        &[
            input.front_app.unwrap_or_default(),
            input.app_profile_id.unwrap_or_default(),
        ]
        .join(" "),
    );

    let candidates = input
        .prefs
        .rules
        .iter()
        .enumerate()
        .filter_map(|(rule_index, rule)| {
            evaluate_rule(
                rule,
                rule_index,
                input.prefs.global_mode,
                input.base_style_pack_id,
                &normalized_text,
                &normalized_app,
                input.enabled_packs,
                started_at,
            )
        })
        .collect::<Vec<_>>();

    select_candidate_with_context_guard(
        &candidates,
        input,
        &normalized_text,
        &normalized_app,
        started_at,
    )
    .map(|candidate| candidate.route)
}

#[derive(Clone)]
struct SceneRecognitionCandidate {
    route: SceneRecognitionRouteSnapshot,
    trigger_count: usize,
    app_count: usize,
    rule_index: usize,
    matched_triggers: Vec<String>,
}

fn compare_candidates(
    left: &SceneRecognitionCandidate,
    right: &SceneRecognitionCandidate,
) -> Ordering {
    left.route
        .confidence
        .cmp(&right.route.confidence)
        .then_with(|| left.app_count.cmp(&right.app_count))
        .then_with(|| left.trigger_count.cmp(&right.trigger_count))
        .then_with(|| right.rule_index.cmp(&left.rule_index))
}

fn evaluate_rule(
    rule: &SceneRecognitionRule,
    rule_index: usize,
    global_mode: SceneRecognitionMode,
    base_style_pack_id: &str,
    normalized_text: &str,
    normalized_app: &str,
    enabled_packs: &[StylePack],
    started_at: Instant,
) -> Option<SceneRecognitionCandidate> {
    if !rule.enabled || rule.style_pack_id.trim().is_empty() {
        return None;
    }
    if rule.style_pack_id == base_style_pack_id {
        return None;
    }
    let mode = effective_mode(rule.mode, global_mode)?;
    let pack = enabled_packs
        .iter()
        .find(|pack| pack.enabled && pack.id == rule.style_pack_id)?;
    if matches_any(&rule.exclude_phrases, normalized_text) {
        return None;
    }

    let matched_apps = matched_needles(&rule.app_matchers, normalized_app);
    let (matched_triggers, app_count_for_score, confidence, reasons) =
        if rule.trigger_phrases.is_empty() {
            if matched_apps.is_empty() {
                return None;
            }
            let app_score_count = matched_apps.len().max(1);
            let conf = 76_u8;
            (
                Vec::new(),
                app_score_count,
                conf,
                vec![format!("应用分类绑定：{}", matched_apps.join("、"))],
            )
        } else {
            let matched_triggers = matched_needles(&rule.trigger_phrases, normalized_text);
            if matched_triggers.is_empty() {
                return None;
            }
            let app_count_for_score = scoreable_app_count(&matched_triggers, &matched_apps);
            let conf = score_confidence(matched_triggers.len(), app_count_for_score);
            let mut reasons = Vec::new();
            if !matched_apps.is_empty() {
                reasons.push(format!("应用匹配：{}", matched_apps.join("、")));
            }
            reasons.push(format!("触发词：{}", matched_triggers.join("、")));
            (matched_triggers, app_count_for_score, conf, reasons)
        };
    if confidence < rule.min_confidence.clamp(1, 100) {
        return None;
    }

    Some(SceneRecognitionCandidate {
        route: SceneRecognitionRouteSnapshot {
            mode,
            base_style_pack_id: base_style_pack_id.to_string(),
            selected_style_pack_id: pack.id.clone(),
            selected_style_pack_name: pack.name.clone(),
            matched_rule_id: Some(rule.id.clone()),
            applied: mode == SceneRecognitionMode::Auto,
            suggested: mode == SceneRecognitionMode::Suggest,
            confidence,
            reasons,
            latency_ms: started_at.elapsed().as_millis().min(u32::MAX as u128) as u32,
        },
        trigger_count: matched_triggers.len(),
        app_count: app_count_for_score,
        rule_index,
        matched_triggers,
    })
}

fn select_candidate_with_context_guard(
    candidates: &[SceneRecognitionCandidate],
    input: SceneRecognitionInput<'_>,
    normalized_text: &str,
    normalized_app: &str,
    started_at: Instant,
) -> Option<SceneRecognitionCandidate> {
    let best = candidates
        .iter()
        .max_by(|left, right| compare_candidates(left, right))?;
    if let Some(guarded) = coding_context_guard(
        candidates,
        input,
        normalized_text,
        normalized_app,
        started_at,
        best,
    ) {
        return Some(guarded);
    }
    Some(best.clone())
}

fn coding_context_guard(
    candidates: &[SceneRecognitionCandidate],
    input: SceneRecognitionInput<'_>,
    normalized_text: &str,
    normalized_app: &str,
    started_at: Instant,
    best: &SceneRecognitionCandidate,
) -> Option<SceneRecognitionCandidate> {
    if best.matched_triggers.is_empty()
        || !is_coding_context(normalized_app)
        || !is_design_like_pack(&best.route.selected_style_pack_id)
        || best.route.selected_style_pack_id == BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID
        || input.base_style_pack_id == BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID
    {
        return None;
    }

    let hard_coding = contains_any(
        normalized_text,
        &[
            "修复",
            "bug",
            "报错",
            "排查",
            "调试",
            "重构",
            "代码",
            "接口",
            "测试",
            "验收",
            "状态管理",
            "逻辑",
            "脚本",
            "命令",
            "构建",
            "部署",
            "没生效",
            "不生效",
            "点击没反应",
        ],
    );
    let soft_coding = contains_any(normalized_text, &["实现", "开发", "写一下", "改一下"]);
    if !hard_coding && !(soft_coding && only_weak_design_triggers(best)) {
        return None;
    }

    let mode = input
        .prefs
        .rules
        .iter()
        .find(|rule| rule.style_pack_id == BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID)
        .and_then(|rule| effective_mode(rule.mode, input.prefs.global_mode))?;

    let pack = input
        .enabled_packs
        .iter()
        .find(|pack| pack.enabled && pack.id == BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID)?;

    let mut candidate = candidates
        .iter()
        .find(|candidate| {
            candidate.route.selected_style_pack_id == BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID
        })
        .cloned()
        .unwrap_or_else(|| SceneRecognitionCandidate {
            route: SceneRecognitionRouteSnapshot {
                mode,
                base_style_pack_id: input.base_style_pack_id.to_string(),
                selected_style_pack_id: pack.id.clone(),
                selected_style_pack_name: pack.name.clone(),
                matched_rule_id: Some("builtin.scene.coding-context-guard".into()),
                applied: mode == SceneRecognitionMode::Auto,
                suggested: mode == SceneRecognitionMode::Suggest,
                confidence: best.route.confidence.max(80),
                reasons: Vec::new(),
                latency_ms: started_at.elapsed().as_millis().min(u32::MAX as u128) as u32,
            },
            trigger_count: 0,
            app_count: 0,
            rule_index: 0,
            matched_triggers: Vec::new(),
        });

    candidate.route.confidence = candidate.route.confidence.max(best.route.confidence);
    candidate.route.reasons.push(format!(
        "编程上下文保护：{} → {}",
        best.route.selected_style_pack_name, pack.name
    ));
    if hard_coding {
        candidate
            .route
            .reasons
            .push("编程意图：修复 / 排查 / 代码 / 测试类表达".into());
    } else {
        candidate
            .route
            .reasons
            .push("弱设计词：页面 / 按钮 / 布局 / 交互".into());
    }
    Some(candidate)
}

fn is_coding_context(normalized_app: &str) -> bool {
    contains_any(
        normalized_app,
        &[
            "codex",
            "cursor",
            "antigravity",
            "windsurf",
            "zed",
            "claude",
            "visualstudiocode",
            "vscode",
            "terminal",
            "iterm",
            "warp",
            "ghostty",
            "coding",
        ],
    )
}

fn is_design_like_pack(style_pack_id: &str) -> bool {
    matches!(
        style_pack_id,
        BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID
            | BUILTIN_STYLE_PACK_EXPERT_VISUAL_PROMPT_ID
            | BUILTIN_STYLE_PACK_EXPERT_FASHION_ART_ID
    )
}

fn only_weak_design_triggers(candidate: &SceneRecognitionCandidate) -> bool {
    candidate.route.selected_style_pack_id == BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID
        && !candidate.matched_triggers.is_empty()
        && candidate
            .matched_triggers
            .iter()
            .all(|trigger| is_weak_design_trigger(trigger))
}

fn is_weak_design_trigger(value: &str) -> bool {
    matches!(
        normalize(value).as_str(),
        "页面" | "界面" | "按钮" | "布局" | "交互"
    )
}

fn effective_mode(
    rule_mode: SceneRecognitionRuleMode,
    global_mode: SceneRecognitionMode,
) -> Option<SceneRecognitionMode> {
    match rule_mode {
        SceneRecognitionRuleMode::FollowGlobal => match global_mode {
            SceneRecognitionMode::Off => None,
            mode => Some(mode),
        },
        SceneRecognitionRuleMode::Off => None,
        SceneRecognitionRuleMode::Suggest => Some(SceneRecognitionMode::Suggest),
        SceneRecognitionRuleMode::Auto => Some(SceneRecognitionMode::Auto),
    }
}

fn score_confidence(trigger_count: usize, app_count: usize) -> u8 {
    const FIRST_TRIGGER_SCORE: u8 = 55;
    const EXTRA_TRIGGER_SCORE: u8 = 5;
    const MAX_EXTRA_TRIGGERS: usize = 3;
    const APP_MATCH_SCORE: u8 = 20;

    let trigger_score = FIRST_TRIGGER_SCORE
        + trigger_count.saturating_sub(1).min(MAX_EXTRA_TRIGGERS) as u8 * EXTRA_TRIGGER_SCORE;
    let app_score = if app_count > 0 { APP_MATCH_SCORE } else { 0 };
    (trigger_score + app_score).min(100)
}

fn scoreable_app_count(matched_triggers: &[String], matched_apps: &[String]) -> usize {
    if matched_triggers.len() == 1
        && !matched_apps.is_empty()
        && matched_apps.iter().all(|app| is_weak_context_match(app))
    {
        return 0;
    }
    matched_apps.len()
}

fn is_weak_context_match(value: &str) -> bool {
    matches!(normalize(value).as_str(), "coding" | "document" | "agent")
}

fn matched_needles(needles: &[String], haystack: &str) -> Vec<String> {
    needles
        .iter()
        .map(|needle| needle.trim())
        .filter(|needle| !needle.is_empty())
        .filter(|needle| haystack.contains(&normalize(needle)))
        .map(ToString::to_string)
        .collect()
}

fn matches_any(needles: &[String], haystack: &str) -> bool {
    needles
        .iter()
        .map(|needle| needle.trim())
        .filter(|needle| !needle.is_empty())
        .any(|needle| haystack.contains(&normalize(needle)))
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles
        .iter()
        .map(|needle| normalize(needle))
        .any(|needle| haystack.contains(&needle))
}

fn normalize(value: &str) -> String {
    value
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|ch| !ch.is_whitespace())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        builtin_style_pack_for_mode, default_scene_recognition_rules, PolishMode,
        SceneRecognitionRule, BUILTIN_STYLE_PACK_EXPERT_BRAND_OPS_ID,
        BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID, BUILTIN_STYLE_PACK_EXPERT_FASHION_ART_ID,
        BUILTIN_STYLE_PACK_EXPERT_PRODUCT_PRD_ID, BUILTIN_STYLE_PACK_EXPERT_PROJECT_PRODUCER_ID,
        BUILTIN_STYLE_PACK_EXPERT_SOCIAL_REPLY_ID, BUILTIN_STYLE_PACK_EXPERT_VISUAL_PROMPT_ID,
        BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID,
    };

    fn packs() -> Vec<StylePack> {
        let mut packs = vec![
            builtin_style_pack_for_mode(PolishMode::Light),
            builtin_style_pack_for_mode(PolishMode::Structured),
        ];
        packs.extend(crate::types::builtin_expert_style_packs());
        packs
    }

    fn prefs(mode: SceneRecognitionMode) -> SceneRecognitionPrefs {
        SceneRecognitionPrefs {
            global_mode: mode,
            rules: default_scene_recognition_rules(),
            use_window_title: false,
        }
    }

    #[test]
    fn off_mode_short_circuits() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Off),
            base_style_pack_id: "builtin.light",
            raw_text: "帮我实现这个接口并写验收标准",
            front_app: Some("Cursor"),
            app_profile_id: Some("coding"),
            enabled_packs: &packs(),
        });
        assert!(route.is_none());
    }

    #[test]
    fn auto_mode_can_route_from_raw_base_pack() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Auto),
            base_style_pack_id: "builtin.raw",
            raw_text: "帮我实现这个接口并写验收标准",
            front_app: Some("Cursor"),
            app_profile_id: Some("coding"),
            enabled_packs: &packs(),
        })
        .expect("coding rule should match from raw");
        assert_eq!(
            route.selected_style_pack_id,
            BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID
        );
        assert!(route.applied);
    }

    #[test]
    fn auto_mode_routes_codex_project_architecture_wording_to_coding_agent() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Auto),
            base_style_pack_id: "builtin.raw",
            raw_text: "现在用在 Codex 里边，这个项目交互没有感觉到专家包自动切换，是程序逻辑架构没有走通吗？",
            front_app: Some("Codex"),
            app_profile_id: Some("coding"),
            enabled_packs: &packs(),
        })
        .expect("Codex project architecture wording should route to coding agent");
        assert_eq!(
            route.selected_style_pack_id,
            BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID
        );
        assert!(route.applied);
    }

    #[test]
    fn auto_mode_routes_fuzzy_user_wording_across_builtin_experts() {
        let cases = [
            (
                "做个高级一点的设计师网站，首屏不要太花，移动端也别乱",
                "Codex",
                "coding",
                BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID,
            ),
            (
                "按参考图生成同样模特和同样服装的时装感杂志大片，顺便给我提示词",
                "Photoshop",
                "neutral",
                BUILTIN_STYLE_PACK_EXPERT_VISUAL_PROMPT_ID,
            ),
            (
                "帮我做一套春夏女装拍摄策划，包含服装搭配、妆发姿态、灯光构图和镜头清单",
                "Photoshop",
                "document",
                BUILTIN_STYLE_PACK_EXPERT_FASHION_ART_ID,
            ),
            (
                "我想开发一个给小白用户用的 app，先整理成 MVP 和用户流程",
                "Codex",
                "coding",
                BUILTIN_STYLE_PACK_EXPERT_PRODUCT_PRD_ID,
            ),
            (
                "这个跨境品牌的亚马逊 Listing、广告投放和 30 天增长计划帮我整理成运营打法",
                "Shopify",
                "document",
                BUILTIN_STYLE_PACK_EXPERT_BRAND_OPS_ID,
            ),
            (
                "拍摄视频已经在剪辑了，进度有点慢，帮我跟客户交代得舒服一点",
                "Notion",
                "document",
                BUILTIN_STYLE_PACK_EXPERT_PROJECT_PRODUCER_ID,
            ),
            (
                "对方说你是不是对谁都这样，帮我回复得自然一点，不要跪舔",
                "WeChat",
                "chat",
                BUILTIN_STYLE_PACK_EXPERT_SOCIAL_REPLY_ID,
            ),
        ];
        for (raw_text, front_app, app_profile_id, expected_pack_id) in cases {
            let route = route_scene_recognition(SceneRecognitionInput {
                prefs: &prefs(SceneRecognitionMode::Auto),
                base_style_pack_id: "builtin.raw",
                raw_text,
                front_app: Some(front_app),
                app_profile_id: Some(app_profile_id),
                enabled_packs: &packs(),
            })
            .unwrap_or_else(|| panic!("expected route for: {raw_text}"));
            assert_eq!(route.selected_style_pack_id, expected_pack_id);
            assert!(route.applied);
        }
    }

    #[test]
    fn auto_mode_prefers_coding_for_ui_implementation_in_coding_context() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Auto),
            base_style_pack_id: "builtin.raw",
            raw_text: "帮我实现页面交互和按钮布局",
            front_app: Some("Codex"),
            app_profile_id: Some("coding"),
            enabled_packs: &packs(),
        })
        .expect("coding context guard should route UI implementation to coding agent");
        assert_eq!(
            route.selected_style_pack_id,
            BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID
        );
        assert!(route.applied);
    }

    #[test]
    fn auto_mode_prefers_coding_for_web_bug_fix_in_coding_context() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Auto),
            base_style_pack_id: "builtin.raw",
            raw_text: "帮我修复网站首屏按钮点击没反应的问题",
            front_app: Some("Cursor"),
            app_profile_id: Some("coding"),
            enabled_packs: &packs(),
        })
        .expect("hard coding intent should guard against web-design misroute");
        assert_eq!(
            route.selected_style_pack_id,
            BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID
        );
        assert!(route.applied);
    }

    #[test]
    fn auto_mode_keeps_explicit_web_design_request_in_coding_context() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Auto),
            base_style_pack_id: "builtin.raw",
            raw_text: "做个高级一点的设计师网站，首屏不要太花，移动端也别乱",
            front_app: Some("Codex"),
            app_profile_id: Some("coding"),
            enabled_packs: &packs(),
        })
        .expect("explicit web design request should still route to web design");
        assert_eq!(
            route.selected_style_pack_id,
            BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID
        );
        assert!(route.applied);
    }

    #[test]
    fn auto_mode_can_route_from_another_expert_pack() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Auto),
            base_style_pack_id: BUILTIN_STYLE_PACK_EXPERT_SOCIAL_REPLY_ID,
            raw_text: "这个组件需要重构，顺便补上测试方式",
            front_app: Some("Codex"),
            app_profile_id: Some("coding"),
            enabled_packs: &packs(),
        })
        .expect("coding rule should override another expert for this session");
        assert_eq!(
            route.selected_style_pack_id,
            BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID
        );
        assert!(route.applied);
    }

    #[test]
    fn auto_mode_keeps_current_pack_when_target_is_same() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Auto),
            base_style_pack_id: BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID,
            raw_text: "帮我实现这个接口并写验收标准",
            front_app: Some("Cursor"),
            app_profile_id: Some("coding"),
            enabled_packs: &packs(),
        });
        assert!(route.is_none());
    }

    #[test]
    fn suggest_mode_records_but_does_not_apply() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Suggest),
            base_style_pack_id: "builtin.light",
            raw_text: "帮我实现这个接口并写验收标准",
            front_app: Some("Cursor"),
            app_profile_id: Some("coding"),
            enabled_packs: &packs(),
        })
        .expect("coding rule should match");
        assert_eq!(
            route.selected_style_pack_id,
            BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID
        );
        assert!(route.suggested);
        assert!(!route.applied);
    }

    #[test]
    fn auto_mode_applies_high_confidence_route() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Auto),
            base_style_pack_id: "builtin.light",
            raw_text: "这个组件需要重构，顺便补上测试方式",
            front_app: Some("Codex"),
            app_profile_id: Some("coding"),
            enabled_packs: &packs(),
        })
        .expect("coding rule should match");
        assert!(route.applied);
        assert_eq!(route.mode, SceneRecognitionMode::Auto);
        assert!(route.confidence >= 70);
    }

    #[test]
    fn trigger_without_app_stays_below_default_threshold() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Auto),
            base_style_pack_id: "builtin.light",
            raw_text: "这里有一个接口",
            front_app: Some("WeChat"),
            app_profile_id: Some("chat"),
            enabled_packs: &packs(),
        });
        assert!(route.is_none());
    }

    #[test]
    fn exclude_phrase_vetoes_route() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Auto),
            base_style_pack_id: "builtin.light",
            raw_text: "原样输入，帮我实现这个接口",
            front_app: Some("Cursor"),
            app_profile_id: Some("coding"),
            enabled_packs: &packs(),
        });
        assert!(route.is_none());
    }

    #[test]
    fn disabled_or_missing_pack_is_skipped() {
        let mut disabled = packs();
        for pack in &mut disabled {
            if pack.id == BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID {
                pack.enabled = false;
            }
        }
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Auto),
            base_style_pack_id: "builtin.light",
            raw_text: "帮我实现这个接口并写验收标准",
            front_app: Some("Cursor"),
            app_profile_id: Some("coding"),
            enabled_packs: &disabled,
        });
        assert!(route.is_none());
    }

    #[test]
    fn user_rule_can_target_imported_style_pack() {
        let mut custom = StylePack {
            id: "custom.translation".into(),
            name: "翻译专家".into(),
            ..builtin_style_pack_for_mode(PolishMode::Structured)
        };
        custom.kind = crate::types::StylePackKind::Imported;
        let mut all = packs();
        all.push(custom);
        let prefs = SceneRecognitionPrefs {
            global_mode: SceneRecognitionMode::Auto,
            rules: vec![SceneRecognitionRule {
                id: "user.translation".into(),
                label: "翻译专家".into(),
                style_pack_id: "custom.translation".into(),
                trigger_phrases: vec!["翻译成英文".into()],
                app_matchers: vec!["wechat".into()],
                min_confidence: 70,
                ..SceneRecognitionRule::default()
            }],
            use_window_title: false,
        };
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs,
            base_style_pack_id: "builtin.light",
            raw_text: "帮我把这段翻译成英文",
            front_app: Some("WeChat"),
            app_profile_id: Some("chat"),
            enabled_packs: &all,
        })
        .expect("custom translation rule should match");
        assert_eq!(route.selected_style_pack_id, "custom.translation");
        assert!(route.applied);
    }

    #[test]
    fn human_expression_default_rule_applies_when_global_is_auto() {
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs(SceneRecognitionMode::Auto),
            base_style_pack_id: "builtin.light",
            raw_text: "帮我回复一下自然一点别太生硬",
            front_app: Some("WeChat"),
            app_profile_id: Some("chat"),
            enabled_packs: &packs(),
        })
        .expect("social reply rule should match");
        assert_eq!(
            route.selected_style_pack_id,
            BUILTIN_STYLE_PACK_EXPERT_SOCIAL_REPLY_ID
        );
        assert_eq!(route.mode, SceneRecognitionMode::Auto);
        assert!(!route.suggested);
        assert!(route.applied);
    }

    #[test]
    fn tie_break_prefers_more_specific_app_match() {
        let prefs = SceneRecognitionPrefs {
            global_mode: SceneRecognitionMode::Auto,
            rules: vec![
                SceneRecognitionRule {
                    id: "tie.generic-app".into(),
                    label: "Generic".into(),
                    style_pack_id: BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID.into(),
                    trigger_phrases: vec!["设计".into()],
                    app_matchers: vec!["chrome".into()],
                    min_confidence: 70,
                    ..SceneRecognitionRule::default()
                },
                SceneRecognitionRule {
                    id: "tie.specific-app".into(),
                    label: "Specific".into(),
                    style_pack_id: BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID.into(),
                    trigger_phrases: vec!["设计".into()],
                    app_matchers: vec!["chrome".into(), "browser".into()],
                    min_confidence: 70,
                    ..SceneRecognitionRule::default()
                },
            ],
            use_window_title: false,
        };
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs,
            base_style_pack_id: "builtin.light",
            raw_text: "帮我做一个设计",
            front_app: Some("Chrome Browser"),
            app_profile_id: None,
            enabled_packs: &packs(),
        })
        .expect("route should match both rules");
        assert_eq!(
            route.selected_style_pack_id,
            BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID
        );
    }

    #[test]
    fn exact_tie_keeps_earlier_rule_order() {
        let prefs = SceneRecognitionPrefs {
            global_mode: SceneRecognitionMode::Auto,
            rules: vec![
                SceneRecognitionRule {
                    id: "tie.first".into(),
                    label: "First".into(),
                    style_pack_id: BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID.into(),
                    trigger_phrases: vec!["专家".into()],
                    app_matchers: vec!["codex".into()],
                    min_confidence: 70,
                    ..SceneRecognitionRule::default()
                },
                SceneRecognitionRule {
                    id: "tie.second".into(),
                    label: "Second".into(),
                    style_pack_id: BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID.into(),
                    trigger_phrases: vec!["专家".into()],
                    app_matchers: vec!["codex".into()],
                    min_confidence: 70,
                    ..SceneRecognitionRule::default()
                },
            ],
            use_window_title: false,
        };
        let route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs,
            base_style_pack_id: "builtin.light",
            raw_text: "帮我做专家判断",
            front_app: Some("Codex"),
            app_profile_id: None,
            enabled_packs: &packs(),
        })
        .expect("route should match both rules");
        assert_eq!(
            route.selected_style_pack_id,
            BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID
        );
    }

    #[test]
    fn app_only_rule_matches_without_spoken_triggers_and_yields_to_higher_trigger_match() {
        let prefs = SceneRecognitionPrefs {
            global_mode: SceneRecognitionMode::Auto,
            rules: vec![
                SceneRecognitionRule {
                    id: "app.only.chat".into(),
                    label: "Chat Light".into(),
                    style_pack_id: BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID.into(),
                    trigger_phrases: Vec::new(),
                    app_matchers: vec!["cursor".into(), "com.todesktop.230313mzl4w4u92".into()],
                    exclude_phrases: vec!["原样输入".into()],
                    min_confidence: 70,
                    ..SceneRecognitionRule::default()
                },
                SceneRecognitionRule {
                    id: "specific.coding".into(),
                    label: "Coding Specific".into(),
                    style_pack_id: BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID.into(),
                    trigger_phrases: vec!["重构".into(), "接口".into(), "测试".into()],
                    app_matchers: vec!["cursor".into()],
                    min_confidence: 70,
                    ..SceneRecognitionRule::default()
                },
            ],
            use_window_title: false,
        };

        // Plain sentence without trigger words matches the pure App-bound rule in Cursor
        let app_route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs,
            base_style_pack_id: "builtin.light",
            raw_text: "今天先把这一块整理干净",
            front_app: Some("Cursor (com.todesktop.230313mzl4w4u92)"),
            app_profile_id: None,
            enabled_packs: &packs(),
        })
        .expect("app-only rule should match Cursor");
        assert_eq!(
            app_route.selected_style_pack_id,
            BUILTIN_STYLE_PACK_EXPERT_WEB_DESIGN_ID
        );
        assert!(app_route.applied);
        assert!(app_route.reasons[0].contains("应用分类绑定"));

        // Non-matching app does NOT trigger the app-only rule
        assert!(route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs,
            base_style_pack_id: "builtin.light",
            raw_text: "今天先把这一块整理干净",
            front_app: Some("Safari (com.apple.Safari)"),
            app_profile_id: None,
            enabled_packs: &packs(),
        })
        .is_none());

        // Specific multi-trigger + app rule (confidence > 90) wins over pure app rule
        let specific_route = route_scene_recognition(SceneRecognitionInput {
            prefs: &prefs,
            base_style_pack_id: "builtin.light",
            raw_text: "请帮我重构这个接口并补齐测试",
            front_app: Some("Cursor"),
            app_profile_id: None,
            enabled_packs: &packs(),
        })
        .expect("specific trigger+app rule should win");
        assert_eq!(
            specific_route.selected_style_pack_id,
            BUILTIN_STYLE_PACK_EXPERT_CODING_AGENT_ID
        );
    }
}
