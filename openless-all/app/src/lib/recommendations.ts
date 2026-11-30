import type {
  DictationSession,
  RecommendationCandidate,
  RecommendationKind,
  Snippet,
  SnippetDraft,
  UserPreferences,
} from './types';

const STORAGE_KEY = 'openless:recommendation-prefs:v1';
const WINDOW_DAYS = 7;

export interface RecommendationPrefs {
  dismissedIds: string[];
  ignoredKinds: RecommendationKind[];
}

export function loadRecommendationPrefs(): RecommendationPrefs {
  if (typeof window === 'undefined') return { dismissedIds: [], ignoredKinds: [] };
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return { dismissedIds: [], ignoredKinds: [] };
    const parsed = JSON.parse(raw) as Partial<RecommendationPrefs>;
    return {
      dismissedIds: Array.isArray(parsed.dismissedIds) ? parsed.dismissedIds.filter(isString) : [],
      ignoredKinds: Array.isArray(parsed.ignoredKinds)
        ? parsed.ignoredKinds.filter(isRecommendationKind)
        : [],
    };
  } catch {
    return { dismissedIds: [], ignoredKinds: [] };
  }
}

export function saveRecommendationPrefs(prefs: RecommendationPrefs) {
  if (typeof window === 'undefined') return;
  window.localStorage.setItem(STORAGE_KEY, JSON.stringify(prefs));
}

export function dismissRecommendation(prefs: RecommendationPrefs, id: string): RecommendationPrefs {
  return {
    ...prefs,
    dismissedIds: Array.from(new Set([...prefs.dismissedIds, id])),
  };
}

export function ignoreRecommendationKind(
  prefs: RecommendationPrefs,
  kind: RecommendationKind,
): RecommendationPrefs {
  return {
    dismissedIds: prefs.dismissedIds,
    ignoredKinds: Array.from(new Set([...prefs.ignoredKinds, kind])),
  };
}

export function filterRecommendations(
  candidates: RecommendationCandidate[],
  prefs: RecommendationPrefs,
): RecommendationCandidate[] {
  const now = Date.now();
  return candidates.filter(candidate => {
    if (prefs.dismissedIds.includes(candidate.id)) return false;
    if (prefs.ignoredKinds.includes(candidate.kind)) return false;
    return new Date(candidate.expiresAt).getTime() > now;
  });
}

export function buildReusableInputRecommendations(args: {
  history: DictationSession[];
  snippets: Snippet[];
  prefs?: UserPreferences | null;
}): RecommendationCandidate[] {
  const recent = recentHistory(args.history);
  const apps = topApps(recent);
  const expiresAt = new Date(Date.now() + WINDOW_DAYS * 24 * 60 * 60 * 1000).toISOString();
  const candidates: RecommendationCandidate[] = [];

  const reusable = recent.find(item => item.finalText.trim() && item.insertStatus !== 'failed');
  if (reusable) {
    candidates.push({
      id: `reuse-last-result-${reusable.id}`,
      kind: 'reuseLastResult',
      title: '粘贴最近一次结果',
      reasonSummary: '最近有一条可复用结果，可以直接插入当前光标，不需要重新录音。',
      sourceEvidence: {
        count: 1,
        windowDays: WINDOW_DAYS,
        apps: compactList([reusable.appName ?? '', ...apps]),
        sourceTypes: ['history.insertable'],
      },
      confidence: 78,
      suggestedAction: '执行“粘贴上次结果”。',
      safetySummary: '只复用最近一次成功输出，不调用模型，不写入长期规则。',
      status: 'new',
      expiresAt,
    });
  }

  const structuredCount = recent.filter(looksLikeStructuredBrief).length;
  const hasBriefSnippet = args.snippets.some(snippet =>
    snippet.triggerPhrases.some(trigger => /brief|需求|任务|会议|纪要/i.test(trigger))
    || /brief|需求|任务|会议|纪要/i.test(snippet.name)
  );
  if (recent.length >= 2 && !hasBriefSnippet) {
    const draftSnippet: SnippetDraft = structuredCount >= 2 ? taskBriefSnippetDraft() : reusableTextSnippetDraft();
    candidates.push({
      id: structuredCount >= 2 ? 'create-snippet-task-brief' : 'create-snippet-reusable-template',
      kind: 'createSnippet',
      title: structuredCount >= 2 ? '保存一个任务 Brief 片段' : '把常用表达保存为片段',
      reasonSummary: structuredCount >= 2
        ? '最近多次出现结构化任务口述，适合固化成一个可编辑片段模板。'
        : '最近有多条可复用输入，可以先建立一个通用片段，再按你的真实场景改写。',
      sourceEvidence: {
        count: Math.max(structuredCount, recent.length),
        windowDays: WINDOW_DAYS,
        apps,
        sourceTypes: structuredCount >= 2 ? ['history.structuredBrief'] : ['history.reusePattern'],
      },
      confidence: structuredCount >= 2 ? 82 : 68,
      suggestedAction: '进入 Snippets 页面预填草稿，用户确认后才保存。',
      safetySummary: '只生成本地草稿；保存、触发和后续展开都需要用户确认或显式开启。',
      status: 'new',
      expiresAt,
      draftSnippet,
    });
  }

  const polishedCount = recent.filter(item => item.mode !== 'raw').length;
  if (polishedCount >= 3) {
    candidates.push({
      id: 'style-memory-summary-seed',
      kind: 'styleMemory',
      title: '整理我的表达习惯',
      reasonSummary: '最近多次使用润色结果，后续可以把稳定偏好整理成可编辑摘要。',
      sourceEvidence: {
        count: polishedCount,
        windowDays: WINDOW_DAYS,
        apps,
        sourceTypes: ['history.polishedCount'],
      },
      confidence: 62,
      suggestedAction: '进入“我的表达习惯”草稿；用户确认前不写入 runtime。',
      safetySummary: '只使用数量、App 和风格包等安全证据；保存前不影响润色链路。',
      status: 'new',
      expiresAt,
    });
  }

  if (args.prefs && !args.prefs.translationTargetLanguage.trim()) {
    candidates.push({
      id: 'translation-target-empty',
      kind: 'translationTarget',
      title: '设置常用翻译目标语言',
      reasonSummary: '翻译听写快捷键已经可用，但目标语言为空时不会启动识别。',
      sourceEvidence: {
        count: 1,
        windowDays: WINDOW_DAYS,
        apps: [],
        sourceTypes: ['settings.translationTargetEmpty'],
      },
      confidence: 72,
      suggestedAction: '到翻译页选择目标语言；保存后翻译听写快捷键才生效。',
      safetySummary: '只打开设置入口，不自动翻译、不启动录音、不修改目标语言。',
      status: 'new',
      expiresAt,
    });
  }

  return candidates.sort((left, right) => right.confidence - left.confidence);
}

function recentHistory(history: DictationSession[]): DictationSession[] {
  const cutoff = Date.now() - WINDOW_DAYS * 24 * 60 * 60 * 1000;
  return history.filter(item => {
    const time = new Date(item.createdAt).getTime();
    return Number.isFinite(time) && time >= cutoff;
  });
}

function topApps(history: DictationSession[]): string[] {
  const counts = new Map<string, number>();
  for (const item of history) {
    const app = (item.appName ?? '').trim();
    if (!app) continue;
    counts.set(app, (counts.get(app) ?? 0) + 1);
  }
  return Array.from(counts.entries())
    .sort((a, b) => b[1] - a[1])
    .slice(0, 3)
    .map(([app]) => app);
}

function looksLikeStructuredBrief(item: DictationSession): boolean {
  const text = `${item.rawTranscript}\n${item.finalText}`.toLowerCase();
  const markers = ['目标', '背景', '验收', '测试', 'done when', '修改范围', '实现要求', 'brief'];
  return markers.filter(marker => text.includes(marker)).length >= 2;
}

function reusableTextSnippetDraft(): SnippetDraft {
  return {
    name: '常用回复模板',
    triggerPhrases: ['常用回复', '插入模板'],
    body: '你好，我看到了。我先确认一下重点，整理好后再给你一个清晰的回复。',
    appMatchers: [],
    requiresConfirmation: true,
  };
}

function taskBriefSnippetDraft(): SnippetDraft {
  return {
    name: '任务 Brief 模板',
    triggerPhrases: ['任务 brief', '工程任务', '需求模板'],
    body: '目标：\n背景/问题：\n读取顺序：\n修改范围：\n实现要求：\n验收标准：\n测试方式：\n风险边界：\nDone When：',
    appMatchers: ['Codex', 'Cursor', 'VS Code'],
    requiresConfirmation: true,
  };
}

function compactList(values: string[]): string[] {
  return Array.from(new Set(values.map(value => value.trim()).filter(Boolean))).slice(0, 3);
}

function isString(value: unknown): value is string {
  return typeof value === 'string';
}

function isRecommendationKind(value: unknown): value is RecommendationKind {
  return (
    value === 'reuseLastResult'
    || value === 'createSnippet'
    || value === 'styleMemory'
    || value === 'translationTarget'
    || value === 'historyReinsert'
    || value === 'expertPackSuggestion'
  );
}
