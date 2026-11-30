import fs from 'node:fs';
import path from 'node:path';

const fixturePath = path.resolve('evals/scene-recognition-router-cases.zh-CN.json');
const fixture = JSON.parse(fs.readFileSync(fixturePath, 'utf8'));
const stress = process.argv.includes('--stress');
const CODING_PACK = 'builtin.expert.coding_agent';
const WEB_DESIGN_PACK = 'builtin.expert.web_design';
const VISUAL_PROMPT_PACK = 'builtin.expert.visual_prompt';
const FASHION_ART_PACK = 'builtin.expert.fashion_art';

function normalize(value) {
  return String(value ?? '').toLowerCase().replace(/\s+/g, '');
}

function matched(needles, haystack) {
  return (needles ?? [])
    .map(needle => String(needle).trim())
    .filter(Boolean)
    .filter(needle => haystack.includes(normalize(needle)));
}

function score(triggerCount, appCount) {
  return Math.min(100, 55 + Math.min(Math.max(triggerCount - 1, 0), 3) * 5 + (appCount > 0 ? 20 : 0));
}

function isWeakContextMatch(value) {
  return ['coding', 'document', 'agent'].includes(normalize(value));
}

function scoreableAppCount(triggers, apps) {
  if (triggers.length === 1 && apps.length > 0 && apps.every(isWeakContextMatch)) {
    return 0;
  }
  return apps.length;
}

function compareCandidate(left, right) {
  if (left.confidence !== right.confidence) return left.confidence - right.confidence;
  if (left.appCount !== right.appCount) return left.appCount - right.appCount;
  if (left.triggerCount !== right.triggerCount) return left.triggerCount - right.triggerCount;
  return right.ruleIndex - left.ruleIndex;
}

function containsAny(haystack, needles) {
  return needles.map(normalize).some(needle => haystack.includes(needle));
}

function isCodingContext(app) {
  return containsAny(app, ['codex', 'cursor', 'visualstudiocode', 'vscode', 'terminal', 'iterm', 'coding']);
}

function isDesignLikePack(stylePackId) {
  return [WEB_DESIGN_PACK, VISUAL_PROMPT_PACK, FASHION_ART_PACK].includes(stylePackId);
}

function isWeakDesignTrigger(value) {
  return ['页面', '界面', '按钮', '布局', '交互'].includes(normalize(value));
}

function onlyWeakDesignTriggers(candidate) {
  return candidate.selectedStylePackId === WEB_DESIGN_PACK
    && candidate.triggers.length > 0
    && candidate.triggers.every(isWeakDesignTrigger);
}

function effectiveRuleMode(rule, globalMode) {
  const ruleMode = rule.mode ?? 'followGlobal';
  return ruleMode === 'followGlobal' ? globalMode : ruleMode;
}

function codingContextGuard(best, candidates, testCase, text, app, enabledPackIds) {
  if (
    !isCodingContext(app) ||
    !isDesignLikePack(best.selectedStylePackId) ||
    best.selectedStylePackId === CODING_PACK ||
    testCase.baseStylePackId === CODING_PACK
  ) {
    return null;
  }
  const hardCoding = containsAny(text, [
    '修复',
    'bug',
    '报错',
    '排查',
    '调试',
    '重构',
    '代码',
    '接口',
    '测试',
    '验收',
    '状态管理',
    '逻辑',
    '脚本',
    '命令',
    '构建',
    '部署',
    '没生效',
    '不生效',
    '点击没反应',
  ]);
  const softCoding = containsAny(text, ['实现', '开发', '写一下', '改一下']);
  if (!hardCoding && !(softCoding && onlyWeakDesignTriggers(best))) return null;

  const codingRule = fixture.rules.find(rule => rule.stylePackId === CODING_PACK);
  const mode = codingRule ? effectiveRuleMode(codingRule, testCase.mode) : null;
  if (!mode || mode === 'off' || !enabledPackIds.has(CODING_PACK)) return null;

  const existing = candidates.find(candidate => candidate.selectedStylePackId === CODING_PACK);
  if (existing) {
    return {
      ...existing,
      confidence: Math.max(existing.confidence, best.confidence),
      applied: mode === 'auto',
    };
  }
  return {
    selectedStylePackId: CODING_PACK,
    applied: mode === 'auto',
    confidence: Math.max(best.confidence, 80),
    appCount: 0,
    triggerCount: 0,
    ruleIndex: 0,
    triggers: [],
  };
}

function route(testCase) {
  if (testCase.mode === 'off') return null;
  const text = normalize(testCase.rawText);
  const app = normalize([testCase.frontApp, testCase.appProfileId].filter(Boolean).join(' '));
  const enabledPackIds = new Set(fixture.packs.filter(pack => pack.enabled).map(pack => pack.id));
  const candidates = [];

  for (const [ruleIndex, rule] of fixture.rules.entries()) {
    const effectiveMode = effectiveRuleMode(rule, testCase.mode);
    if (effectiveMode === 'off') continue;
    if (rule.stylePackId === testCase.baseStylePackId) continue;
    if (!enabledPackIds.has(rule.stylePackId)) continue;
    if (matched(rule.excludePhrases, text).length > 0) continue;
    const triggers = matched(rule.triggerPhrases, text);
    if (triggers.length === 0) continue;
    const apps = matched(rule.appMatchers, app);
    const appCount = scoreableAppCount(triggers, apps);
    const confidence = score(triggers.length, appCount);
    if (confidence < rule.minConfidence) continue;
    const candidate = {
      selectedStylePackId: rule.stylePackId,
      applied: effectiveMode === 'auto',
      confidence,
      appCount,
      triggerCount: triggers.length,
      ruleIndex,
      triggers,
    };
    candidates.push(candidate);
  }
  const best = candidates.reduce((current, candidate) => {
    if (!current || compareCandidate(candidate, current) > 0) return candidate;
    return current;
  }, null);
  if (!best) return null;
  return codingContextGuard(best, candidates, testCase, text, app, enabledPackIds) ?? best;
}

function fallbackPackId(baseStylePackId, routeResult) {
  return routeResult?.applied ? routeResult.selectedStylePackId : baseStylePackId;
}

const failures = [];
const snippetFallbackCases = [
  {
    name: '片段放弃后 auto 模式应回到编程专家',
    mode: 'auto',
    baseStylePackId: 'builtin.raw',
    rawText: '这个常用片段不需要了，帮我实现接口并写测试方式和验收标准',
    frontApp: 'Codex',
    appProfileId: 'coding',
    expectedStylePackId: CODING_PACK,
    expectedApplied: true,
    expectedFallbackPackId: CODING_PACK,
  },
  {
    name: '片段放弃后 suggest 模式只提示不强切专家包',
    mode: 'suggest',
    baseStylePackId: 'builtin.light',
    rawText: '帮我排查这个工程里的触发逻辑和测试方式',
    frontApp: 'Codex',
    appProfileId: 'coding',
    expectedStylePackId: CODING_PACK,
    expectedApplied: false,
    expectedFallbackPackId: 'builtin.light',
  },
  {
    name: '片段放弃后 off 模式保留基础专家包',
    mode: 'off',
    baseStylePackId: 'builtin.raw',
    rawText: '帮我实现接口并写测试方式',
    frontApp: 'Codex',
    appProfileId: 'coding',
    expectedStylePackId: null,
    expectedApplied: false,
    expectedFallbackPackId: 'builtin.raw',
  },
];

function assertRouteCase(testCase) {
  const actual = route(testCase);
  const actualStylePackId = actual?.selectedStylePackId ?? null;
  const actualApplied = actual?.applied ?? false;
  if (
    actualStylePackId !== testCase.expectedStylePackId ||
    actualApplied !== testCase.expectedApplied
  ) {
    failures.push({
      name: testCase.name,
      expectedStylePackId: testCase.expectedStylePackId,
      actualStylePackId,
      expectedApplied: testCase.expectedApplied,
      actualApplied,
    });
  }
}

function assertSnippetFallbackCase(testCase) {
  assertRouteCase(testCase);
  const actual = route(testCase);
  const actualFallbackPackId = fallbackPackId(testCase.baseStylePackId, actual);
  if (actualFallbackPackId !== testCase.expectedFallbackPackId) {
    failures.push({
      name: testCase.name,
      expectedFallbackPackId: testCase.expectedFallbackPackId,
      actualFallbackPackId,
    });
  }
}

for (const testCase of fixture.cases) {
  assertRouteCase(testCase);
}

for (const testCase of snippetFallbackCases) {
  assertSnippetFallbackCase(testCase);
}

const startedAt = Date.now();
const stressIterations = stress ? 2000 : 0;
for (let iteration = 0; iteration < stressIterations; iteration += 1) {
  if (failures.length) break;
  for (const testCase of fixture.cases) {
    assertRouteCase(testCase);
  }
  if (failures.length) break;
  for (const testCase of snippetFallbackCases) {
    assertSnippetFallbackCase(testCase);
  }
}

if (failures.length) {
  console.error('[scene-recognition] failed cases:', JSON.stringify(failures, null, 2));
  process.exit(1);
}

const durationMs = Date.now() - startedAt;
console.log(
  `[scene-recognition] ${fixture.cases.length} router cases and ${snippetFallbackCases.length} snippet fallback cases passed; stressIterations=${stressIterations}; durationMs=${durationMs}`,
);
