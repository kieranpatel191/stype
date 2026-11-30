// StyleMemory.tsx — 我的表达习惯:语音叮嘱 → LLM 整理 → 逐条确认 → 写库。
// 设计契约见 docs/zh-CN/2026-07-06-style-memory-redesign.zh-CN.md:
// LLM 只整理不落库;所有写入发生在用户点「写入」之后;replacement 类候选路由到
// 纠正规则(add_correction_rule),不进本板块。条目即生效(有条目=enabled),
// 每次写入/删除即时保存,没有独立的保存按钮。

import { useCallback, useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  addCorrectionRule,
  clearPendingStyleLearning,
  clearStyleMemory,
  dismissPendingStyleLearning,
  getSettings,
  getStyleMemory,
  listPendingStyleLearning,
  listenStyleLearningUpdated,
  organizeStyleMemoryInstruction,
  saveStyleMemory,
} from '../lib/ipc';
import { commitStyleLearningCandidate } from '../lib/styleLearningActions';
import { formatComboLabel } from '../lib/hotkey';
import type {
  ObservedPostInsertEdit,
  StyleMemoryCandidate,
  StyleMemoryProfile,
  StyleMemoryScopedSummary,
  UserPreferences,
} from '../lib/types';
import { Btn, Card, PageHeader, Pill } from './_atoms';

const EMPTY_PROFILE: StyleMemoryProfile = {
  enabled: false,
  globalSummary: '',
  appSummaries: [],
  stylePackSummaries: [],
  blockedExpressions: [],
  updatedAt: '',
};

// 条数软上限:注入端另有字符截断兜底。
const GLOBAL_LIMIT = 7;
const BLOCKED_LIMIT = 10;

type Notice = { tone: 'ok' | 'error'; text: string } | null;

interface StyleMemoryProps {
  onNavigate?: (tab: 'vocab' | 'style') => void;
}

export function StyleMemory({ onNavigate }: StyleMemoryProps) {
  const { t } = useTranslation();
  const [profile, setProfile] = useState<StyleMemoryProfile>(EMPTY_PROFILE);
  const [prefs, setPrefs] = useState<UserPreferences | null>(null);
  const [instruction, setInstruction] = useState('');
  const [candidates, setCandidates] = useState<StyleMemoryCandidate[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [organizing, setOrganizing] = useState(false);
  const [notice, setNotice] = useState<Notice>(null);
  const [selectedScope, setSelectedScope] = useState<string>('');
  const [customScopeApp, setCustomScopeApp] = useState('');
  const [quickHabitText, setQuickHabitText] = useState('');
  const [quickBlockedText, setQuickBlockedText] = useState('');
  const [observedEdits, setObservedEdits] = useState<ObservedPostInsertEdit[]>([]);

  const load = useCallback(async () => {
    setLoading(true);
    setNotice(null);
    try {
      const [nextProfile, nextPrefs, pendingObserved] = await Promise.all([
        getStyleMemory(),
        getSettings().catch(() => null as UserPreferences | null),
        listPendingStyleLearning().catch(() => [] as ObservedPostInsertEdit[]),
      ]);
      setProfile(nextProfile);
      setPrefs(nextPrefs);
      setObservedEdits(pendingObserved);
    } catch (error) {
      setNotice({ tone: 'error', text: t('styleMemory.loadFailed', { err: errorMessage(error) }) });
    } finally {
      setLoading(false);
    }
  }, [t]);

  useEffect(() => {
    void load();
    let unlisten: (() => void) | undefined;
    void listenStyleLearningUpdated(items => setObservedEdits(items)).then(fn => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, [load]);

  const globalEntries = useMemo(() => splitEntries(profile.globalSummary), [profile.globalSummary]);
  const entryCount =
    globalEntries.length +
    profile.appSummaries.length +
    profile.stylePackSummaries.length +
    profile.blockedExpressions.length;
  const triggerLabel = prefs ? formatComboLabel(prefs.dictationHotkey) : '';

  /** 全量落库:条目即生效(有任一条目 → enabled)。 */
  const persist = async (next: StyleMemoryProfile) => {
    const hasAny =
      splitEntries(next.globalSummary).length > 0 ||
      next.appSummaries.length > 0 ||
      next.blockedExpressions.length > 0 ||
      next.stylePackSummaries.length > 0;
    setBusy(true);
    try {
      const saved = await saveStyleMemory({ ...next, enabled: hasAny });
      setProfile(saved);
      return true;
    } catch (error) {
      setNotice({ tone: 'error', text: t('styleMemory.saveFailed', { err: errorMessage(error) }) });
      return false;
    } finally {
      setBusy(false);
    }
  };

  const addHabit = async (text: string, scopeApp: string | null) => {
    const value = text.trim();
    if (!value) return false;
    if (scopeApp && scopeApp.trim()) {
      const app = scopeApp.trim();
      const existing = profile.appSummaries.find(
        item => item.id === app || item.label === app,
      );
      // scoped 匹配只取第一条命中,同 App 的新习惯合并进既有摘要而不是另起一条。
      const appSummaries: StyleMemoryScopedSummary[] = existing
        ? profile.appSummaries.map(item =>
            item === existing ? { ...item, summary: `${item.summary}；${value}` } : item,
          )
        : [...profile.appSummaries, { id: app, label: app, summary: value }];
      return persist({ ...profile, appSummaries });
    }
    if (globalEntries.length >= GLOBAL_LIMIT) {
      setNotice({ tone: 'error', text: t('styleMemory.limitReached', { limit: GLOBAL_LIMIT }) });
      return false;
    }
    return persist({ ...profile, globalSummary: [...globalEntries, value].join('\n') });
  };

  const addBlocked = async (text: string) => {
    const value = text.trim();
    if (!value) return false;
    if (profile.blockedExpressions.includes(value)) return true;
    if (profile.blockedExpressions.length >= BLOCKED_LIMIT) {
      setNotice({ tone: 'error', text: t('styleMemory.limitReached', { limit: BLOCKED_LIMIT }) });
      return false;
    }
    return persist({ ...profile, blockedExpressions: [...profile.blockedExpressions, value] });
  };

  const onOrganize = async () => {
    const value = instruction.trim();
    if (!value) return;
    setOrganizing(true);
    setNotice(null);
    try {
      const next = await organizeStyleMemoryInstruction(value);
      setCandidates(next);
      if (next.length === 0) {
        setNotice({ tone: 'error', text: t('styleMemory.organizeEmpty') });
      }
    } catch (error) {
      setNotice({ tone: 'error', text: t('styleMemory.organizeFailed', { err: errorMessage(error) }) });
    } finally {
      setOrganizing(false);
    }
  };

  // LLM 不可用时的兜底:整句直接作为一条全局习惯。
  const onAddRaw = async () => {
    if (await addHabit(instruction, null)) {
      setInstruction('');
      setNotice({ tone: 'ok', text: t('styleMemory.writtenHabit') });
    }
  };

  const onConfirmCandidate = async (candidate: StyleMemoryCandidate) => {
    let ok = false;
    if (candidate.kind === 'habit') {
      ok = await addHabit(candidate.text, candidate.scopeApp ?? null);
      if (ok) setNotice({ tone: 'ok', text: t('styleMemory.writtenHabit') });
    } else if (candidate.kind === 'blocked') {
      ok = await addBlocked(candidate.text);
      if (ok) setNotice({ tone: 'ok', text: t('styleMemory.writtenBlocked') });
    } else if (candidate.kind === 'replacement' && candidate.wrong && candidate.right) {
      // 边界路由:替换意图写进纠正规则(确定性 find/replace),不进本板块。
      try {
        await addCorrectionRule(candidate.wrong, candidate.right);
        ok = true;
        setNotice({
          tone: 'ok',
          text: t('styleMemory.writtenReplacement', { wrong: candidate.wrong, right: candidate.right }),
        });
      } catch (error) {
        setNotice({ tone: 'error', text: t('styleMemory.saveFailed', { err: errorMessage(error) }) });
      }
    }
    if (ok) {
      setCandidates(current => current.filter(item => item !== candidate));
    }
  };

  const onDismissCandidate = (candidate: StyleMemoryCandidate) => {
    setCandidates(current => current.filter(item => item !== candidate));
  };

  const removeGlobalEntry = (index: number) => {
    const next = globalEntries.filter((_, i) => i !== index);
    void persist({ ...profile, globalSummary: next.join('\n') });
  };

  const removeAppEntry = (index: number) => {
    void persist({ ...profile, appSummaries: profile.appSummaries.filter((_, i) => i !== index) });
  };

  const removeBlocked = (index: number) => {
    void persist({
      ...profile,
      blockedExpressions: profile.blockedExpressions.filter((_, i) => i !== index),
    });
  };

  const onClear = async () => {
    if (!confirm(t('styleMemory.clearConfirm'))) return;
    setBusy(true);
    setNotice(null);
    try {
      const cleared = await clearStyleMemory();
      setProfile(cleared);
      setCandidates([]);
      setNotice({ tone: 'ok', text: t('styleMemory.cleared') });
    } catch (error) {
      setNotice({ tone: 'error', text: t('styleMemory.saveFailed', { err: errorMessage(error) }) });
    } finally {
      setBusy(false);
    }
  };

  const disabled = loading || busy;

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 16, minHeight: 0 }}>
      <PageHeader
        kicker={t('styleMemory.kicker')}
        title={t('styleMemory.title')}
        desc={t('styleMemory.desc')}
        right={(
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap', justifyContent: 'flex-end' }}>
            <Pill tone={entryCount > 0 ? 'ok' : 'outline'}>
              {entryCount > 0 ? t('styleMemory.activeCount', { count: entryCount }) : t('styleMemory.inactive')}
            </Pill>
            {profile.updatedAt && (
              <Pill tone="outline">{t('styleMemory.updatedAt', { value: formatDate(profile.updatedAt) })}</Pill>
            )}
          </div>
        )}
      />

      {notice && (
        <div
          role={notice.tone === 'error' ? 'alert' : 'status'}
          style={{
            padding: '9px 11px',
            borderRadius: 'var(--ol-r-md)',
            border: `0.5px solid ${notice.tone === 'error' ? 'rgba(239,68,68,0.32)' : 'rgba(34,197,94,0.28)'}`,
            background: notice.tone === 'error' ? 'rgba(239,68,68,0.07)' : 'var(--ol-ok-soft)',
            color: notice.tone === 'error' ? 'var(--ol-err)' : 'var(--ol-ok)',
            fontSize: 12,
            lineHeight: 1.5,
          }}
        >
          {notice.text}
        </div>
      )}

      {/* ── 上屏后 8 秒焦点微调无感观测候选 ── */}
      {observedEdits.length > 0 && (
        <Card style={{ border: '0.5px solid var(--ol-blue)', background: 'var(--ol-blue-soft)' }}>
          <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 10 }}>
            <SectionTitle title={t('styleLearn.observedTitle')} desc={t('styleLearn.observedDesc')} />
            <Btn
              size="sm"
              variant="ghost"
              disabled={busy}
              onClick={() => {
                void (async () => {
                  await clearPendingStyleLearning();
                  setObservedEdits([]);
                })();
              }}
            >
              {t('styleLearn.observedClearAll')}
            </Btn>
          </div>
          <div style={{ display: 'grid', gap: 8 }}>
            {observedEdits.map(item => (
              <div
                key={item.id}
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 10,
                  padding: '9px 11px',
                  borderRadius: 'var(--ol-r-md)',
                  background: 'var(--ol-surface)',
                  minWidth: 0,
                }}
              >
                <Pill size="sm" tone="blue">
                  {item.candidate.kind === 'replacement'
                    ? t('styleLearn.kindReplacement')
                    : item.candidate.kind === 'blockedExpression'
                      ? t('styleLearn.kindBlocked')
                      : item.candidate.scopeApp
                        ? t('styleLearn.kindScopedHabit', { app: item.candidate.scopeApp })
                        : t('styleLearn.kindGlobalHabit')}
                </Pill>
                <div style={{ flex: 1, minWidth: 0, fontSize: 12.5, color: 'var(--ol-ink)', lineHeight: 1.5 }}>
                  <div style={{ fontWeight: 600 }}>{item.candidate.summary}</div>
                  {item.appName && (
                    <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 2 }}>{item.appName}</div>
                  )}
                </div>
                <Btn
                  size="sm"
                  variant="blue"
                  disabled={busy}
                  onClick={() => {
                    void (async () => {
                      setBusy(true);
                      try {
                        await commitStyleLearningCandidate(item.candidate);
                        await dismissPendingStyleLearning(item.id);
                        setObservedEdits(prev => prev.filter(x => x.id !== item.id));
                        const refreshed = await getStyleMemory();
                        setProfile(refreshed);
                        setNotice({ tone: 'ok', text: t('styleLearn.appliedToast') });
                      } catch (error) {
                        setNotice({ tone: 'error', text: errorMessage(error) });
                      } finally {
                        setBusy(false);
                      }
                    })();
                  }}
                >
                  {item.candidate.kind === 'replacement'
                    ? t('styleLearn.applyReplacement')
                    : item.candidate.kind === 'blockedExpression'
                      ? t('styleLearn.applyBlocked')
                      : t('styleLearn.applyHabit')}
                </Btn>
                <Btn
                  size="sm"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => {
                    void (async () => {
                      await dismissPendingStyleLearning(item.id);
                      setObservedEdits(prev => prev.filter(x => x.id !== item.id));
                    })();
                  }}
                >
                  {t('styleMemory.dismiss')}
                </Btn>
              </div>
            ))}
          </div>
        </Card>
      )}

      {/* ── 主路:说一句要求 → 整理 ── */}
      <Card>
        <SectionTitle
          title={t('styleMemory.instructionTitle')}
          desc={t('styleMemory.instructionDesc', { trigger: triggerLabel || 'RightOption' })}
        />
        <textarea
          value={instruction}
          onChange={event => setInstruction(event.target.value)}
          placeholder={t('styleMemory.instructionPlaceholder')}
          disabled={disabled || organizing}
          style={textareaStyle(64)}
        />
        <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', marginTop: 10 }}>
          <Btn variant="blue" icon="sparkle" onClick={() => void onOrganize()} disabled={disabled || organizing || !instruction.trim()}>
            {organizing ? t('styleMemory.organizing') : t('styleMemory.organize')}
          </Btn>
          <Btn variant="ghost" onClick={() => void onAddRaw()} disabled={disabled || organizing || !instruction.trim()}>
            {t('styleMemory.addAsHabit')}
          </Btn>
        </div>
      </Card>

      {/* ── 候选确认:LLM 整理结果,确认前不写库 ── */}
      {candidates.length > 0 && (
        <Card>
          <SectionTitle title={t('styleMemory.candidatesTitle')} desc="" />
          <div style={{ display: 'grid', gap: 8 }}>
            {candidates.map((candidate, index) => (
              <div
                key={`${candidate.kind}-${index}`}
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 10,
                  padding: '9px 11px',
                  borderRadius: 'var(--ol-r-md)',
                  background: 'var(--ol-surface-2)',
                  minWidth: 0,
                }}
              >
                <Pill
                  size="sm"
                  tone={candidate.kind === 'habit' ? 'blue' : candidate.kind === 'blocked' ? 'outline' : 'dark'}
                >
                  {t(`styleMemory.kind${candidate.kind === 'habit' ? 'Habit' : candidate.kind === 'blocked' ? 'Blocked' : 'Replacement'}`)}
                </Pill>
                <div style={{ flex: 1, minWidth: 0, fontSize: 12.5, color: 'var(--ol-ink)', lineHeight: 1.5 }}>
                  {candidate.kind === 'replacement'
                    ? `${candidate.wrong} → ${candidate.right}`
                    : candidate.text}
                  {candidate.scopeApp && (
                    <Pill size="sm" tone="outline" style={{ marginLeft: 8 }}>{candidate.scopeApp}</Pill>
                  )}
                  {candidate.kind === 'replacement' && (
                    <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 3 }}>
                      {t('styleMemory.replacementHint')}
                    </div>
                  )}
                </div>
                <Btn size="sm" variant="blue" onClick={() => void onConfirmCandidate(candidate)} disabled={busy}>
                  {t('styleMemory.confirmWrite')}
                </Btn>
                <Btn size="sm" variant="ghost" onClick={() => onDismissCandidate(candidate)} disabled={busy}>
                  {t('styleMemory.dismiss')}
                </Btn>
              </div>
            ))}
          </div>
        </Card>
      )}

      {/* ── 按应用场景与禁用词直添栏（离线免调 LLM） ── */}
      <Card>
        <SectionTitle
          title={t('styleLearn.quickScopeTitle')}
          desc={t('styleLearn.quickScopeDesc')}
        />
        <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center', marginBottom: 10 }}>
          {[
            { id: '', label: t('styleLearn.scopeGlobalChip') },
            { id: '微信', label: t('styleLearn.appPresets.wechat') },
            { id: '飞书', label: t('styleLearn.appPresets.feishu') },
            { id: 'Cursor', label: t('styleLearn.appPresets.cursor') },
            { id: 'VS Code', label: t('styleLearn.appPresets.vscode') },
            { id: 'Mail', label: t('styleLearn.appPresets.mail') },
            { id: 'Notion', label: t('styleLearn.appPresets.notion') },
            { id: 'Terminal', label: t('styleLearn.appPresets.terminal') },
          ].map(preset => {
            const active = selectedScope === preset.id && !customScopeApp.trim();
            return (
              <button
                key={preset.id || 'global'}
                type="button"
                onClick={() => {
                  setSelectedScope(preset.id);
                  setCustomScopeApp('');
                }}
                style={{
                  padding: '4px 10px',
                  borderRadius: 999,
                  border: active ? '0.5px solid var(--ol-blue)' : '0.5px solid var(--ol-line)',
                  background: active ? 'var(--ol-blue-soft)' : 'var(--ol-surface-2)',
                  color: active ? 'var(--ol-accent-text)' : 'var(--ol-ink-2)',
                  fontFamily: 'inherit',
                  fontSize: 11.5,
                  fontWeight: active ? 600 : 500,
                  cursor: 'pointer',
                }}
              >
                {preset.label}
              </button>
            );
          })}
          <input
            type="text"
            value={customScopeApp}
            onChange={e => setCustomScopeApp(e.target.value)}
            placeholder={t('styleLearn.scopeCustomPlaceholder')}
            style={{
              width: 120,
              padding: '4px 9px',
              borderRadius: 999,
              border: '0.5px solid var(--ol-line-strong)',
              background: 'var(--ol-surface-2)',
              color: 'var(--ol-ink)',
              fontFamily: 'inherit',
              fontSize: 11.5,
            }}
          />
        </div>

        <div style={{ display: 'flex', gap: 8, marginBottom: 8 }}>
          <input
            type="text"
            value={quickHabitText}
            onChange={e => setQuickHabitText(e.target.value)}
            placeholder={t('styleLearn.habitQuickPlaceholder', {
              scope: customScopeApp.trim() || selectedScope || t('styleLearn.scopeGlobalChip'),
            })}
            disabled={disabled}
            style={{
              flex: 1,
              minWidth: 0,
              padding: '8px 11px',
              borderRadius: 'var(--ol-r-md)',
              border: '0.5px solid var(--ol-line-strong)',
              background: 'var(--ol-surface-2)',
              color: 'var(--ol-ink)',
              fontFamily: 'inherit',
              fontSize: 12.5,
            }}
          />
          <Btn
            variant="blue"
            size="sm"
            disabled={disabled || !quickHabitText.trim()}
            onClick={() => {
              void (async () => {
                const targetScope = customScopeApp.trim() || selectedScope || null;
                if (await addHabit(quickHabitText, targetScope)) {
                  setQuickHabitText('');
                  setNotice({ tone: 'ok', text: t('styleMemory.writtenHabit') });
                }
              })();
            }}
          >
            {t('styleLearn.addScopedHabitBtn')}
          </Btn>
        </div>

        <div style={{ display: 'flex', gap: 8 }}>
          <input
            type="text"
            value={quickBlockedText}
            onChange={e => setQuickBlockedText(e.target.value)}
            placeholder={t('styleLearn.blockedQuickPlaceholder')}
            disabled={disabled}
            style={{
              flex: 1,
              minWidth: 0,
              padding: '8px 11px',
              borderRadius: 'var(--ol-r-md)',
              border: '0.5px solid var(--ol-line-strong)',
              background: 'var(--ol-surface-2)',
              color: 'var(--ol-ink)',
              fontFamily: 'inherit',
              fontSize: 12.5,
            }}
          />
          <Btn
            variant="ghost"
            size="sm"
            disabled={disabled || !quickBlockedText.trim()}
            onClick={() => {
              void (async () => {
                if (await addBlocked(quickBlockedText)) {
                  setQuickBlockedText('');
                  setNotice({ tone: 'ok', text: t('styleMemory.writtenBlocked') });
                }
              })();
            }}
          >
            {t('styleLearn.addBlockedQuickBtn')}
          </Btn>
        </div>
      </Card>

      {/* ── 已确认的习惯(条目即生效,删除即失效) ── */}
      <Card>
        <SectionTitle title={t('styleMemory.entriesTitle')} desc={t('styleMemory.entriesDesc')} />
        {entryCount === 0 && (
          <div style={{ fontSize: 12, color: 'var(--ol-ink-4)', padding: '6px 2px' }}>
            {t('styleMemory.entriesEmpty')}
          </div>
        )}
        <div style={{ display: 'grid', gap: 6 }}>
          {globalEntries.map((entry, index) => (
            <EntryRow key={`g-${index}`} scope={t('styleMemory.scopeGlobal')} text={entry} onRemove={() => removeGlobalEntry(index)} disabled={disabled} />
          ))}
          {profile.appSummaries.map((item, index) => (
            <EntryRow key={`a-${index}`} scope={item.label || item.id} text={item.summary} onRemove={() => removeAppEntry(index)} disabled={disabled} />
          ))}
        </div>
        {profile.blockedExpressions.length > 0 && (
          <>
            <div style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink-2)', margin: '14px 0 6px' }}>
              {t('styleMemory.blockedTitle')}
            </div>
            <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
              {profile.blockedExpressions.map((word, index) => (
                <span
                  key={`b-${index}`}
                  style={{
                    display: 'inline-flex',
                    alignItems: 'center',
                    gap: 6,
                    padding: '4px 6px 4px 10px',
                    borderRadius: 999,
                    background: 'var(--ol-line-soft)',
                    fontSize: 12,
                    color: 'var(--ol-ink-2)',
                  }}
                >
                  {word}
                  <button
                    type="button"
                    aria-label={t('common.delete')}
                    onClick={() => removeBlocked(index)}
                    disabled={disabled}
                    style={{ border: 0, background: 'transparent', color: 'var(--ol-ink-4)', cursor: 'default', fontSize: 12, padding: 0, fontFamily: 'inherit' }}
                  >
                    ✕
                  </button>
                </span>
              ))}
            </div>
            <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 6 }}>{t('styleMemory.blockedDesc')}</div>
          </>
        )}
        {profile.stylePackSummaries.length > 0 && (
          <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 12 }}>
            {t('styleMemory.legacyPacks')}
          </div>
        )}
      </Card>

      {/* ── 边界指引:别把东西放错层 ── */}
      <Card padding={14}>
        <div style={{ fontSize: 12.5, fontWeight: 700, color: 'var(--ol-ink)', marginBottom: 6 }}>
          {t('styleMemory.boundaryTitle')}
        </div>
        <div style={{ fontSize: 12, color: 'var(--ol-ink-3)', lineHeight: 1.7 }}>
          <div>{t('styleMemory.boundaryVocab')}</div>
          <div>{t('styleMemory.boundaryCorrection')}</div>
          <div>{t('styleMemory.boundaryStyle')}</div>
        </div>
        {onNavigate && (
          <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', marginTop: 10 }}>
            <Btn size="sm" variant="soft" onClick={() => onNavigate('vocab')}>{t('styleMemory.openVocab')}</Btn>
            <Btn size="sm" variant="soft" onClick={() => onNavigate('style')}>{t('styleMemory.openStyle')}</Btn>
          </div>
        )}
      </Card>

      <div style={{ display: 'flex', justifyContent: 'flex-start' }}>
        <Btn variant="ghost" icon="trash" onClick={() => void onClear()} disabled={disabled || (entryCount === 0 && profile.stylePackSummaries.length === 0)}>
          {t('styleMemory.clear')}
        </Btn>
      </div>
    </div>
  );
}

function EntryRow({ scope, text, onRemove, disabled }: { scope: string; text: string; onRemove: () => void; disabled: boolean }) {
  const { t } = useTranslation();
  return (
    <div
      style={{
        display: 'flex',
        alignItems: 'center',
        gap: 10,
        padding: '8px 11px',
        borderRadius: 'var(--ol-r-md)',
        background: 'var(--ol-surface-2)',
        minWidth: 0,
      }}
    >
      <Pill size="sm" tone="outline">{scope}</Pill>
      <span style={{ flex: 1, minWidth: 0, fontSize: 12.5, color: 'var(--ol-ink)', lineHeight: 1.5 }}>{text}</span>
      <Btn size="sm" variant="ghost" onClick={onRemove} disabled={disabled}>
        {t('common.delete')}
      </Btn>
    </div>
  );
}

function SectionTitle({ title, desc }: { title: string; desc: string }) {
  return (
    <div style={{ marginBottom: 10 }}>
      <div style={{ fontSize: 13, fontWeight: 700, color: 'var(--ol-ink)', marginBottom: 3 }}>{title}</div>
      {desc && <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.5 }}>{desc}</div>}
    </div>
  );
}

function textareaStyle(minHeight: number) {
  return {
    width: '100%',
    minHeight,
    resize: 'vertical' as const,
    border: '0.5px solid var(--ol-line-strong)',
    borderRadius: 'var(--ol-r-md)',
    background: 'var(--ol-surface-2)',
    padding: '10px 11px',
    fontFamily: 'inherit',
    fontSize: 12.5,
    color: 'var(--ol-ink)',
    lineHeight: 1.55,
    boxSizing: 'border-box' as const,
  };
}

/** 兼容旧数据:globalSummary 是自由文本,按行拆成条目。 */
function splitEntries(value: string): string[] {
  return value
    .split('\n')
    .map(line => line.trim())
    .filter(Boolean);
}

function formatDate(value: string): string {
  const time = Date.parse(value);
  if (Number.isNaN(time)) return value;
  return new Date(time).toLocaleString();
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
