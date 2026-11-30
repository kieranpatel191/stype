import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const tmpDir = path.join(tmpdir(), `openless-vocab-prefill-${process.pid}`);
const tscBin = path.join(appDir, 'node_modules', 'typescript', 'bin', 'tsc');

rmSync(tmpDir, { recursive: true, force: true });

execFileSync(
  process.execPath,
  [
    tscBin,
    'src/lib/vocabPrefill.ts',
    '--target',
    'ES2020',
    '--module',
    'ES2020',
    '--moduleResolution',
    'Bundler',
    '--rootDir',
    'src/lib',
    '--outDir',
    tmpDir,
    '--strict',
    '--skipLibCheck',
  ],
  { cwd: appDir, stdio: 'inherit' },
);

const compiledHelper = path.join(tmpDir, 'vocabPrefill.js');
assert.equal(existsSync(compiledHelper), true, 'compiled vocabPrefill helper should exist');

const { buildVocabPrefillFromHistory, extractChangedSegment } = await import(
  pathToFileURL(compiledHelper)
);

function history(rawTranscript, finalText, appName = 'VS Code', appBundleId = null) {
  return { rawTranscript, finalText, appName, appBundleId };
}

function expertHistory(rawTranscript, finalText) {
  return {
    ...history(rawTranscript, finalText, 'Cursor'),
    mode: 'structured',
    stylePack: {
      id: 'builtin.expert.agent-brief',
      name: '编程 Agent Brief',
      kind: 'builtin',
      baseMode: 'structured',
      tags: ['Agent Brief', '专家包'],
    },
  };
}

assert.deepEqual(
  extractChangedSegment('打开代码克斯项目', '打开Codex项目'),
  { raw: '代码克斯', final: 'Codex' },
  'single changed Chinese segment should become the learning candidate',
);

assert.deepEqual(
  buildVocabPrefillFromHistory(history('打开代码克斯项目', '打开Codex项目')),
  {
    phrase: 'Codex',
    wrongTranscript: '代码克斯',
    appMatcher: 'VS Code',
    priority: 'normal',
    source: 'history',
    extraction: 'changedSegment',
  },
  'history learning should prefill a focused candidate instead of the full sentence',
);

assert.deepEqual(
  extractChangedSegment('open code x workspace', 'open Codex workspace'),
  { raw: 'code x', final: 'Codex' },
  'English token boundaries should keep the whole spoken phrase',
);

assert.equal(
  buildVocabPrefillFromHistory(history('hello world', 'hello, world'))?.extraction,
  'fullText',
  'punctuation-only edits should not be presented as word-level candidates',
);

assert.equal(
  buildVocabPrefillFromHistory(history('same text', 'same text')),
  null,
  'unchanged history should not create a learning draft',
);

assert.equal(
  buildVocabPrefillFromHistory(history('代码克斯', 'Codex', null, 'com.todesktop.230313mzl4w4u92'))?.appMatcher,
  'com.todesktop.230313mzl4w4u92',
  'bundle id should be used when app name is unavailable',
);

assert.equal(
  buildVocabPrefillFromHistory(
    expertHistory(
      '帮我做一个买菜记账 app',
      '请构建一个家庭买菜记账 App，覆盖 Android / iOS 双端、收据上传、今日概览和 31 条记录可读性验收。',
    ),
  ),
  null,
  'expert style-pack expansion should not become a vocabulary learning candidate',
);

rmSync(tmpDir, { recursive: true, force: true });
console.log('vocab prefill helper ok');
