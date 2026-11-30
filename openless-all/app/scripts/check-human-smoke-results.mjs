import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(appDir, '../..');
const args = process.argv.slice(2);
const requirePass = args.includes('--require-pass');
const resultsPath = path.resolve(
  repoRoot,
  valueFor('--results=') ??
    'docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md',
);

function valueFor(prefix) {
  return args.find(arg => arg.startsWith(prefix))?.slice(prefix.length) ?? null;
}

const expectedCases = 'ABCDEFGHI'.split('');
const allowedStatuses = new Set(['PASS', 'FAIL', 'ENV', 'PENDING']);
const allowedFailureLevels = new Set(['-', 'P0', 'P1', 'P2', 'NON_BLOCKING']);
const requiredPassCases = new Set(['A', 'B', 'C', 'E', 'F', 'G', 'H', 'I']);
const caseNames = new Map([
  ['A', '普通听写基线'],
  ['B', '粘贴上次结果'],
  ['C', 'History 重新插入'],
  ['D', 'History 重写并插入'],
  ['E', '独立翻译听写'],
  ['F', 'Snippets 页面手动插入'],
  ['G', '听写后 Snippets 检测关闭'],
  ['H', '听写后 Snippets 检测确认路径'],
  ['I', '风格记忆边界'],
]);
const caseEvidenceExamples = new Map([
  ['A', 'TextEdit 插入普通听写结果；History 新增记录；未触发复制兜底'],
  ['B', 'TextEdit 下一行插入上一条 final text；未启动录音'],
  ['C', 'TextEdit 插入所选 History finalText；原 History 记录未修改'],
  ['D', 'TextEdit 插入重写后的结果；原 History 记录未被覆盖'],
  ['E', 'TextEdit 插入目标语言结果；History rawTranscript 为中文且 finalText 为目标语言'],
  ['F', 'Snippets 页面命中会议纪要模板；TextEdit 插入片段内容且未调用 ASR/LLM'],
  ['G', '关闭听写后检测后，TextEdit 插入原口述文本；未弹出片段确认卡'],
  ['H', '开启听写后检测后弹出片段确认卡；确认后 TextEdit 插入片段内容'],
  ['I', 'Raw/翻译/Snippet 路径未注入风格记忆；普通润色路径按设置使用表达习惯'],
]);
const caseObservationChecklist = new Map([
  ['A', '目标 App 出现听写结果；History 新增记录；Result Card 不把复制兜底误说成已真实插入'],
  ['B', '目标 App 复用上一条 final text；录音状态没有启动；必要时只复制兜底并提示'],
  ['C', 'History 选中记录的 finalText 被重新插入；原 History 记录不被修改；插入状态文案准确'],
  ['D', '重写成功则插入重写结果；失败则保留原 History 和旧文本；UI 区分重写并复制/插入'],
  ['E', '胶囊显示目标语言；目标 App 插入目标语言结果；History rawTranscript 保持中文原文'],
  ['F', 'Snippets 测试命中片段；手动插入不调用 ASR/LLM；目标 App 插入片段或复制兜底'],
  ['G', '关闭听写后检测时不弹确认卡、不展开片段，普通听写按当前模式输出'],
  ['H', '开启听写后检测时先弹确认卡；取消不插入；确认后才插入片段内容'],
  ['I', '关闭风格记忆后 Raw、翻译、Snippet 三条路径都不注入表达习惯'],
]);

if (!fs.existsSync(resultsPath)) {
  console.error(`human smoke results failed: results file missing: ${resultsPath}`);
  process.exit(1);
}

const text = fs.readFileSync(resultsPath, 'utf8');
const topStatus = text.match(/\*\*状态:\*\*\s*([A-Z_]+)/)?.[1] ?? null;
const expectedHash = text.match(/hash `([a-f0-9]{64})`/)?.[1] ?? null;
const preflight = parsePreflight(text);
const cases = parseCases(text);
const errors = [];

if (!topStatus) errors.push('top status missing');
if (!expectedHash) errors.push('expected hash missing');

for (const letter of expectedCases) {
  if (!cases.has(letter)) {
    errors.push(`case ${letter} missing`);
    continue;
  }
  const item = cases.get(letter);
  if (!allowedStatuses.has(item.status)) errors.push(`case ${letter} has invalid status: ${item.status}`);
  if (!allowedFailureLevels.has(item.failureLevel)) {
    errors.push(`case ${letter} has invalid failure level: ${item.failureLevel}`);
  }
}

for (const [letter, item] of cases) {
  if (item.status === 'FAIL' && item.failureLevel === '-') {
    errors.push(`case ${letter} is FAIL but failure level is not set`);
  }
  if (item.status !== 'FAIL' && item.failureLevel !== '-') {
    errors.push(`case ${letter} is ${item.status} but failure level must be -`);
  }
}

const pendingCases = expectedCases.filter(letter => cases.get(letter)?.status === 'PENDING');
const failedCases = expectedCases.filter(letter => cases.get(letter)?.status === 'FAIL');
const requiredNotPassed = [...requiredPassCases].filter(letter => cases.get(letter)?.status !== 'PASS');
const caseDStatus = cases.get('D')?.status;
const caseDAcceptable = caseDStatus === 'PASS' || caseDStatus === 'ENV';
const blockingFailures = expectedCases.filter(letter => {
  const item = cases.get(letter);
  return item?.status === 'FAIL' && (item.failureLevel === 'P0' || item.failureLevel === 'P1');
});
const missingEvidenceCases = expectedCases.filter(letter => {
  const item = cases.get(letter);
  return item && item.status !== 'PENDING' && isBlankEvidence(item.evidence);
});
const missingEnvOrFailNotesCases = expectedCases.filter(letter => {
  const item = cases.get(letter);
  return item && (item.status === 'ENV' || item.status === 'FAIL') && isBlankEvidence(item.notes);
});
const caseDNotes = cases.get('D')?.notes ?? '';
const caseDEnvHasSafetyNote =
  caseDStatus !== 'ENV' || /History|历史|原记录|旧文本|未破坏|不破坏/.test(caseDNotes);
const preflightErrors = validatePreflight(preflight, expectedHash);
const nextPendingCase = pendingCases[0] ?? null;
const nextPendingName = nextPendingCase ? (cases.get(nextPendingCase)?.name || caseNames.get(nextPendingCase) || '-') : '-';
const nextRecordExample = nextPendingCase
  ? `npm run record:human-smoke-case -- --case=${nextPendingCase} --status=PASS --evidence="${caseEvidenceExamples.get(nextPendingCase) ?? `TextEdit 观察到 Case ${nextPendingCase} 符合预期`}"`
  : '-';
const nextExpectedObservation = nextPendingCase
  ? (caseObservationChecklist.get(nextPendingCase) ?? `按 runbook 观察 Case ${nextPendingCase} 的目标 App、History 和 UI 状态`)
  : '-';
const passReady =
  topStatus === 'PASS' &&
  preflightErrors.length === 0 &&
  requiredNotPassed.length === 0 &&
  caseDAcceptable &&
  caseDEnvHasSafetyNote &&
  pendingCases.length === 0 &&
  missingEvidenceCases.length === 0 &&
  missingEnvOrFailNotesCases.length === 0 &&
  blockingFailures.length === 0;

console.log(`results=${resultsPath}`);
console.log(`resultsExists=true`);
console.log(`topStatus=${topStatus ?? '-'}`);
console.log(`expectedHash=${expectedHash ?? '-'}`);
console.log(`preflightReadiness=${preflight.get('readiness gate') || '-'}`);
console.log(`preflightHash=${preflight.get('Stype hash') || '-'}`);
console.log(`preflightDate=${preflight.get('测试日期') || '-'}`);
console.log(`preflightTargetApp=${preflight.get('测试目标 App') || '-'}`);
console.log(`preflightErrors=${preflightErrors.length === 0 ? '-' : preflightErrors.join(';')}`);
console.log(`caseStatuses=${expectedCases.map(letter => `${letter}:${cases.get(letter)?.status ?? 'MISSING'}`).join(',')}`);
console.log(`pendingCases=${pendingCases.join('') || '-'}`);
console.log(`nextPendingCase=${nextPendingCase ?? '-'}`);
console.log(`nextPendingName=${nextPendingName}`);
console.log(`nextRecordExample=${nextRecordExample}`);
console.log(`nextExpectedObservation=${nextExpectedObservation}`);
console.log(`failedCases=${failedCases.join('') || '-'}`);
console.log(`blockingFailures=${blockingFailures.join('') || '-'}`);
console.log(`requiredNotPassed=${requiredNotPassed.join('') || '-'}`);
console.log(`caseDAcceptable=${caseDAcceptable}`);
console.log(`caseDEnvHasSafetyNote=${caseDEnvHasSafetyNote}`);
console.log(`missingEvidenceCases=${missingEvidenceCases.join('') || '-'}`);
console.log(`missingEnvOrFailNotesCases=${missingEnvOrFailNotesCases.join('') || '-'}`);
console.log(`humanSmokeResultsComplete=${passReady}`);

if (requirePass && !passReady) {
  errors.push('human smoke results are not complete enough for --require-pass');
  errors.push(...preflightErrors);
  for (const letter of missingEvidenceCases) errors.push(`case ${letter} needs evidence before --require-pass`);
  for (const letter of missingEnvOrFailNotesCases) {
    errors.push(`case ${letter} needs notes because status is ${cases.get(letter)?.status}`);
  }
  if (!caseDEnvHasSafetyNote) {
    errors.push('case D is ENV but notes do not mention History/original record safety');
  }
}

if (errors.length > 0) {
  for (const error of errors) console.error(`human smoke results failed: ${error}`);
  process.exit(1);
}

function parsePreflight(markdown) {
  const result = new Map();
  let inSection = false;
  for (const line of markdown.split('\n')) {
    if (line.startsWith('## 1. ')) {
      inSection = true;
      continue;
    }
    if (line.startsWith('## 2. ')) break;
    if (!inSection || !line.startsWith('|')) continue;
    const columns = line
      .split('|')
      .slice(1, -1)
      .map(column => column.trim());
    if (columns.length < 2) continue;
    const [key, value] = columns;
    if (!key || key === '项目' || /^-+$/.test(key)) continue;
    result.set(key, value);
  }
  return result;
}

function validatePreflight(preflight, expectedHash) {
  const result = [];
  const readiness = preflight.get('readiness gate') ?? '';
  const recordedHash = preflight.get('Stype hash') ?? '';
  if (readiness !== 'PASS') result.push('preflight readiness gate must be PASS');
  if (expectedHash && recordedHash !== expectedHash) {
    result.push('preflight Stype hash must match expected hash');
  }
  for (const key of ['测试日期', '测试目标 App', '麦克风权限', '辅助功能权限']) {
    if (isBlankEvidence(preflight.get(key) ?? '')) result.push(`preflight ${key} must be filled`);
  }
  return result;
}

function isBlankEvidence(value) {
  const textValue = String(value ?? '').trim();
  return textValue === '' || textValue === '-' || /^(PENDING|N\/A|待填|未填)$/i.test(textValue);
}

function parseCases(markdown) {
  const result = new Map();
  for (const line of markdown.split('\n')) {
    if (!line.startsWith('|')) continue;
    const columns = line
      .split('|')
      .slice(1, -1)
      .map(column => column.trim());
    if (columns.length < 6) continue;
    const [letter, name, status, failureLevel, evidence, notes] = columns;
    if (!/^[A-I]$/.test(letter)) continue;
    result.set(letter, {
      letter,
      name,
      status,
      failureLevel,
      evidence,
      notes,
    });
  }
  return result;
}
