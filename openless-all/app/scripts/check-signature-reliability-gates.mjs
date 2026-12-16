import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(appDir, '../..');

const errors = [];

function readRepoFile(relativePath) {
  const abs = path.join(repoRoot, relativePath);
  if (!fs.existsSync(abs)) {
    errors.push(`${relativePath}: file missing`);
    return '';
  }
  return fs.readFileSync(abs, 'utf8');
}

function parseRustNumericConst(source, constName) {
  const re = new RegExp(`${constName}[^=]*=\\s*(?:Duration::from_millis\\()?([0-9_]+)\\)?`);
  const match = source.match(re);
  if (!match) return null;
  return Number(match[1].replaceAll('_', ''));
}

function assertIncludes(relativePath, source, tokens) {
  for (const token of tokens) {
    if (!source.includes(token)) {
      errors.push(`${relativePath}: missing required token \`${token}\``);
    }
  }
}

function assertExcludes(relativePath, source, forbiddenTokens) {
  for (const token of forbiddenTokens) {
    if (source.includes(token)) {
      errors.push(`${relativePath}: contains forbidden token \`${token}\``);
    }
  }
}

// 1. Dictation hard watchdog, Processing Esc raw rescue, unspoken tap silence, and 3-min WS keep-warm
const dictationPath = 'openless-all/app/src-tauri/src/coordinator/dictation.rs';
const dictationRs = readRepoFile(dictationPath);
if (dictationRs) {
  const ttftBudget = parseRustNumericConst(dictationRs, 'DICTATION_RECTIFY_TTFT_BUDGET_MS');
  const totalBudget = parseRustNumericConst(dictationRs, 'DICTATION_RECTIFY_TOTAL_BUDGET_MS');
  if (ttftBudget == null || ttftBudget < 800 || ttftBudget > 1600) {
    errors.push(`${dictationPath}: DICTATION_RECTIFY_TTFT_BUDGET_MS=${ttftBudget} outside [800, 1600]ms`);
  }
  if (totalBudget == null || totalBudget < 1200 || totalBudget > 2500) {
    errors.push(`${dictationPath}: DICTATION_RECTIFY_TOTAL_BUDGET_MS=${totalBudget} outside [1200, 2500]ms`);
  }
  assertIncludes(dictationPath, dictationRs, [
    'rectifyTtftWatchdog',
    'rectifyTotalWatchdog',
    'should_keep_raw_after_processing_esc',
    'should_silently_dismiss_unspoken_tap',
    'VOLC_ACTIVE_WARM_REFRESH_INTERVAL',
    'VOLC_ACTIVE_WARM_MAX_TICKS',
    'evict_warm_volcengine_ws()',
  ]);
}

// 2. Volcengine SAUC final timeout <= 2500ms, streamed partial rescue, 24s warm WS window, 2.2s connect retry
const volcPath = 'openless-all/app/src-tauri/src/asr/volcengine.rs';
const volcRs = readRepoFile(volcPath);
if (volcRs) {
  const finalTimeout = parseRustNumericConst(volcRs, 'FINAL_RESULT_TIMEOUT');
  const warmMaxAge = parseRustNumericConst(volcRs, 'WARM_WS_MAX_AGE');
  const wsConnectTimeout = parseRustNumericConst(volcRs, 'WS_CONNECT_ATTEMPT_TIMEOUT');
  if (finalTimeout == null || finalTimeout > 2500) {
    errors.push(`${volcPath}: FINAL_RESULT_TIMEOUT=${finalTimeout} exceeds 2500ms ceiling`);
  }
  if (warmMaxAge == null || warmMaxAge < 20000 || warmMaxAge > 30000) {
    errors.push(`${volcPath}: WARM_WS_MAX_AGE=${warmMaxAge} outside [20000, 30000]ms`);
  }
  if (wsConnectTimeout == null || wsConnectTimeout > 2500) {
    errors.push(`${volcPath}: WS_CONNECT_ATTEMPT_TIMEOUT=${wsConnectTimeout} exceeds 2500ms ceiling`);
  }
  assertIncludes(volcPath, volcRs, [
    'rescue_streamed_partial_or_cancel',
    'connect_volcengine_ws_with_budget',
  ]);
}

// 3. Coordinator Processing Esc preservation + zero-main-thread hotkey dedup
const coordPath = 'openless-all/app/src-tauri/src/coordinator.rs';
const coordRs = readRepoFile(coordPath);
if (coordRs) {
  assertIncludes(coordPath, coordRs, [
    'skip_cloud_wait_keep_raw_session',
    'skip_cloud_wait_notify',
    'monitor.matches_binding(&binding)',
    'is_unconfigured_shortcut(&binding)',
  ]);
}

// 4. Lazy MeloTTS (no eager startup prewarm) + silent `--autostart` menu-bar launch
const libPath = 'openless-all/app/src-tauri/src/lib.rs';
const libRs = readRepoFile(libPath);
if (libRs) {
  assertExcludes(libPath, libRs, ['prewarm_local_engine']);
  assertIncludes(libPath, libRs, ['Some(vec!["--autostart"])', 'is_autostart_launch']);
}

// 5. Recorder log-storm suppression (periodic callbacks stay at debug, stop logs acoustic summary)
const recorderPath = 'openless-all/app/src-tauri/src/recorder.rs';
const recorderRs = readRepoFile(recorderPath);
if (recorderRs) {
  assertIncludes(recorderPath, recorderRs, [
    'count == 1',
    'else if count % LOG_EVERY_N_CALLBACKS == 0',
    'log::debug!',
    'callbacks={total_callbacks}',
  ]);
}

// 6. Password Manager Privacy Air-Gap enabled by default
const airGapPath = 'openless-all/app/src-tauri/crates/stype-domain/src/air_gap.rs';
const airGapRs = readRepoFile(airGapPath);
if (airGapRs) {
  assertIncludes(airGapPath, airGapRs, [
    '#[serde(default = "default_true")]\n    pub enabled: bool,',
    'enabled: true,',
  ]);
}

// 7. Overview quiet 1-click autostart standby banner
const overviewPath = 'openless-all/app/src/pages/Overview.tsx';
const overviewTsx = readRepoFile(overviewPath);
if (overviewTsx) {
  assertIncludes(overviewPath, overviewTsx, [
    'plugin:autostart|is_enabled',
    'plugin:autostart|enable',
    'stype.overview.autostartBannerDismissed',
  ]);
}

// 8. Unified Accuracy Architecture (AppCatalog host hotwords + AcLLM live entities + TruthLock phonetic synergy + Post-Insert auto-learn)
const phoneticPath = 'openless-all/app/src-tauri/crates/stype-lexicon/src/phonetic.rs';
const phoneticRs = readRepoFile(phoneticPath);
if (phoneticRs) {
  assertIncludes(phoneticPath, phoneticRs, [
    'pub fn host_domain_hotwords_for_app',
    'pub fn extract_contextual_bias_entities',
    'pub fn are_phonetically_or_translit_akin',
  ]);
}

const truthLockPath = 'openless-all/app/src-tauri/crates/stype-intent/src/truth_lock.rs';
const truthLockRs = readRepoFile(truthLockPath);
if (truthLockRs) {
  assertIncludes(truthLockPath, truthLockRs, [
    'is_token_replaced_by_phonetic_translit',
    'has_phonetic_negation_replacement',
  ]);
}

const correctionPath = 'openless-all/app/src-tauri/src/correction.rs';
const correctionRs = readRepoFile(correctionPath);
if (correctionRs) {
  assertIncludes(correctionPath, correctionRs, ['replace_ascii_case_insensitive_bounded']);
}

const providersPath = 'openless-all/app/src-tauri/src/coordinator/providers.rs';
const providersRs = readRepoFile(providersPath);
if (providersRs) {
  assertIncludes(providersPath, providersRs, [
    'append_correction_rule_target_phrases',
    'append_recent_learned_edit_phrases',
    'append_live_contextual_bias_phrases',
    'append_host_domain_asr_guidance',
  ]);
}

if (coordRs) {
  assertIncludes(coordPath, coordRs, ['upsert_learned_term']);
}

if (errors.length > 0) {
  for (const err of errors) {
    console.error(`signature reliability gate failed: ${err}`);
  }
  process.exit(1);
}

console.log('signatureReliabilityGates=true');
