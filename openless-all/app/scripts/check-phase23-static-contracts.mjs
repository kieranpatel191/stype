import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(appDir, '../..');

const requiredFiles = [
  'openless-all/app/src/lib/types.ts',
  'openless-all/app/src/lib/recommendations.ts',
  'openless-all/app/src/pages/History.tsx',
  'openless-all/app/src/pages/Snippets.tsx',
  'openless-all/app/src/pages/Translation.tsx',
  'openless-all/app/src/pages/StyleMemory.tsx',
  'openless-all/app/src/components/ResultCard.tsx',
  'openless-all/app/src/lib/recommendations.test.ts',
  'openless-all/app/src-tauri/src/types.rs',
  'openless-all/app/src-tauri/src/coordinator/dictation.rs',
  'openless-all/app/scripts/check-recommendations.mjs',
  'openless-all/app/scripts/check-style-pack-archive-compat.mjs',
  'openless-all/app/scripts/check-human-smoke-readiness.mjs',
  'openless-all/app/scripts/check-human-smoke-results.mjs',
  'openless-all/app/scripts/check-human-smoke-results-contracts.mjs',
  'openless-all/app/scripts/prepare-human-smoke-results.mjs',
  'openless-all/app/scripts/check-prepare-human-smoke-results.mjs',
  'openless-all/app/scripts/record-human-smoke-case.mjs',
  'openless-all/app/scripts/check-record-human-smoke-case.mjs',
  'openless-all/app/scripts/finalize-human-smoke-results.mjs',
  'openless-all/app/scripts/check-finalize-human-smoke-results.mjs',
  'openless-all/app/scripts/check-worktree-hygiene.mjs',
  'docs/superpowers/specs/2026-06-05-stype-reusable-input-layer-spec.zh-CN.md',
  'docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md',
  'docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md',
  'docs/superpowers/reports/2026-06-06-stype-deep-recommendation-safe-rollback-spec-review.zh-CN.md',
  'docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md',
  'docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md',
  'docs/superpowers/reports/2026-06-06-stype-phase23-completion-audit.zh-CN.md',
  'docs/superpowers/reports/2026-06-06-stype-phase23-checkpoint.zh-CN.md',
  'docs/superpowers/reports/2026-06-06-stype-phase23-worktree-inventory.zh-CN.md',
  'docs/superpowers/reports/2026-06-06-stype-phase23-review-commit-runbook.zh-CN.md',
  'architecture.md',
  'HANDOFF.md',
  'docs/README.md',
  'docs/system/PRD.md',
  'docs/system/HLD.md',
  'docs/system/DEVELOPER_GUIDE.md',
  'docs/system/PROGRESS_AND_ITERATION_LOG.md',
  'docs/system/ROLLBACK_AND_RELEASE_RUNBOOK.md',
  'docs/system/ARCHIVE_INDEX.md',
  'docs/v2/README.md',
  'docs/v2/PRD_V2.md',
  'docs/v2/HLD_V2.md',
  'docs/v2/MIGRATION_AND_SAFETY_PLAYBOOK.md',
  'docs/v2/EXECUTION_PROGRESS.md',
];

const checks = [];
const errors = [];

function read(relativePath) {
  const absolutePath = path.join(repoRoot, relativePath);
  if (!fs.existsSync(absolutePath)) return null;
  return fs.readFileSync(absolutePath, 'utf8');
}

function addCheck(name, ok, detail = '') {
  checks.push({ name, ok, detail });
  if (!ok) errors.push(detail ? `${name}: ${detail}` : name);
}

function requireIncludes(relativePath, tokens) {
  const text = read(relativePath);
  if (text == null) {
    addCheck(`${relativePath} includes required tokens`, false, 'file missing');
    return;
  }
  for (const token of tokens) {
    addCheck(`${relativePath} includes ${token}`, text.includes(token), `missing token ${token}`);
  }
}

for (const relativePath of requiredFiles) {
  addCheck(`${relativePath} exists`, fs.existsSync(path.join(repoRoot, relativePath)));
}

const recommendationKinds = [
  'reuseLastResult',
  'createSnippet',
  'styleMemory',
  'translationTarget',
  'historyReinsert',
  'expertPackSuggestion',
];

requireIncludes('openless-all/app/src/lib/types.ts', [
  'export type RecommendationKind',
  'export interface RecommendationCandidate',
  'export interface StylePackFormatValidationResult',
  'stylePackFormatValidation?: StylePackFormatValidationResult | null',
  'reasonSummary: string',
  'sourceEvidence: RecommendationEvidence',
  'confidence: number',
  'suggestedAction: string',
  'safetySummary: string',
  ...recommendationKinds,
]);

requireIncludes('openless-all/app/src/lib/recommendations.ts', [
  'buildReusableInputRecommendations',
  'filterRecommendations',
  'dismissRecommendation',
  'ignoreRecommendationKind',
  'loadRecommendationPrefs',
  'saveRecommendationPrefs',
  'safetySummary',
  ...recommendationKinds,
]);

requireIncludes('openless-all/app/src/lib/recommendations.test.ts', [
  'PRIVATE_SECRET_RECOMMENDATION_RAW',
  'expected ${kind} recommendation',
  'dismissed recommendation should be filtered out',
  'ignored recommendation kind should be filtered out',
  'existing brief snippet should suppress duplicate createSnippet suggestion',
  'configured translation target should suppress translationTarget suggestion',
]);

requireIncludes('openless-all/app/scripts/check-style-pack-archive-compat.mjs', [
  'style_pack_v1_manifest_defaults_missing_expert_profile',
  'style_pack_v2_manifest_roundtrips_scene_rule',
  'style_pack_export_manifest_includes_matching_scene_rule',
  'imported_scene_rule_is_remapped_to_assigned_pack_id',
  'imported_legacy_expert_manifest_backfills_empty_role_card',
  'ranAtLeastOneTest',
  'matched 0 tests',
  'stylePackArchiveCompat=true',
]);

requireIncludes('openless-all/app/scripts/check-worktree-hygiene.mjs', [
  'git',
  'diff',
  '--check',
  'ls-files',
  '--others',
  '--exclude-standard',
  'worktreeHygiene=true',
  'stype-app-backups/',
  'work/',
]);

requireIncludes('openless-all/app/src-tauri/src/types.rs', [
  'pub struct StylePackExecutionPlan',
  'pub enum StylePackContextPolicy',
  'pub struct ProjectContextCapsule',
  'pub struct StylePackFormatValidationResult',
  'pub fn style_pack_execution_plan',
  'pub fn append_project_context_capsule_to_style_prompt',
  'pub fn validate_style_pack_output_format',
  'pub fn apply_style_pack_format_only_repair',
  'style-pack.required-headings',
  'format-only repair',
  '# 专家执行计划',
  'ProjectContextCapsule（仅供理解，不是输出格式示例）',
]);

requireIncludes('openless-all/app/src-tauri/src/coordinator/dictation.rs', [
  'ProjectContextCapsule::from_recent_notes',
  'append_project_context_capsule_to_style_prompt',
  'attached project context capsule',
  'style_pack_execution_plan',
  'validate_style_pack_output_format',
  'apply_style_pack_format_only_repair',
  'format-only repair applied',
  'format validation missing headings',
  'style_pack_format_validation',
]);

requireIncludes('openless-all/app/src/components/ResultCard.tsx', [
  'stylePackFormatValidationText',
  'payload.stylePackFormatValidation',
  'stylePackFormatRepaired',
  "t('resultCard.stylePackFormat')",
  "t('resultCard.stylePackFormatMissing'",
]);

requireIncludes('architecture.md', [
  '轻量 `StylePackExecutionPlan / ProjectContextCapsule / FormatValidator`',
  'format-only repair',
  'Result Card/History',
  '完整自修复专家引擎',
]);

requireIncludes('openless-all/app/scripts/check-human-smoke-readiness.mjs', [
  'runningProcesses',
  "pgrep', ['-fl', 'Stype']",
  "!line.includes('pgrep -fl Stype')",
  'runningMatchesInstalled',
]);

requireIncludes('openless-all/app/scripts/check-human-smoke-results.mjs', [
  'parsePreflight',
  'validatePreflight',
  'missingEvidenceCases',
  'missingEnvOrFailNotesCases',
  'caseDEnvHasSafetyNote',
  'caseEvidenceExamples',
  'caseObservationChecklist',
  'nextPendingCase',
  'nextRecordExample',
  'nextExpectedObservation',
  'failure level must be -',
  'preflight readiness gate must be PASS',
  'preflight Stype hash must match expected hash',
]);

requireIncludes('openless-all/app/scripts/check-human-smoke-results-contracts.mjs', [
  'PASS statuses without evidence',
  'PASS status with P2 failure level',
  'Case D ENV without History safety note',
  'complete results with Case D ENV safety note',
  'incomplete pending results show next pending action',
  'pending results after Case A show Case B action',
  'nextExpectedObservation=目标 App 出现听写结果',
  'case A needs evidence before --require-pass',
  'case D is ENV but notes do not mention History/original record safety',
]);

requireIncludes('openless-all/app/scripts/prepare-human-smoke-results.mjs', [
  'requiredValue',
  'runReadiness',
  'updatePreflight',
  'assertTableSafe',
  'preflight rows missing',
  'runStructureCheck',
  '--target-app=',
  '--mic=',
  '--accessibility=',
  'humanSmokeReadiness=true',
  'readiness gate',
  'Stype hash',
  '麦克风权限',
  '辅助功能权限',
]);

requireIncludes('openless-all/app/scripts/check-prepare-human-smoke-results.mjs', [
  'prepare human smoke results contracts ok',
  'case ${letter} should remain pending',
  'top status should remain PENDING',
  'missing target app should fail',
  'unsafe target app should fail',
  'missing preflight row should fail',
  'target-app is required',
]);

requireIncludes('openless-all/app/scripts/record-human-smoke-case.mjs', [
  '--case=',
  '--status=',
  '--evidence=',
  '--failure-level=',
  'failure-level is only valid when status is FAIL',
  'evidence is required when status is not PENDING',
  'notes are required when status is ENV or FAIL',
  'Case D ENV notes must mention History/original record safety',
  'topStatusUnchanged=true',
  'check-human-smoke-results.mjs',
]);

requireIncludes('openless-all/app/scripts/check-record-human-smoke-case.mjs', [
  'record human smoke case contracts ok',
  'PASS without evidence',
  'FAIL without failure level',
  'PASS with failure level',
  'Case D ENV without History safety note',
  'top status should remain PENDING',
]);

requireIncludes('openless-all/app/scripts/finalize-human-smoke-results.mjs', [
  'finalizeHumanSmokeResults=true',
  'topStatus=PASS',
  'requirePassVerified=true',
  'candidate results did not pass --require-pass',
  'check-human-smoke-results.mjs',
  '--require-pass',
]);

requireIncludes('openless-all/app/scripts/check-finalize-human-smoke-results.mjs', [
  'finalize human smoke results contracts ok',
  'complete PENDING results finalize',
  'incomplete results cannot finalize',
  'failed finalize should leave top status PENDING',
  'finalized results require-pass',
]);

requireIncludes('docs/superpowers/specs/2026-06-06-stype-deep-recommendation-safe-rollback-spec.zh-CN.md', [
  '文档整理模式',
  '工程实现模式',
  '需求追踪矩阵',
  'id/kind/title/reasonSummary/sourceEvidence/confidence/suggestedAction/safetySummary',
  '安全回滚架构',
  '回滚操作手册',
]);

requireIncludes('docs/superpowers/goals/2026-06-06-stype-deep-recommendation-safe-rollback.goal.md', [
  '<goal>',
  '<done_when>',
  '文档整理模式',
  '工程实现模式',
  'reasonSummary/sourceEvidence/confidence/suggestedAction/safetySummary',
  '不得把工程侧自动门禁通过说成真人 smoke 已通过',
]);

requireIncludes('docs/superpowers/reports/2026-06-06-stype-deep-recommendation-safe-rollback-spec-review.zh-CN.md', [
  '通过文档级内部评审',
  '反对意见',
  '文档整理模式 / 工程实现模式',
  'reasonSummary/sourceEvidence/suggestedAction/safetySummary',
]);

requireIncludes('docs/superpowers/reports/2026-06-06-stype-phase23-worktree-inventory.zh-CN.md', [
  'Review/commit 拆分',
  'npm run check:phase23-gate -- --require-human-pass',
  'stype-app-backups/*',
  'work/sopc-roundtable/*',
  'reasonSummary/sourceEvidence/suggestedAction/safetySummary',
  'worktreeHygiene=true',
]);

for (const evidenceDoc of [
  'docs/superpowers/reports/2026-06-06-stype-phase23-checkpoint.zh-CN.md',
  'docs/superpowers/reports/2026-06-06-stype-phase23-completion-audit.zh-CN.md',
  'docs/superpowers/reports/2026-06-06-stype-phase23-worktree-inventory.zh-CN.md',
]) {
  requireIncludes(evidenceDoc, [
    'stylePackArchiveCompat=true',
    'humanSmokeReadiness=true',
    'worktreeHygiene=true',
    '375 passed / 0 failed',
    'phase23Gate=true',
    'npm run check:phase23-gate -- --require-human-pass',
  ]);
}

requireIncludes('docs/superpowers/reports/2026-06-06-stype-phase23-review-commit-runbook.zh-CN.md', [
  '提交前硬门禁',
  'Commit 1: 后端可复用输入层基础',
  'Commit 5: SPEC / GOAL / 验收文档',
  'npm run check:phase23-gate -- --require-human-pass',
  'npm run check:worktree-hygiene',
  '不要在真人 smoke 前把 Phase 23 标记完成',
]);

const recommendationText = read('openless-all/app/src/lib/recommendations.ts') ?? '';
for (const bannedToken of ['invoke(', 'fetch(', 'new WebSocket', 'startDictation', 'insertText(', 'pasteLastResult(']) {
  addCheck(
    `recommendations.ts avoids ${bannedToken}`,
    !recommendationText.includes(bannedToken),
    `recommendation builder must stay out of hot path and side-effect APIs: ${bannedToken}`,
  );
}

requireIncludes('openless-all/app/src/pages/History.tsx', [
  'buildReusableInputRecommendations',
  'stylePackFormatValidationText',
  'item?.stylePackFormatValidation',
  'stylePackFormatRepaired',
  "t('resultCard.stylePackFormat')",
  'pasteLastResult',
  'onCreateSnippetDraft',
  'onOpenTranslation',
  'onOpenStyleMemory',
  'candidate.safetySummary',
  'dismissRecommendation',
  'ignoreRecommendationKind',
]);

requireIncludes('openless-all/app/src/pages/Snippets.tsx', [
  'snippetsAfterDictationEnabled',
  'matchSnippetTrigger',
  'insertText',
  'setSettings',
  'prefillDraft',
  'requiresConfirmation',
]);

requireIncludes('openless-all/app/src/pages/Translation.tsx', [
  "candidate.kind === 'translationTarget'",
  'scrollIntoView',
  'candidate.safetySummary',
  'dismissRecommendation',
  'ignoreRecommendationKind',
]);

requireIncludes('openless-all/app/src/pages/StyleMemory.tsx', [
  'organizeStyleMemoryInstruction',
  'addCorrectionRule',
  'saveStyleMemory',
  'clearStyleMemory',
  'getStyleMemory',
  'appSummaries',
  'blockedExpressions',
]);

requireIncludes('openless-all/app/src-tauri/src/network_doctor.rs', [
  'pub async fn run_speed_doctor',
  'summarize_dictation_waterfall',
  'is_fake_ip_addr',
]);

requireIncludes('openless-all/app/src-tauri/src/style_diff_learner.rs', [
  'pub fn analyze_user_edit_diff',
]);

requireIncludes('openless-all/app/src-tauri/src/live_clipboard.rs', [
  'pub fn sanitize_live_clipboard_reference',
  'pub fn append_live_clipboard_reference_to_style_prompt',
  'LiveClipboardPollUpdate::Image',
]);

requireIncludes('openless-all/app/src-tauri/src/post_insert_learner.rs', [
  'pub fn extract_in_place_edited_span',
  'pub struct PostInsertLearningStore',
]);

requireIncludes('openless-all/app/src-tauri/src/app_catalog.rs', [
  'pub fn builtin_app_catalog',
]);

const resultsText = read('docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-results.zh-CN.md') ?? '';
for (const letter of 'ABCDEFGHI') {
  addCheck(`human smoke results has Case ${letter}`, resultsText.includes(`| ${letter} |`));
}
addCheck('human smoke results starts pending', resultsText.includes('**状态:** PENDING'));
addCheck('human smoke results keeps require-pass command', resultsText.includes('npm run check:human-smoke-results -- --require-pass'));
addCheck('human smoke results requires evidence before pass', resultsText.includes('每个非 `PENDING` Case 的 Evidence 必须填写'));
addCheck('human smoke results requires preflight before pass', resultsText.includes('`readiness gate` 改为 `PASS`'));
addCheck('human smoke results requires non-fail failure level reset', resultsText.includes('非 `FAIL` Case 的 Failure Level 必须为 `-`'));
addCheck('human smoke results documents next expected observation', resultsText.includes('nextExpectedObservation') && resultsText.includes('目标 App / History / UI 状态'));

const runbookText = read('docs/superpowers/reports/2026-06-06-stype-reusable-input-layer-human-smoke-runbook.zh-CN.md') ?? '';
for (const letter of 'ABCDEFGHI') {
  addCheck(`human smoke runbook has Case ${letter}`, runbookText.includes(`### Case ${letter}:`));
}
addCheck('human smoke runbook requires observable evidence', runbookText.includes('Evidence 必须写可观察事实'));
addCheck('human smoke runbook requires preflight before pass', runbookText.includes('`readiness gate` 为 `PASS`'));
addCheck('human smoke runbook requires non-fail failure level reset', runbookText.includes('非 `FAIL` Case 的 Failure Level 必须为 `-`'));
addCheck(
  'human smoke runbook documents next pending workflow',
  runbookText.includes('nextPendingCase') &&
    runbookText.includes('nextRecordExample') &&
    runbookText.includes('nextExpectedObservation') &&
    runbookText.includes('目标 App / History / UI 状态'),
);

const phase23CheckpointText = read('docs/superpowers/reports/2026-06-06-stype-phase23-checkpoint.zh-CN.md') ?? '';
addCheck(
  'phase23 checkpoint documents next pending workflow',
  phase23CheckpointText.includes('nextPendingCase') &&
    phase23CheckpointText.includes('nextRecordExample') &&
    phase23CheckpointText.includes('nextExpectedObservation') &&
    phase23CheckpointText.includes('观察重点'),
);

const phaseGateText = read('openless-all/app/scripts/check-phase23-gate.mjs') ?? '';
addCheck('phase23 gate includes static contracts script', phaseGateText.includes('check:phase23-static-contracts'));
addCheck('phase23 gate includes recommendation behavior script', phaseGateText.includes('check:recommendations'));
addCheck('phase23 gate includes style pack archive compatibility script', phaseGateText.includes('check:style-pack-archive-compat'));
addCheck('phase23 gate includes worktree hygiene script', phaseGateText.includes('check:worktree-hygiene'));
addCheck('phase23 gate includes human smoke results contract tests', phaseGateText.includes('check:human-smoke-results-contracts'));
addCheck('phase23 gate includes human smoke preflight prepare contract tests', phaseGateText.includes('check:prepare-human-smoke-results'));
addCheck('phase23 gate includes human smoke case record contract tests', phaseGateText.includes('check:record-human-smoke-case'));
addCheck('phase23 gate includes human smoke finalize contract tests', phaseGateText.includes('check:finalize-human-smoke-results'));

for (const check of checks) {
  const detail = !check.ok && check.detail ? `\t${check.detail}` : '';
  console.log(`${check.ok ? 'ok' : 'fail'}\t${check.name}${detail}`);
}

if (errors.length > 0) {
  console.error(`phase23StaticContracts=false`);
  for (const error of errors) console.error(`phase23 static contract failed: ${error}`);
  process.exit(1);
}

console.log(`phase23StaticContracts=true`);
