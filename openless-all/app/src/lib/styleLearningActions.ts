import { addCorrectionRule, getStyleMemory, saveStyleMemory } from './ipc';
import type { StyleEditLearningCandidate } from './types';

export async function commitStyleLearningCandidate(
  candidate: StyleEditLearningCandidate,
): Promise<void> {
  if (candidate.kind === 'replacement' && candidate.wrong && candidate.right) {
    await addCorrectionRule(candidate.wrong, candidate.right);
    return;
  }

  if (candidate.kind === 'blockedExpression' && candidate.blocked) {
    const profile = await getStyleMemory();
    if (!profile.blockedExpressions.includes(candidate.blocked)) {
      await saveStyleMemory({
        ...profile,
        enabled: true,
        blockedExpressions: [...profile.blockedExpressions, candidate.blocked],
      });
    }
    return;
  }

  if (candidate.kind === 'scopedAppHabit') {
    const profile = await getStyleMemory();
    const scope = candidate.scopeApp?.trim();
    if (scope) {
      const existing = profile.appSummaries.find(a => a.id === scope || a.label === scope);
      const appSummaries = existing
        ? profile.appSummaries.map(a =>
            a === existing && !a.summary.includes(candidate.summary)
              ? { ...a, summary: `${a.summary}; ${candidate.summary}` }
              : a,
          )
        : [...profile.appSummaries, { id: scope, label: scope, summary: candidate.summary }];
      await saveStyleMemory({ ...profile, enabled: true, appSummaries });
    } else {
      const lines = profile.globalSummary
        .split('\n')
        .map(l => l.trim())
        .filter(Boolean);
      if (!lines.includes(candidate.summary)) {
        await saveStyleMemory({
          ...profile,
          enabled: true,
          globalSummary: [...lines, candidate.summary].join('\n'),
        });
      }
    }
  }
}
