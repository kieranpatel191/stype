// qaQuickActions — 划词问答的选区感知与快捷动作定义。
// 分类是纯本地规则(不调 LLM):它只决定 chips 的排序与措辞,判断错了也只是
// 顺序不同,用户随时可以换 chip 或直接开口说。
// chip 的 LLM 指令文本放 i18n(qa.quick.*.prompt):随界面语言本地化,
// 但 TL;DR 前缀与 [[关联词]] 标注约定在所有语言里保持一致(前端按格式解析)。

export type SelectionKind = 'term' | 'code' | 'foreign' | 'long' | 'normal' | 'none';

export interface QuickAction {
  id: string;
  /** i18n: qa.quick.<id>.label / qa.quick.<id>.prompt */
  labelKey: string;
  promptKey: string;
}

const ACTION = (id: string): QuickAction => ({
  id,
  labelKey: `qa.quick.${id}.label`,
  promptKey: `qa.quick.${id}.prompt`,
});

export const QA_ACTIONS = {
  explain: ACTION('explain'),
  explainCode: ACTION('explainCode'),
  summarize: ACTION('summarize'),
  translate: ACTION('translate'),
  rewrite: ACTION('rewrite'),
} as const;

/** 追问 chips:有回答之后出现,针对上一条回答继续。 */
export const QA_FOLLOWUPS: QuickAction[] = [
  ACTION('simpler'),
  ACTION('deeper'),
  ACTION('example'),
];

/** 本地规则判断选区类型,决定快捷动作排序。 */
export function classifySelection(text: string): SelectionKind {
  const value = text.trim();
  if (!value) return 'none';

  const lines = value.split('\n');
  const codeSignals = /[{};]|=>|<\/|::|\bfn\b|\bfunc\b|\bdef\b|\bconst\b|\blet\b|\bimport\b|\breturn\b|^\s{4,}\S/m;
  if (codeSignals.test(value) && /[(){}\[\]=<>;]/.test(value)) return 'code';

  const cjkCount = (value.match(/[一-鿿぀-ヿ가-힯]/g) ?? []).length;
  const latinWordCount = (value.match(/[A-Za-z][A-Za-z'-]*/g) ?? []).length;

  // 短选区(≤4 个词/≤24 字符,单行)= 术语
  const isShort = lines.length === 1 && value.length <= 24
    && value.split(/\s+/).filter(Boolean).length <= 4;
  if (isShort) return 'term';

  if (value.length > 220) return 'long';

  // 几乎没有中日韩字符但有一定量拉丁词 = 外语句段
  if (cjkCount === 0 && latinWordCount >= 4) return 'foreign';

  return 'normal';
}

/** 按选区类型给出快捷动作顺序(最多 4 个,第一个即"它猜你想要的")。 */
export function quickActionsFor(kind: SelectionKind): QuickAction[] {
  const { explain, explainCode, summarize, translate, rewrite } = QA_ACTIONS;
  switch (kind) {
    case 'term':
      return [explain, translate, rewrite];
    case 'code':
      return [explainCode, summarize, translate];
    case 'foreign':
      return [translate, explain, summarize];
    case 'long':
      return [summarize, explain, translate, rewrite];
    case 'normal':
      return [explain, summarize, translate, rewrite];
    case 'none':
      return [];
  }
}

/** 快捷动作指令 = 给人看的问题 + <<format>> 给模型看的格式要求。
 *  气泡里只显示前半段,后半段照发给 LLM。分隔符跨语言一致。 */
export function stripFormatDirectives(question: string): string {
  return question.split('<<format>>')[0].trim();
}

const TLDR_PATTERN = /^\s*TL;?DR[:：]\s*/i;

/** 从回答里拆出 TL;DR 首行(有约定前缀才算),其余作为正文。 */
export function splitTldr(content: string): { tldr: string | null; body: string } {
  const lines = content.split('\n');
  const first = lines[0] ?? '';
  if (!TLDR_PATTERN.test(first)) return { tldr: null, body: content };
  const tldr = first.replace(TLDR_PATTERN, '').trim();
  const body = lines.slice(1).join('\n').replace(/^\s*\n/, '');
  return { tldr: tldr || null, body };
}

// ── 关联词解释缓存(localStorage):同一个词不重复花钱花时间。 ──
const TERM_CACHE_KEY = 'openless:qa-term-cache:v1';
const TERM_CACHE_LIMIT = 100;

interface TermCacheShape {
  order: string[];
  items: Record<string, string>;
}

function loadTermCache(): TermCacheShape {
  try {
    const raw = window.localStorage.getItem(TERM_CACHE_KEY);
    if (!raw) return { order: [], items: {} };
    const parsed = JSON.parse(raw) as TermCacheShape;
    if (!Array.isArray(parsed.order) || typeof parsed.items !== 'object') {
      return { order: [], items: {} };
    }
    return parsed;
  } catch {
    return { order: [], items: {} };
  }
}

export function getCachedTermExplanation(term: string): string | null {
  const key = term.trim().toLowerCase();
  if (!key) return null;
  return loadTermCache().items[key] ?? null;
}

export function cacheTermExplanation(term: string, answer: string): void {
  const key = term.trim().toLowerCase();
  if (!key || !answer.trim()) return;
  try {
    const cache = loadTermCache();
    if (!(key in cache.items)) cache.order.push(key);
    cache.items[key] = answer;
    while (cache.order.length > TERM_CACHE_LIMIT) {
      const evicted = cache.order.shift();
      if (evicted) delete cache.items[evicted];
    }
    window.localStorage.setItem(TERM_CACHE_KEY, JSON.stringify(cache));
  } catch {
    // localStorage 不可用:缓存失效但功能不受影响
  }
}
