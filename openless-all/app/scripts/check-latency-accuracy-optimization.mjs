import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(appDir, '../..');

const checks = [
  {
    file: 'openless-all/app/src-tauri/src/types.rs',
    tokens: [
      'pub first_visible_preview_ms: Option<u64>',
      'pub scene_route_ms: Option<u64>',
      'pub stream_guard_reason: Option<String>',
      'pub correction_outcome: Option<String>',
      'normalize_numbered_required_heading_lines',
      'strip_ordered_heading_marker',
    ],
  },
  {
    file: 'openless-all/app/src-tauri/src/coordinator/dictation.rs',
    tokens: [
      'struct StreamGuardDecision',
      'fn decide_streaming_insert',
      'personal-terms-available',
      'scene-route-applied',
      'expert-pack',
      'latency.first_visible_preview_ms',
      'latency.scene_route_ms',
      'latency.stream_guard_reason',
      'latency.correction_outcome',
      'style_pack_is_expert_lane',
    ],
  },
  {
    file: 'openless-all/app/src/lib/types.ts',
    tokens: [
      'firstVisiblePreviewMs?: number | null',
      'sceneRouteMs?: number | null',
      'streamGuardReason?: string | null',
      'correctionOutcome?: string | null',
    ],
  },
  {
    file: 'openless-all/app/scripts/check-latency-baseline.mjs',
    tokens: ['firstVisiblePreviewMs', 'sceneRouteMs'],
  },
  {
    file: 'openless-all/app/src/components/Capsule.tsx',
    tokens: ['message ? (', '<CenterText os={os} kind="processing"'],
  },
  {
    file: 'openless-all/app/src/components/ResultCard.tsx',
    tokens: ['latencyBreakdownText', 'resultCard.latencyBreakdown', 'streamGuardReason', 'correctionOutcome'],
  },
  {
    file: 'docs/superpowers/specs/2026-07-04-stype-latency-accuracy-optimization-spec.zh-CN.md',
    tokens: ['精准优先', 'StreamGuard', 'firstVisiblePreviewMs', 'format-only repair'],
  },
  {
    file: 'architecture.md',
    tokens: ['安全版 `format-only repair`', '不用空占位假装修复'],
  },
];

const errors = [];

for (const check of checks) {
  const absolutePath = path.join(repoRoot, check.file);
  if (!fs.existsSync(absolutePath)) {
    errors.push(`${check.file}: file missing`);
    continue;
  }
  const text = fs.readFileSync(absolutePath, 'utf8');
  for (const token of check.tokens) {
    if (!text.includes(token)) {
      errors.push(`${check.file}: missing token ${token}`);
    }
  }
}

if (errors.length > 0) {
  for (const error of errors) console.error(`latency accuracy optimization contract failed: ${error}`);
  process.exit(1);
}

console.log('latencyAccuracyOptimization=true');
