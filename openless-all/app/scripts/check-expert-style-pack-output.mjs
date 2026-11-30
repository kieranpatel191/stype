import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const fixturePath = args.find(arg => arg.startsWith('--fixture='))?.slice('--fixture='.length) ?? null;
const fromHistory = args.includes('--from-history');
const warnOnly = args.includes('--warn-only');
const recentLimit = Number(
  args.find(arg => arg.startsWith('--recent='))?.slice('--recent='.length) ?? '0',
);
const minSamples = Number(
  args.find(arg => arg.startsWith('--min-samples='))?.slice('--min-samples='.length) ?? '1',
);
const historyPath =
  process.env.STYPE_HISTORY_PATH ||
  path.join(os.homedir(), 'Library', 'Application Support', 'OpenLess', 'history.json');

const contracts = {
  'builtin.expert.coding_agent': [
    '目标',
    '背景/问题',
    '修改范围',
    '实现要求',
    '验收标准',
    '测试方式',
    '风险边界',
  ],
  'builtin.expert.web_design': [
    '页面目标',
    '目标用户',
    '信息架构',
    '组件结构',
    '交互状态',
    '视觉方向',
    '技术栈/实现提示',
  ],
  'builtin.expert.visual_prompt': [
    '视觉生成 Prompt',
    '主体',
    '场景',
    '构图',
    '镜头',
    '光线',
    '材质',
    '动作/视频提示',
    '风格',
    '参数建议',
    'negative prompt',
  ],
  'builtin.expert.fashion_art': [
    '风格定位',
    '目标人群/品牌气质',
    '服装搭配',
    '色彩与材质',
    '模特/妆发/姿态',
    '场景/灯光/构图',
    '镜头清单',
    'AI 视觉 Prompt（需要时）',
    '禁区与风险',
    '验收标准',
  ],
  'builtin.expert.social_reply': [],
  'builtin.expert.product_prd': [
    '产品目标',
    '用户场景',
    '核心流程',
    '功能范围',
    '非目标',
    '验收标准',
    '风险/待确认',
  ],
  'builtin.expert.brand_ops': [
    '品牌现状判断',
    '目标市场/用户画像',
    '竞品与差异化',
    '渠道策略',
    '内容与 Listing/A+/独立站方向',
    '广告/活动策略',
    '转化漏斗',
    'KPI 与实验计划',
    '7/14/30 天执行清单',
    '风险与禁止事项',
  ],
  'builtin.expert.project_producer': [
    '项目目标',
    '交付物',
    '阶段排期',
    '人员/职责',
    '预算/资源',
    '风险预警',
    '下一步动作',
  ],
};

const directOutputHeadingBlocklist = {
  'builtin.expert.social_reply': ['推荐回复', '可选语气', '注意边界'],
};

function readJson(filePath) {
  return JSON.parse(fs.readFileSync(filePath, 'utf8'));
}

function readHistory() {
  if (!fs.existsSync(historyPath)) return [];
  const raw = fs.readFileSync(historyPath, 'utf8');
  if (raw.trim() === '') return [];
  const parsed = JSON.parse(raw);
  return Array.isArray(parsed) ? parsed : [];
}

function isExpertStylePack(stylePack) {
  if (!stylePack || typeof stylePack !== 'object') return false;
  const id = typeof stylePack.id === 'string' ? stylePack.id : '';
  const tags = Array.isArray(stylePack.tags) ? stylePack.tags : [];
  return id.startsWith('builtin.expert.') || tags.includes('Agent Brief');
}

function profileOutputStructure(expertProfile) {
  const structure = expertProfile?.outputStructure;
  if (!Array.isArray(structure)) return [];
  return structure
    .map(item => (typeof item === 'string' ? item.trim() : ''))
    .filter(Boolean);
}

function contractFor(packId, tags = [], expertProfile = null) {
  if (contracts[packId]) return contracts[packId];
  const profileSections = profileOutputStructure(expertProfile);
  if (profileSections.length > 0) return profileSections;
  return null;
}

function headingPattern(title) {
  const escaped = title.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return new RegExp(`^\\s*(?:#{1,6}\\s*)?(?:[-*]\\s*)?(?:\\*\\*)?${escaped}(?:\\*\\*)?\\s*(?:[:：]|$)`, 'i');
}

function findHeadingLine(lines, title, startIndex) {
  const pattern = headingPattern(title);
  for (let index = startIndex; index < lines.length; index += 1) {
    if (pattern.test(lines[index])) return index;
  }
  return -1;
}

function validateOutput({
  packId,
  tags = [],
  expertProfile = null,
  output,
  forbiddenFragments = [],
  requiredFragments = [],
  minChars = null,
  maxChars = null,
}) {
  const requiredSections = contractFor(packId, tags, expertProfile);
  const errors = [];
  const isBuiltinExpert = typeof packId === 'string' && packId.startsWith('builtin.expert.');
  const isCustomExpert = tags.includes('Agent Brief');
  if (!requiredSections && (isBuiltinExpert || !isCustomExpert)) {
    errors.push(`unknown expert style pack contract: ${packId || 'missing'}`);
    return errors;
  }
  if (typeof output !== 'string' || output.trim().length === 0) {
    errors.push('output is empty');
    return errors;
  }

  const lines = output.split(/\r?\n/).map(line => line.trim()).filter(Boolean);
  if (requiredSections) {
    let searchStart = 0;
    for (const section of requiredSections) {
      const lineIndex = findHeadingLine(lines, section, searchStart);
      if (lineIndex < 0) {
        errors.push(`missing or out-of-order section: ${section}`);
        continue;
      }
      searchStart = lineIndex + 1;
    }
  }

  const blockedHeadings = directOutputHeadingBlocklist[packId] ?? [];
  for (const heading of blockedHeadings) {
    if (findHeadingLine(lines, heading, 0) >= 0) {
      errors.push(`direct-output pack should not include advice heading: ${heading}`);
    }
  }

  for (const fragment of forbiddenFragments) {
    if (fragment && output.includes(fragment)) {
      errors.push(`contains forbidden fragment: ${fragment}`);
    }
  }

  for (const fragment of requiredFragments) {
    if (fragment && !output.includes(fragment)) {
      errors.push(`missing required fragment: ${fragment}`);
    }
  }

  const outputChars = Array.from(output.trim()).length;
  if (Number.isFinite(minChars) && outputChars < minChars) {
    errors.push(`output too short: chars=${outputChars} min=${minChars}`);
  }
  if (Number.isFinite(maxChars) && outputChars > maxChars) {
    errors.push(`output too long: chars=${outputChars} max=${maxChars}`);
  }

  return errors;
}

function fixtureCases(filePath) {
  const resolved = path.resolve(appDir, filePath);
  const data = readJson(resolved);
  if (!Array.isArray(data.cases)) throw new Error(`fixture cases missing: ${resolved}`);
  return data.cases.map(testCase => ({
    id: testCase.id,
    packId: testCase.packId,
    tags: testCase.tags ?? [],
    expertProfile: testCase.expertProfile ?? null,
    output: testCase.output,
    forbiddenFragments: testCase.forbiddenFragments ?? [],
    requiredFragments: testCase.requiredFragments ?? [],
    minChars: Number.isFinite(testCase.minChars) ? testCase.minChars : null,
    maxChars: Number.isFinite(testCase.maxChars) ? testCase.maxChars : null,
    shouldPass: testCase.shouldPass !== false,
    source: resolved,
  }));
}

function historyCases() {
  const sessions = readHistory();
  const sampled = recentLimit > 0 ? sessions.slice(-recentLimit) : sessions;
  return sampled
    .filter(session => isExpertStylePack(session?.stylePack))
    .map(session => ({
      id: session.id ?? session.createdAt ?? 'history-session',
      packId: session.stylePack?.id,
      tags: session.stylePack?.tags ?? [],
      expertProfile: session.stylePack?.expertProfile ?? null,
      output: session.finalText,
      forbiddenFragments: [],
      requiredFragments: [],
      minChars: null,
      maxChars: null,
      shouldPass: true,
      source: historyPath,
    }));
}

function collectCases() {
  const cases = [];
  if (fixturePath) cases.push(...fixtureCases(fixturePath));
  if (fromHistory) cases.push(...historyCases());
  if (cases.length === 0) {
    cases.push(...fixtureCases('evals/expert-style-pack-cases.zh-CN.json'));
    cases.push(...fixtureCases('evals/expert-style-pack-custom-cases.zh-CN.json'));
  }
  return cases;
}

try {
  const cases = collectCases();
  const failures = [];
  for (const testCase of cases) {
    const errors = validateOutput(testCase);
    const passed = errors.length === 0;
    if (passed !== testCase.shouldPass) {
      failures.push({
        id: testCase.id,
        source: testCase.source,
        expected: testCase.shouldPass ? 'pass' : 'fail',
        actual: passed ? 'pass' : 'fail',
        errors,
      });
    }
  }

  console.log(`cases=${cases.length}`);
  console.log(`historyPath=${historyPath}`);
  console.log(`fixturePath=${fixturePath ?? 'evals/expert-style-pack-cases.zh-CN.json'}`);
  console.log(`fromHistory=${fromHistory}`);
  console.log(`recent=${recentLimit > 0 ? recentLimit : 'all'}`);
  console.log(`expectationsMet=${cases.length - failures.length}`);
  console.log(`failures=${failures.length}`);

  if (fromHistory && cases.length < minSamples) {
    failures.push({
      id: 'history-sample-count',
      source: historyPath,
      expected: `>=${minSamples}`,
      actual: String(cases.length),
      errors: [`需要至少 ${minSamples} 条专家包历史样本，当前 ${cases.length} 条`],
    });
  }

  for (const failure of failures) {
    console.error(
      `expert style-pack gate failed: id=${failure.id} expected=${failure.expected} actual=${failure.actual} errors=${failure.errors.join('; ')}`,
    );
  }

  if (failures.length > 0 && !warnOnly) process.exit(1);
  if (failures.length > 0 && warnOnly) console.warn('expert style-pack gate warn-only=true');
} catch (error) {
  console.error(`check-expert-style-pack-output failed: ${error instanceof Error ? error.message : String(error)}`);
  process.exit(1);
}
