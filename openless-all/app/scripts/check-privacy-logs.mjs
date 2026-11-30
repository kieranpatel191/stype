import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const args = parseArgs(process.argv.slice(2));

const sourceChecks = [
  {
    relativePath: 'src-tauri/src/asr/volcengine.rs',
    required: [
      {
        pattern: 'asr_response_log_summary',
        reason: 'ASR response logs should go through the safe summary helper.',
      },
      {
        pattern: '[asr] server response {}',
        reason: 'ASR response log line should print the summary, not raw JSON.',
      },
    ],
    forbidden: [
      {
        pattern: '[asr] server JSON',
        reason: 'Raw ASR JSON can contain spoken text.',
      },
    ],
  },
  {
    relativePath: 'src-tauri/src/polish.rs',
    required: [
      {
        pattern: 'sanitized_llm_error_body',
        reason: 'LLM error logs should use the sanitizer.',
      },
      {
        pattern: 'body_chars={}',
        reason: 'Successful LLM response logs should only expose body length.',
      },
    ],
    forbidden: [
      {
        pattern: 'response body',
        reason: 'LLM response body can contain user content.',
      },
      {
        pattern: 'payload preview',
        reason: 'SSE payload previews can contain user content.',
      },
      {
        pattern: 'body_preview',
        reason: 'Body previews can contain user content.',
      },
    ],
  },
];

const sourceViolations = [];
for (const check of sourceChecks) {
  const filePath = path.join(appDir, check.relativePath);
  const source = readFileSync(filePath, 'utf8');

  for (const item of check.required) {
    if (!source.includes(item.pattern)) {
      sourceViolations.push({
        file: check.relativePath,
        pattern: item.pattern,
        reason: item.reason,
        kind: 'missing-required',
      });
    }
  }

  for (const item of check.forbidden) {
    if (source.includes(item.pattern)) {
      sourceViolations.push({
        file: check.relativePath,
        pattern: item.pattern,
        reason: item.reason,
        kind: 'forbidden-source',
      });
    }
  }
}

if (sourceViolations.length > 0) {
  console.error('privacy log guard failed: source can still log ASR/LLM content.');
  for (const violation of sourceViolations) {
    console.error(
      `- ${violation.file}: ${violation.kind} ${JSON.stringify(violation.pattern)} (${violation.reason})`,
    );
  }
  process.exitCode = 1;
} else {
  console.log(`privacy source guard ok: ${sourceChecks.length} files`);
}

const runtimePrivacyRules = [
  {
    pattern: /\[asr\] server JSON:/,
    reason: 'raw ASR JSON log',
  },
  {
    pattern: /\[asr\].*"text"\s*:\s*"/,
    reason: 'ASR log includes transcript text',
  },
  {
    pattern: /\[llm\].*(response body|payload preview|body_preview)/i,
    reason: 'LLM log includes body preview',
  },
  {
    pattern: /\[llm\].*HTTP \d{3} \{.*"(message|content|text)"\s*:\s*"/,
    reason: 'LLM HTTP error log includes free-form body text',
  },
];

if (args.runtimeLog) {
  scanRuntimeLog(args.runtimeLog, args.since);
}

assert.equal(sourceViolations.length, 0);

function scanRuntimeLog(logPath, since) {
  if (!existsSync(logPath)) {
    throw new Error(`runtime log not found: ${logPath}`);
  }

  const sinceMs = since ? parseLogTimestamp(since) : null;
  const lines = readFileSync(logPath, 'utf8').split(/\r?\n/);
  const violations = [];

  lines.forEach((line, index) => {
    if (!line.trim()) return;
    if (sinceMs !== null) {
      const timestamp = line.match(/^\d{4}-\d{2}-\d{2}T\S+?Z/)?.[0];
      if (!timestamp || parseLogTimestamp(timestamp) < sinceMs) return;
    }

    const matchedRule = runtimePrivacyRules.find(rule => rule.pattern.test(line));
    if (!matchedRule) return;
    violations.push({
      lineNumber: index + 1,
      reason: matchedRule.reason,
      preview: line.slice(0, 180),
    });
  });

  if (violations.length > 0) {
    console.error(`privacy runtime log guard failed: ${violations.length} suspicious lines`);
    for (const violation of violations.slice(0, 20)) {
      console.error(`- ${violation.lineNumber}: ${violation.reason}: ${violation.preview}`);
    }
    process.exitCode = 1;
  } else {
    const sinceText = since ? ` since ${since}` : '';
    console.log(`privacy runtime log guard ok:${sinceText} ${logPath}`);
  }
}

function parseArgs(values) {
  const parsed = {
    runtimeLog: null,
    since: null,
  };

  for (let i = 0; i < values.length; i += 1) {
    const value = values[i];
    if (value === '--runtime-log') {
      parsed.runtimeLog = values[i + 1];
      i += 1;
    } else if (value === '--since') {
      parsed.since = values[i + 1];
      i += 1;
    } else {
      throw new Error(`unknown argument: ${value}`);
    }
  }

  if (parsed.since) {
    parseLogTimestamp(parsed.since);
  }
  return parsed;
}

function parseLogTimestamp(value) {
  const normalized = String(value).replace(/(\.\d{3})\d+Z$/, '$1Z');
  const ms = Date.parse(normalized);
  if (Number.isNaN(ms)) {
    throw new Error(`invalid timestamp: ${value}`);
  }
  return ms;
}
