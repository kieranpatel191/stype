// Overview.tsx — 真实指标，从 listHistory + getCredentials 派生。

import { useCallback, useEffect, useMemo, useState, type CSSProperties } from 'react';
import { useTranslation } from 'react-i18next';
import { Icon } from '../components/Icon';
import { SpeedDoctorBadge, SpeedDoctorPanel } from '../components/SpeedDoctorPanel';
import { KbdCap } from '../components/ui/KbdCap';
import { Waveform } from '../components/ui/Waveform';
import { formatComboLabel } from '../lib/hotkey';
import {
  checkAccessibilityPermission,
  checkMicrophonePermission,
  getCredentials,
  isTauri,
  listHistory,
} from '../lib/ipc';
import type {
  CapsulePayload,
  CredentialsStatus,
  DictationSession,
  PermissionStatus,
} from '../lib/types';
import { useHotkeySettings } from '../state/HotkeySettingsContext';
import { Btn, Card, Pill } from './_atoms';

interface OverviewProps {
  onOpenHistory?: () => void;
  onOpenSettings?: (section?: 'permissions' | 'providers') => void;
  onNavigate?: (tab: OverviewNavTarget) => void;
}

type PermissionProbeStatus = PermissionStatus | 'loading' | 'error';
type OverviewNavTarget = 'omniHub' | 'history' | 'assistant' | 'snippets' | 'vocab' | 'style' | 'styleMemory' | 'translation' | 'selectionAsk';
type FirstTestKind =
  | 'checking'
  | 'ready'
  | 'needsMicrophone'
  | 'needsAccessibility'
  | 'needsAsrKey'
  | 'needsLlmKey'
  | 'testRunning'
  | 'testInserted'
  | 'testCopied'
  | 'testFailed';

const ASR_NAME_KEY_BY_ID: Record<string, string> = {
  volcengine: 'asrVolcengine',
  bailian: 'asrBailian',
  siliconflow: 'asrSiliconflow',
  zhipu: 'asrZhipu',
  groq: 'asrGroq',
  whisper: 'asrWhisper',
  'foundry-local-whisper': 'asrFoundryLocalWhisper',
  'local-qwen3': 'asrLocalQwen3',
};

const LLM_NAME_KEY_BY_ID: Record<string, string> = {
  ark: 'ark',
  deepseek: 'deepseek',
  siliconflow: 'siliconflow',
  openai: 'openai',
  codex_oauth: 'codexOAuth',
  mimo: 'mimo',
  cometapi: 'cometapi',
  openrouterFree: 'openrouterFree',
  alibabaCoding: 'alibabaCoding',
  codingPlanX: 'codingPlanX',
  custom: 'custom',
};

const CAPABILITY_MAP_ITEMS: Array<{ id: string; icon: string; tab: OverviewNavTarget }> = [
  { id: 'accuracy', icon: 'vocab', tab: 'vocab' },
  { id: 'professional', icon: 'style', tab: 'style' },
  { id: 'habit', icon: 'user', tab: 'styleMemory' },
  { id: 'reuse', icon: 'doc', tab: 'snippets' },
  { id: 'translate', icon: 'translate', tab: 'translation' },
  { id: 'ask', icon: 'selectionAsk', tab: 'selectionAsk' },
];

export function Overview({ onOpenHistory, onOpenSettings, onNavigate }: OverviewProps) {
  const { t } = useTranslation();
  const [history, setHistory] = useState<DictationSession[]>([]);
  const [historyError, setHistoryError] = useState(false);
  const [credsError, setCredsError] = useState(false);
  const [permissions, setPermissions] = useState<{ accessibility: PermissionProbeStatus; microphone: PermissionProbeStatus }>({
    accessibility: 'loading',
    microphone: 'loading',
  });
  const [capsule, setCapsule] = useState<CapsulePayload | null>(null);
  // 极简首页(L 稿构图)里,能力地图/首次测试/自检默认收起,这里是手动展开开关(仅本次会话)。
  const [showToolkit, setShowToolkit] = useState(false);
  const [showSpeedDoctor, setShowSpeedDoctor] = useState(false);
  // 凭证是否已从后端加载过一次:避免用占位 false 误判"未配置"而闪一下引导版首页。
  const [credsLoaded, setCredsLoaded] = useState(false);
  const [creds, setCreds] = useState<CredentialsStatus>({
    activeAsrProvider: 'volcengine',
    activeLlmProvider: 'ark',
    asrConfigured: false,
    llmConfigured: false,
    asrAuthMode: 'missing',
    asrResourceId: null,
    volcengineConfigured: false,
    arkConfigured: false,
  });
  const { prefs } = useHotkeySettings();

  const refreshHistory = useCallback(() => {
    setHistoryError(false);
    listHistory()
      .then(setHistory)
      .catch(error => {
        console.error('[overview] failed to load history', error);
        setHistoryError(true);
      });
  }, []);

  const refreshCredentials = useCallback(() => {
    getCredentials()
      .then(status => {
        setCreds(status);
        setCredsError(false);
        setCredsLoaded(true);
      })
      .catch(error => {
        console.error('[overview] failed to load credentials status', error);
        setCredsError(true);
      });
  }, []);

  const refreshPermissions = useCallback(() => {
    setPermissions({ accessibility: 'loading', microphone: 'loading' });
    Promise.all([
      checkAccessibilityPermission(),
      checkMicrophonePermission(),
    ])
      .then(([accessibility, microphone]) => {
        setPermissions({ accessibility, microphone });
      })
      .catch(error => {
        console.error('[overview] failed to load permissions', error);
        setPermissions({ accessibility: 'error', microphone: 'error' });
      });
  }, []);

  const refreshReadiness = useCallback(() => {
    refreshHistory();
    refreshCredentials();
    refreshPermissions();
  }, [refreshCredentials, refreshHistory, refreshPermissions]);

  useEffect(() => {
    refreshReadiness();
  }, [refreshReadiness]);

  useEffect(() => {
    if (!isTauri) return undefined;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    let refreshTimer: number | undefined;
    (async () => {
      const { listen } = await import('@tauri-apps/api/event');
      const handle = await listen<CapsulePayload>('capsule:state', event => {
        const payload = event.payload;
        setCapsule(payload);
        if (payload.state === 'done' || payload.state === 'error') {
          if (refreshTimer) window.clearTimeout(refreshTimer);
          refreshTimer = window.setTimeout(refreshHistory, 300);
        }
      });
      if (cancelled) handle();
      else unlisten = handle;
    })().catch(error => console.warn('[overview] capsule state listener failed', error));
    return () => {
      cancelled = true;
      if (refreshTimer) window.clearTimeout(refreshTimer);
      if (unlisten) unlisten();
    };
  }, [refreshHistory]);

  const metrics = useMemo(() => {
    const today = new Date();
    today.setHours(0, 0, 0, 0);
    const todays = history.filter(s => new Date(s.createdAt) >= today);
    const charsToday = todays.reduce((acc, s) => acc + s.finalText.length, 0);
    const segmentsToday = todays.length;
    const totalDurationMs = todays.reduce((acc, s) => acc + (s.durationMs ?? 0), 0);
    const avgDurationMs = segmentsToday > 0 ? totalDurationMs / segmentsToday : null;
    const latencySamples = todays
      .map(s => s.latency?.totalMs)
      .filter((ms): ms is number => typeof ms === 'number' && ms > 0);
    const avgLatencyMs =
      latencySamples.length > 0
        ? latencySamples.reduce((acc, ms) => acc + ms, 0) / latencySamples.length
        : null;
    return { charsToday, segmentsToday, totalDurationMs, avgDurationMs, avgLatencyMs, latencySampleCount: latencySamples.length };
  }, [history]);

  // 周历:过去 7 天每天的条数
  const weekly = useMemo(() => {
    const buckets = Array(7).fill(0);
    const today = new Date();
    today.setHours(0, 0, 0, 0);
    history.forEach(s => {
      const d = new Date(s.createdAt);
      const diff = Math.floor((today.getTime() - d.setHours(0, 0, 0, 0)) / 86400000);
      if (diff >= 0 && diff < 7) {
        buckets[6 - diff] += 1;
      }
    });
    return buckets;
  }, [history]);

  const asrProviderId = creds.activeAsrProvider || 'volcengine';
  const llmProviderId = creds.activeLlmProvider || 'ark';
  const asrNameKey = ASR_NAME_KEY_BY_ID[asrProviderId];
  const llmNameKey = LLM_NAME_KEY_BY_ID[llmProviderId];
  const asrProviderName = asrNameKey
    ? t(`settings.providers.presets.${asrNameKey}`)
    : asrProviderId;
  const llmProviderName = llmNameKey
    ? t(`settings.providers.presets.${llmNameKey}`)
    : llmProviderId;
  const latestSession = useMemo(() => latestHistorySession(history), [history]);
  const firstTestKind = useMemo(
    () => resolveFirstTestKind({
      permissions,
      creds,
      credsError,
      historyError,
      latestSession,
      capsule,
    }),
    [capsule, creds, credsError, historyError, latestSession, permissions],
  );
  const firstTestStatus = firstTestCopy(firstTestKind);
  const triggerLabel = prefs ? formatComboLabel(prefs.dictationHotkey) : '';
  const firstTestApp = latestSession?.appName || t('overview.firstTestTargetApp');
  const qaLabel = prefs?.qaHotkey ? formatComboLabel(prefs.qaHotkey) : '';
  // 速查条各键全部映射用户真实配置(可自定义,不写死):
  const adoptLabel = prefs ? formatComboLabel(prefs.acceptSceneSuggestionHotkey) : '';
  const rawLabel = prefs ? formatComboLabel(prefs.rawModeHotkey) : '';
  // 长度档位 7 个绑定:同前缀且尾号 1..7 时聚合为「前缀1–7」,否则显示档位一的绑定。
  const lengthLabel = (() => {
    if (!prefs?.outputLengthLevelHotkeys?.length) return '';
    const labels = prefs.outputLengthLevelHotkeys.map(b => formatComboLabel(b));
    const first = labels[0] ?? '';
    const prefix = first.replace(/1$/, '');
    const uniform = labels.length === 7
      && first.endsWith('1')
      && labels.every((label, i) => label === `${prefix}${i + 1}`);
    return uniform ? `${prefix}1–7` : first;
  })();

  // 分状态首页:曾成功写入过 + 无权限/密钥阻塞 → 极简版(L 稿构图);否则保留完整引导版。
  // 有意不看 capsule 的瞬时态(recording/error),避免听写过程中版式来回跳。
  const hasEverInserted = useMemo(
    () => history.some(s => s.insertStatus === 'inserted' || s.insertStatus === 'pasteSent' || s.insertStatus === 'copiedFallback'),
    [history],
  );
  const blocked =
    (permissions.microphone !== 'loading' && !permissionOk(permissions.microphone)) ||
    (permissions.accessibility !== 'loading' && !permissionOk(permissions.accessibility)) ||
    credsError ||
    (credsLoaded && !creds.asrConfigured);
  const minimalHome = hasEverInserted && !blocked;

  // 引导区块(能力地图/首次测试/三步引导/自检):引导版常驻;极简版折叠进「能力地图与自检」,入口不删。
  const guidanceStack = (
    <>
      <CapabilityMapCard onNavigate={onNavigate} />

      <FirstTestCard
        kind={firstTestKind}
        icon={firstTestStatus.icon}
        tone={firstTestStatus.tone}
        trigger={triggerLabel}
        targetApp={firstTestApp}
        errorMessage={capsule?.state === 'error' ? capsule.message ?? '' : latestSession?.errorCode ?? ''}
        onRefresh={refreshReadiness}
        onOpenHistory={onOpenHistory}
        onOpenSettings={onOpenSettings}
      />

      <TrialGuideCard
        kind={firstTestKind}
        trigger={triggerLabel}
        targetApp={firstTestApp}
        onRefresh={refreshReadiness}
        onOpenHistory={onOpenHistory}
        onOpenSettings={onOpenSettings}
      />

    </>
  );

  // 状态行:ASR / LLM 供应商状态,软纸 pill(承担原 ProviderCard 的信息)
  const statusPills = (
    <>
      <ProviderCard
        kind={t('overview.asrKind')}
        name={asrProviderName}
        subname={asrProviderId}
        status={credsError ? 'error' : creds.asrConfigured ? 'configured' : 'notConfigured'}
      />
      <ProviderCard
        kind={t('overview.llmKind')}
        name={llmProviderName}
        subname={llmProviderId}
        status={credsError ? 'error' : creds.llmConfigured ? 'configured' : 'notConfigured'}
      />
    </>
  );

  if (minimalHome) {
    // 极简首页:hero + 状态 pill + 全宽 TODAY 概览 + Keys 条。详细记录统一留在历史页。
    return (
      <>
        <OverviewHero
          todaySegments={historyError ? null : metrics.segmentsToday}
          lastSession={latestSession}
        />

        <div style={{ display: 'flex', gap: 10, flexWrap: 'wrap', alignItems: 'center', marginBottom: 18 }}>
          {statusPills}
          {permissionOk(permissions.accessibility) && (
            <ProviderCard name={t('overview.a11yName')} status="configured" configuredText={t('overview.a11yGranted')} />
          )}
          <SpeedDoctorBadge
            open={showSpeedDoctor}
            onToggle={() => setShowSpeedDoctor(v => !v)}
            refreshToken={history.length}
          />
          <div style={{ marginLeft: 'auto' }}>
            <Btn size="sm" variant="ghost" onClick={() => setShowToolkit(v => !v)}>
              {showToolkit ? t('overview.toolkitHide') : t('overview.toolkitShow')}
            </Btn>
          </div>
        </div>

        {showSpeedDoctor && (
          <SpeedDoctorPanel
            refreshToken={history.length}
            onOpenProviders={() => onOpenSettings?.('providers')}
            onOpenRecording={() => onOpenSettings?.()}
            style={{ marginBottom: 18 }}
          />
        )}

        {showToolkit && guidanceStack}

        <div
          style={{
            marginBottom: 14,
            padding: '10px 14px',
            borderRadius: 'var(--ol-r-md)',
            background: 'var(--ol-surface-2)',
            border: '0.5px solid var(--ol-line)',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 12,
            flexWrap: 'wrap',
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, minWidth: 0 }}>
            <Pill tone="blue">{t('v2.omniHub.overviewEntryBadge')}</Pill>
            <div style={{ minWidth: 0 }}>
              <div style={{ fontSize: 12.5, fontWeight: 650, color: 'var(--ol-ink)' }}>
                {t('v2.omniHub.overviewEntryTitle')}
              </div>
              <div style={{ fontSize: 11.5, color: 'var(--ol-ink-3)' }}>
                {t('v2.omniHub.overviewEntryDesc')}
              </div>
            </div>
          </div>
          <Btn size="sm" variant="ghost" icon="bolt" onClick={() => onNavigate?.('omniHub')}>
            {t('v2.omniHub.overviewEntryBtn')}
          </Btn>
        </div>

        <div style={{ display: 'flex', flex: 1, minHeight: 0 }}>
          <TodayCard
            metrics={metrics}
            weekly={weekly}
            historyError={historyError}
            totalCount={history.length}
            trigger={triggerLabel}
          />
        </div>

        {/* 快捷键速查条:主听写键来自 prefs(有则真实值),其余为固定组合键展示。 */}
        <CheatBar trigger={triggerLabel} qaLabel={qaLabel} adoptLabel={adoptLabel} rawLabel={rawLabel} lengthLabel={lengthLabel} />
      </>
    );
  }

  return (
    <>
      {/* Soft Current hero:问候(签名 serif)+ slogan + 装饰声纹。数据逻辑不变,只是重排。 */}
      <OverviewHero />

      <div style={{ display: 'flex', gap: 10, flexWrap: 'wrap', alignItems: 'center', marginBottom: 18 }}>
        {statusPills}
        <SpeedDoctorBadge
          open={showSpeedDoctor}
          onToggle={() => setShowSpeedDoctor(v => !v)}
          refreshToken={history.length}
        />
      </div>

      {showSpeedDoctor && (
        <SpeedDoctorPanel
          refreshToken={history.length}
          onOpenProviders={() => onOpenSettings?.('providers')}
          onOpenRecording={() => onOpenSettings?.()}
          style={{ marginBottom: 18 }}
        />
      )}

      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(4, 1fr)', gap: 12, marginBottom: 18 }}>
        <Metric icon="hash" label={t('overview.metricChars')} value={historyError ? '—' : metrics.charsToday.toLocaleString()} trend={historyError ? t('overview.historyLoadError') : t('overview.metricSegments', { count: metrics.segmentsToday })} />
        <Metric
          icon="mic"
          label={t('overview.metricRecordingDuration')}
          value={historyError ? '—' : formatDuration(metrics.totalDurationMs, t)}
          trend={historyError ? t('overview.historyLoadError') : metrics.avgDurationMs ? t('overview.metricAvgRecordingDuration', { duration: formatDuration(metrics.avgDurationMs, t) }) : t('overview.metricNoData')}
        />
        <Metric
          icon="clock"
          label={t('overview.metricAvgLatency')}
          value={historyError ? '—' : metrics.avgLatencyMs == null ? '—' : formatDuration(metrics.avgLatencyMs, t)}
          trend={historyError ? t('overview.historyLoadError') : metrics.latencySampleCount > 0 ? t('overview.metricLatencySamples', { count: metrics.latencySampleCount }) : t('overview.metricLatencyNoData')}
        />
        <Metric icon="bolt" label={t('overview.metricTotal')} value={historyError ? '—' : String(history.length)} trend={historyError ? t('overview.historyLoadError') : t('overview.metricTotalTrend')} accent />
      </div>

      {guidanceStack}

      {/* 详细听写内容统一留在历史页，首页底部只保留全宽周节奏。 */}
      <div style={{ display: 'flex', flex: 1, minHeight: 0 }}>
        <Card padding={18} style={{ display: 'flex', flexDirection: 'column', minHeight: 0 }}>
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: 14 }}>
            <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink-2)' }}>{t('overview.weekTitle')}</span>
            <span style={{ fontSize: 11, color: 'var(--ol-ink-4)' }}>{t('overview.weekUnit')}</span>
          </div>
          {historyError ? (
            <div style={{ height: 100, display: 'flex', alignItems: 'center', justifyContent: 'center', textAlign: 'center', fontSize: 12, color: 'var(--ol-ink-4)' }}>
              {t('overview.historyLoadError')}
            </div>
          ) : (
            <WeekChart data={weekly} />
          )}
          <div style={{ display: 'flex', justifyContent: 'space-between', fontSize: 10, color: 'var(--ol-ink-4)', marginTop: 8 }}>
            {weekDayLabels(t('overview.weekDays', { returnObjects: true }) as string[]).map((d, i) => <span key={i}>{d}</span>)}
          </div>
        </Card>
      </div>

      {/* 快捷键速查条:主听写键来自 prefs(有则真实值),其余为固定组合键展示。 */}
      <CheatBar trigger={triggerLabel} qaLabel={qaLabel} adoptLabel={adoptLabel} rawLabel={rawLabel} lengthLabel={lengthLabel} />
    </>
  );
}

/** 极简首页全宽 TODAY 卡:两项主指标 + 节奏摘要，不展示具体听写内容。 */
function TodayCard({
  metrics,
  weekly,
  historyError,
  totalCount,
  trigger,
}: {
  metrics: { charsToday: number; segmentsToday: number; totalDurationMs: number; avgLatencyMs: number | null };
  weekly: number[];
  historyError: boolean;
  totalCount: number;
  trigger: string;
}) {
  const { t, i18n } = useTranslation();
  const [activeDay, setActiveDay] = useState(6);
  const dayLabels = weekDayLabels(t('overview.weekDays', { returnObjects: true }) as string[]);
  const weeklyTotal = weekly.reduce((sum, value) => sum + value, 0);
  const weeklyAverage = weeklyTotal / Math.max(weekly.length, 1);
  const activeDays = weekly.filter(value => value > 0).length;
  const rows = [
    { cap: t('overview.todayDictation'), value: metrics.segmentsToday, unit: t('overview.todayDictationUnit') },
    { cap: t('overview.todayInserted'), value: metrics.charsToday, unit: t('overview.todayInsertedUnit') },
  ];
  const weeklyStats = [
    { label: t('overview.weekTotal'), value: weeklyTotal.toLocaleString(), unit: t('overview.todayDictationUnit') },
    { label: t('overview.weekAverage'), value: weeklyAverage.toLocaleString(i18n.language, { maximumFractionDigits: 1 }), unit: t('overview.todayDictationUnit') },
    { label: t('overview.weekActiveDays'), value: activeDays.toLocaleString(), unit: t('overview.weekDayUnit') },
  ];
  return (
    <Card padding={24} style={{ display: 'flex', flex: 1, flexDirection: 'column', minHeight: 300 }}>
      <div style={{ fontSize: 11.5, fontWeight: 600, letterSpacing: '.08em', color: 'var(--ol-ink-3)', marginBottom: 10 }}>
        {t('overview.todayTitle')}
      </div>
      <div
        style={{
          display: 'grid',
          gridTemplateColumns: 'minmax(280px, 0.8fr) minmax(380px, 1.2fr)',
          flex: 1,
          minHeight: 0,
          alignItems: 'stretch',
        }}
      >
        <div style={{ display: 'flex', flexDirection: 'column', minWidth: 0, padding: '10px 34px 8px 4px' }}>
          {rows.map(row => (
            <div key={row.cap} style={{ display: 'flex', alignItems: 'baseline', justifyContent: 'space-between', gap: 18, padding: '14px 0', borderBottom: '0.5px solid var(--ol-line-soft)' }}>
              <span style={{ fontSize: 12.5, color: 'var(--ol-ink-3)' }}>{row.cap}</span>
              <span style={{ fontSize: 40, fontWeight: 400, fontFamily: 'var(--ol-font-mono)', fontVariantNumeric: 'tabular-nums', color: 'var(--ol-accent-text)', lineHeight: 1.05, whiteSpace: 'nowrap' }}>
                {historyError ? '—' : row.value.toLocaleString()}
                <small style={{ fontSize: 13, fontWeight: 500, color: 'var(--ol-ink-3)', marginLeft: 5 }}>{row.unit}</small>
              </span>
            </div>
          ))}
          <div style={{ marginTop: 'auto', paddingTop: 18 }}>
            <Waveform bars={28} height={24} heat={0.3} />
            <div style={{ fontSize: 12, color: 'var(--ol-ink-3)', lineHeight: 1.6, marginTop: 9, maxWidth: 420 }}>
              {historyError
                ? t('overview.historyLoadError')
                : metrics.charsToday > 0
                  ? t('overview.todayTip', { chars: metrics.charsToday.toLocaleString(), keystrokes: formatKeystrokes(metrics.charsToday * 30, i18n.language, t) })
                  : t('overview.todayTipEmpty', { trigger })}
            </div>
            {!historyError && (
              <div style={{ fontSize: 10.5, fontFamily: 'var(--ol-font-mono)', color: 'var(--ol-ink-4)', marginTop: 7 }}>
                {t('overview.todayStatsLine', {
                  duration: formatDuration(metrics.totalDurationMs, t),
                  latency: metrics.avgLatencyMs == null ? '—' : formatDuration(metrics.avgLatencyMs, t),
                  total: totalCount,
                })}
              </div>
            )}
          </div>
        </div>
        <div
          onMouseLeave={() => setActiveDay(6)}
          style={{
            display: 'flex',
            flexDirection: 'column',
            minWidth: 0,
            padding: '12px 8px 10px 38px',
            borderLeft: '0.5px solid var(--ol-line-soft)',
          }}
        >
          <div style={{ display: 'flex', alignItems: 'baseline', justifyContent: 'space-between', gap: 16 }}>
            <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink-2)' }}>{t('overview.weekTitle')}</span>
            <span style={{ fontSize: 11, fontFamily: 'var(--ol-font-mono)', color: 'var(--ol-ink-4)', whiteSpace: 'nowrap' }}>
              {dayLabels[activeDay]} · {weekly[activeDay] ?? 0} {t('overview.todayDictationUnit')}
            </span>
          </div>
          {!historyError && (
            <div style={{ display: 'grid', gridTemplateColumns: 'repeat(3, minmax(0, 1fr))', marginTop: 24, paddingBottom: 18, borderBottom: '0.5px solid var(--ol-line-soft)' }}>
              {weeklyStats.map((stat, index) => (
                <div key={stat.label} style={{ minWidth: 0, padding: index === 0 ? '0 18px 0 0' : '0 18px', borderLeft: index === 0 ? 'none' : '0.5px solid var(--ol-line-soft)' }}>
                  <div style={{ fontSize: 10.5, color: 'var(--ol-ink-4)', marginBottom: 8, whiteSpace: 'nowrap' }}>{stat.label}</div>
                  <div style={{ fontFamily: 'var(--ol-font-mono)', fontVariantNumeric: 'tabular-nums', color: 'var(--ol-ink-2)', whiteSpace: 'nowrap' }}>
                    <span style={{ fontSize: 25, lineHeight: 1 }}>{stat.value}</span>
                    <span style={{ fontSize: 10.5, color: 'var(--ol-ink-4)', marginLeft: 5 }}>{stat.unit}</span>
                  </div>
                </div>
              ))}
            </div>
          )}
          {historyError ? (
            <div style={{ flex: 1, display: 'flex', alignItems: 'center', justifyContent: 'center', fontSize: 12, color: 'var(--ol-ink-4)' }}>
              {t('overview.historyLoadError')}
            </div>
          ) : (
            <WeeklyRhythmLine
              data={weekly}
              dayLabels={dayLabels}
              activeDay={activeDay}
              unit={t('overview.todayDictationUnit')}
              onActiveDay={setActiveDay}
            />
          )}
        </div>
      </div>
    </Card>
  );
}

type RhythmPoint = { x: number; y: number };

/** 单线周节奏:无坐标轴和面积填充，只用曲线与活动点表达真实起伏。 */
function WeeklyRhythmLine({
  data,
  dayLabels,
  activeDay,
  unit,
  onActiveDay,
}: {
  data: number[];
  dayLabels: string[];
  activeDay: number;
  unit: string;
  onActiveDay: (index: number) => void;
}) {
  const values = Array.from({ length: 7 }, (_, index) => data[index] ?? 0);
  const maxValue = Math.max(...values);
  const points = values.map((value, index) => ({
    x: 18 + index * (664 / 6),
    y: maxValue === 0 ? 72 : 18 + (1 - value / maxValue) * 104,
  }));
  const path = smoothRhythmPath(points);

  return (
    <div style={{ flex: 1, minHeight: 170, maxHeight: 250, display: 'flex', flexDirection: 'column', paddingTop: 28, marginTop: 'auto' }}>
      <div style={{ position: 'relative', flex: 1, minHeight: 138 }}>
        <svg
          aria-hidden="true"
          viewBox="0 0 700 140"
          preserveAspectRatio="none"
          style={{ position: 'absolute', inset: 0, width: '100%', height: '100%', overflow: 'visible' }}
        >
          <path
            d={path}
            fill="none"
            stroke="var(--ol-accent-text)"
            strokeWidth="1.6"
            strokeLinecap="round"
            strokeLinejoin="round"
            vectorEffect="non-scaling-stroke"
            opacity="0.52"
          />
        </svg>
        {points.map((point, index) => {
          const active = index === activeDay;
          return (
            <span
              key={`point-${index}`}
              aria-hidden="true"
              style={{
                position: 'absolute',
                left: `${(point.x / 700) * 100}%`,
                top: `${(point.y / 140) * 100}%`,
                width: 7,
                height: 7,
                borderRadius: '50%',
                background: 'var(--ol-blue)',
                boxShadow: '0 0 0 5px color-mix(in srgb, var(--ol-blue) 9%, transparent)',
                opacity: active ? 1 : 0,
                transform: `translate(-50%, -50%) scale(${active ? 1 : 0.55})`,
                transition: 'opacity .22s cubic-bezier(.32,.72,0,1), transform .38s cubic-bezier(.32,.72,0,1)',
                pointerEvents: 'none',
              }}
            />
          );
        })}
        <div style={{ position: 'absolute', inset: 0, display: 'grid', gridTemplateColumns: 'repeat(7, minmax(0, 1fr))' }}>
          {values.map((value, index) => (
            <div
              key={`${dayLabels[index]}-${index}`}
              tabIndex={0}
              aria-label={`${dayLabels[index]} ${value} ${unit}`}
              onMouseEnter={() => onActiveDay(index)}
              onFocus={() => onActiveDay(index)}
              onBlur={() => onActiveDay(6)}
              style={{ minWidth: 0, outline: 'none', cursor: 'default' }}
            />
          ))}
        </div>
      </div>
      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(7, minmax(0, 1fr))', marginTop: 9 }}>
        {dayLabels.map((label, index) => (
          <span
            key={`${label}-${index}`}
            style={{
              textAlign: 'center',
              fontSize: 10.5,
              color: index === activeDay ? 'var(--ol-accent-text)' : 'var(--ol-ink-4)',
              fontWeight: index === activeDay ? 600 : 400,
              opacity: index === activeDay ? 1 : 0.72,
              transition: 'opacity .22s cubic-bezier(.32,.72,0,1), color .22s cubic-bezier(.32,.72,0,1)',
            }}
          >
            {label}
          </span>
        ))}
      </div>
    </div>
  );
}

function smoothRhythmPath(points: RhythmPoint[]): string {
  if (points.length === 0) return '';
  return points.slice(1).reduce((path, point, index) => {
    const previous = points[index];
    const middleX = (previous.x + point.x) / 2;
    return `${path} C ${middleX} ${previous.y}, ${middleX} ${point.y}, ${point.x} ${point.y}`;
  }, `M ${points[0].x} ${points[0].y}`);
}

/** 键盘敲击估算的本地化数字:中日文四舍五入到「万」,其余走千分位。 */
function formatKeystrokes(n: number, lang: string, t: ReturnType<typeof useTranslation>['t']): string {
  if ((lang.startsWith('zh') || lang.startsWith('ja')) && n >= 10000) {
    return t('overview.keystrokesWan', { count: Math.round(n / 10000) });
  }
  return Math.round(n).toLocaleString();
}

/** 首页 hero:时段问候(签名 serif italic)+ slogan 行 + 装饰声纹。
    极简版额外传 todaySegments/lastSession:slogan 后接今日一句,声纹下加 LAST SESSION 标注(L 稿)。 */
function OverviewHero({
  todaySegments,
  lastSession,
}: {
  todaySegments?: number | null;
  lastSession?: DictationSession | null;
}) {
  const { t } = useTranslation();
  const hour = new Date().getHours();
  const slot = hour < 5 ? 'evening' : hour < 12 ? 'morning' : hour < 18 ? 'afternoon' : 'evening';
  const slogan = t('overview.sloganLine');
  const sloganEn = 'Language is the world.';
  const daily = typeof todaySegments === 'number' && todaySegments > 0;
  return (
    <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 16, marginBottom: 20 }}>
      <div style={{ minWidth: 0 }}>
        <div
          style={{
            fontFamily: 'var(--ol-font-display)',
            fontStyle: 'italic',
            fontWeight: 400,
            fontSize: 30,
            lineHeight: 1.1,
            letterSpacing: '-0.01em',
            color: 'var(--ol-ink)',
          }}
        >
          {t(`overview.greeting.${slot}`)}
        </div>
        <div style={{ display: 'flex', alignItems: 'center', gap: 10, marginTop: 10, fontSize: 12, color: 'var(--ol-ink-3)', flexWrap: 'wrap' }}>
          <span aria-hidden style={{ width: 18, height: 1.5, borderRadius: 1, background: 'var(--ol-blue)', flexShrink: 0 }} />
          <span style={{ fontWeight: 600, color: 'var(--ol-ink)', letterSpacing: slogan === sloganEn ? undefined : '0.28em' }}>
            {slogan}
          </span>
          {daily ? (
            <span style={{ color: 'var(--ol-ink-4)' }}>{t('overview.heroDaily', { count: todaySegments })}</span>
          ) : (
            slogan !== sloganEn && <span style={{ color: 'var(--ol-ink-4)' }}>{sloganEn}</span>
          )}
        </div>
      </div>
      <div style={{ flexShrink: 0, paddingTop: 4, display: 'flex', flexDirection: 'column', alignItems: 'flex-end', gap: 8 }}>
        <Waveform bars={26} height={40} heat={0.15} />
        {lastSession && (
          <span style={{ fontSize: 9.5, fontFamily: 'var(--ol-font-mono)', letterSpacing: '.14em', color: 'var(--ol-ink-4)', textTransform: 'uppercase' }}>
            {`LAST SESSION · ${formatTime(lastSession.createdAt)}${lastSession.appName ? ` · ${lastSession.appName}` : ''}`}
          </span>
        )}
      </div>
    </div>
  );
}

/** 底部快捷键速查条(KbdCap):主听写键 accent,其余纸帽。
    所有键帽映射用户真实配置渲染(可自定义,禁止写死键位)。 */
function CheatBar({
  trigger,
  qaLabel,
  adoptLabel,
  rawLabel,
  lengthLabel,
}: {
  trigger: string;
  qaLabel?: string;
  adoptLabel?: string;
  rawLabel?: string;
  lengthLabel?: string;
}) {
  const { t } = useTranslation();
  const item: CSSProperties = { display: 'inline-flex', alignItems: 'center', gap: 7, fontSize: 11, color: 'var(--ol-ink-3)' };
  return (
    <div
      style={{
        flexShrink: 0,
        display: 'flex',
        alignItems: 'center',
        gap: 22,
        flexWrap: 'wrap',
        marginTop: 14,
        padding: '10px 16px',
        borderRadius: 'var(--ol-r-md)',
        background: 'var(--ol-surface-2)',
      }}
    >
      <span style={item}>
        <KbdCap keys={[trigger || 'RightOption']} accent size="sm" />
        {t('overview.cheatsheet.dictation')}
      </span>
      {adoptLabel && (
        <span style={item}>
          <KbdCap keys={[adoptLabel]} size="sm" />
          {t('overview.cheatsheet.adopt')}
        </span>
      )}
      {rawLabel && (
        <span style={item}>
          <KbdCap keys={[rawLabel]} size="sm" />
          {t('overview.cheatsheet.raw')}
        </span>
      )}
      {lengthLabel && (
        <span style={item}>
          <KbdCap keys={[lengthLabel]} size="sm" />
          {t('overview.cheatsheet.length')}
        </span>
      )}
      {qaLabel && (
        <span style={item}>
          <KbdCap keys={[qaLabel]} size="sm" />
          {t('overview.cheatsheet.selectionAsk')}
        </span>
      )}
    </div>
  );
}

function CapabilityMapCard({ onNavigate }: { onNavigate?: (tab: OverviewNavTarget) => void }) {
  const { t } = useTranslation();
  return (
    <Card padding={16} style={{ marginBottom: 18 }}>
      <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 12, marginBottom: 12 }}>
        <div style={{ minWidth: 0 }}>
          <div style={{ fontSize: 13.5, fontWeight: 700, color: 'var(--ol-ink)', marginBottom: 4 }}>
            {t('overview.capabilityMap.title')}
          </div>
          <div style={{ fontSize: 12.5, color: 'var(--ol-ink-3)', lineHeight: 1.55, maxWidth: 720 }}>
            {t('overview.capabilityMap.desc')}
          </div>
        </div>
      </div>
      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(132px, 1fr))', gap: 8 }}>
        {CAPABILITY_MAP_ITEMS.map(item => (
          <button
            key={item.id}
            type="button"
            onClick={() => onNavigate?.(item.tab)}
            style={{
              minWidth: 0,
              minHeight: 92,
              border: '0.5px solid var(--ol-line)',
              borderRadius: 'var(--ol-r-md)',
              background: 'var(--ol-surface-2)',
              padding: '10px 11px',
              display: 'flex',
              flexDirection: 'column',
              alignItems: 'flex-start',
              gap: 7,
              textAlign: 'left',
              fontFamily: 'inherit',
              color: 'inherit',
              cursor: onNavigate ? 'pointer' : 'default',
            }}
          >
            <span
              style={{
                width: 25,
                height: 25,
                borderRadius: 'var(--ol-r-md)',
                background: item.id === 'professional' ? 'var(--ol-blue-soft)' : 'var(--ol-line-soft)',
                color: item.id === 'professional' ? 'var(--ol-blue)' : 'var(--ol-ink-3)',
                display: 'inline-flex',
                alignItems: 'center',
                justifyContent: 'center',
                flexShrink: 0,
              }}
            >
              <Icon name={item.icon} size={14} />
            </span>
            <span style={{ fontSize: 12.5, fontWeight: 700, color: 'var(--ol-ink)', lineHeight: 1.25 }}>
              {t(`overview.capabilityMap.items.${item.id}.title`)}
            </span>
            <span style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.45 }}>
              {t(`overview.capabilityMap.items.${item.id}.desc`)}
            </span>
          </button>
        ))}
      </div>
    </Card>
  );
}

function permissionOk(status: PermissionProbeStatus): boolean {
  return status === 'granted' || status === 'notApplicable';
}

function latestHistorySession(history: DictationSession[]): DictationSession | null {
  return history.reduce<DictationSession | null>((latest, session) => {
    if (!latest) return session;
    return new Date(session.createdAt).getTime() > new Date(latest.createdAt).getTime() ? session : latest;
  }, null);
}

function resolveFirstTestKind({
  permissions,
  creds,
  credsError,
  historyError,
  latestSession,
  capsule,
}: {
  permissions: { accessibility: PermissionProbeStatus; microphone: PermissionProbeStatus };
  creds: CredentialsStatus;
  credsError: boolean;
  historyError: boolean;
  latestSession: DictationSession | null;
  capsule: CapsulePayload | null;
}): FirstTestKind {
  if (capsule && (capsule.state === 'recording' || capsule.state === 'transcribing' || capsule.state === 'polishing')) {
    return 'testRunning';
  }
  if (capsule?.state === 'error') {
    return 'testFailed';
  }
  if (permissions.microphone === 'loading' || permissions.accessibility === 'loading') {
    return 'checking';
  }
  if (!permissionOk(permissions.microphone)) {
    return 'needsMicrophone';
  }
  if (!permissionOk(permissions.accessibility)) {
    return 'needsAccessibility';
  }
  if (credsError || !creds.asrConfigured) {
    return 'needsAsrKey';
  }
  if (historyError) {
    return 'testFailed';
  }
  if (capsule?.state === 'done') {
    return latestSession?.insertStatus === 'copiedFallback' ? 'testCopied' : 'testInserted';
  }
  if (latestSession?.insertStatus === 'failed') {
    return 'testFailed';
  }
  if (latestSession?.insertStatus === 'copiedFallback') {
    return 'testCopied';
  }
  if (latestSession?.insertStatus === 'inserted' || latestSession?.insertStatus === 'pasteSent') {
    return 'testInserted';
  }
  if (!creds.llmConfigured) {
    return 'needsLlmKey';
  }
  return 'ready';
}

function firstTestCopy(kind: FirstTestKind): { icon: string; tone: 'default' | 'blue' | 'ok' | 'outline' | 'dark' } {
  switch (kind) {
    case 'ready':
      return { icon: 'mic', tone: 'blue' };
    case 'testInserted':
      return { icon: 'check', tone: 'ok' };
    case 'testCopied':
      return { icon: 'copy', tone: 'blue' };
    case 'testRunning':
      return { icon: 'mic', tone: 'blue' };
    case 'checking':
      return { icon: 'refresh', tone: 'default' };
    default:
      return { icon: 'info', tone: 'outline' };
  }
}

function FirstTestCard({
  kind,
  icon,
  tone,
  trigger,
  targetApp,
  errorMessage,
  onRefresh,
  onOpenHistory,
  onOpenSettings,
}: {
  kind: FirstTestKind;
  icon: string;
  tone: 'default' | 'blue' | 'ok' | 'outline' | 'dark';
  trigger: string;
  targetApp: string;
  errorMessage: string;
  onRefresh: () => void;
  onOpenHistory?: () => void;
  onOpenSettings?: (section?: 'permissions' | 'providers') => void;
}) {
  const { t } = useTranslation();
  const action = firstTestAction(kind, onRefresh, onOpenHistory, onOpenSettings);
  return (
    <Card
      padding={20}
      glassy
      style={{
        display: 'grid',
        gridTemplateColumns: 'minmax(0, 1fr) auto',
        gap: 16,
        alignItems: 'center',
        marginBottom: 18,
        minHeight: 96,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 14, minWidth: 0 }}>
        <div
          style={{
            width: 46,
            height: 46,
            borderRadius: 'var(--ol-r-lg)',
            background: tone === 'ok' ? 'var(--ol-ok-soft)' : 'var(--ol-blue-soft)',
            color: tone === 'ok' ? 'var(--ol-ok)' : 'var(--ol-blue)',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            flexShrink: 0,
          }}
        >
          <Icon name={icon} size={21} />
        </div>
        <div style={{ minWidth: 0 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 5, flexWrap: 'wrap' }}>
            <span style={{ fontSize: 16, fontWeight: 700, color: 'var(--ol-ink)' }}>
              {t(`overview.firstTest.${kind}.title`)}
            </span>
            <Pill tone={tone} size="sm">{t('overview.firstTest.badge')}</Pill>
          </div>
          <div style={{ fontSize: 13, color: 'var(--ol-ink-3)', lineHeight: 1.55, maxWidth: 620 }}>
            {t(`overview.firstTest.${kind}.desc`, { trigger, app: targetApp, error: errorMessage || t('overview.firstTest.unknownError') })}
          </div>
          {trigger && (
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginTop: 10, flexWrap: 'wrap' }}>
              <span style={{ fontSize: 11.5, color: 'var(--ol-ink-4)' }}>{t('shell.shortcutLabel')}</span>
              {/* 主听写键 = 全应用唯一 accent 键帽(视觉契约) */}
              <KbdCap keys={[trigger]} accent />
            </div>
          )}
        </div>
      </div>
      {action && (
        <Btn size="md" variant={action.variant} icon={action.icon} onClick={action.onClick}>
          {t(action.labelKey)}
        </Btn>
      )}
    </Card>
  );
}

function firstTestAction(
  kind: FirstTestKind,
  onRefresh: () => void,
  onOpenHistory?: () => void,
  onOpenSettings?: (section?: 'permissions' | 'providers') => void,
): { labelKey: string; icon: string; variant: 'primary' | 'blue' | 'ghost' | 'soft'; onClick: () => void } | null {
  if (kind === 'needsMicrophone' || kind === 'needsAccessibility') {
    return { labelKey: 'overview.firstTest.openPermissions', icon: 'settings', variant: 'blue', onClick: () => onOpenSettings?.('permissions') };
  }
  if (kind === 'needsAsrKey' || kind === 'needsLlmKey') {
    return { labelKey: 'overview.firstTest.openProviders', icon: 'settings', variant: 'blue', onClick: () => onOpenSettings?.('providers') };
  }
  if (kind === 'testInserted' || kind === 'testCopied' || kind === 'testFailed') {
    return { labelKey: 'overview.firstTest.openHistory', icon: 'history', variant: 'ghost', onClick: onOpenHistory ?? onRefresh };
  }
  return { labelKey: 'overview.firstTest.refresh', icon: 'refresh', variant: 'ghost', onClick: onRefresh };
}

type TrialGuideStepStatus = 'done' | 'active' | 'blocked' | 'idle' | 'warning';

function TrialGuideCard({
  kind,
  trigger,
  targetApp,
  onRefresh,
  onOpenHistory,
  onOpenSettings,
}: {
  kind: FirstTestKind;
  trigger: string;
  targetApp: string;
  onRefresh: () => void;
  onOpenHistory?: () => void;
  onOpenSettings?: (section?: 'permissions' | 'providers') => void;
}) {
  const { t } = useTranslation();
  const steps = trialGuideSteps(kind);
  const action = trialGuideAction(kind, onRefresh, onOpenHistory, onOpenSettings);
  return (
    <Card padding={16} style={{ marginBottom: 18 }}>
      <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 12, marginBottom: 12 }}>
        <div style={{ minWidth: 0 }}>
          <div style={{ fontSize: 13.5, fontWeight: 700, color: 'var(--ol-ink)', marginBottom: 4 }}>
            {t('overview.trialGuide.title')}
          </div>
          <div style={{ fontSize: 12.5, color: 'var(--ol-ink-3)', lineHeight: 1.55, maxWidth: 720 }}>
            {t('overview.trialGuide.desc', { trigger: trigger || t('hotkey.fallback') })}
          </div>
        </div>
        {action && (
          <Btn size="sm" variant={action.variant} icon={action.icon} onClick={action.onClick}>
            {t(action.labelKey)}
          </Btn>
        )}
      </div>
      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(3, minmax(0, 1fr))', gap: 8 }}>
        {steps.map((step, index) => (
          <TrialGuideStep
            key={step.id}
            index={index + 1}
            status={step.status}
            title={t(`overview.trialGuide.steps.${step.id}.title`)}
            desc={t(`overview.trialGuide.steps.${step.id}.desc`, { trigger, app: targetApp })}
          />
        ))}
      </div>
    </Card>
  );
}

function trialGuideSteps(kind: FirstTestKind): Array<{ id: 'prepare' | 'speak' | 'result'; status: TrialGuideStepStatus }> {
  const blocked = kind === 'needsMicrophone' || kind === 'needsAccessibility' || kind === 'needsAsrKey';
  const canSpeak = !blocked && kind !== 'checking';
  return [
    { id: 'prepare', status: blocked ? 'blocked' : kind === 'checking' ? 'active' : kind === 'needsLlmKey' ? 'warning' : 'done' },
    { id: 'speak', status: kind === 'testRunning' ? 'active' : kind === 'testInserted' || kind === 'testCopied' || kind === 'testFailed' ? 'done' : canSpeak ? 'idle' : 'blocked' },
    { id: 'result', status: kind === 'testInserted' || kind === 'testCopied' ? 'done' : kind === 'testFailed' ? 'blocked' : 'idle' },
  ];
}

function trialGuideAction(
  kind: FirstTestKind,
  onRefresh: () => void,
  onOpenHistory?: () => void,
  onOpenSettings?: (section?: 'permissions' | 'providers') => void,
): { labelKey: string; icon: string; variant: 'primary' | 'blue' | 'ghost' | 'soft'; onClick: () => void } | null {
  if (kind === 'needsMicrophone' || kind === 'needsAccessibility') {
    return { labelKey: 'overview.firstTest.openPermissions', icon: 'settings', variant: 'blue', onClick: () => onOpenSettings?.('permissions') };
  }
  if (kind === 'needsAsrKey') {
    return { labelKey: 'overview.firstTest.openProviders', icon: 'settings', variant: 'blue', onClick: () => onOpenSettings?.('providers') };
  }
  if (kind === 'testInserted' || kind === 'testCopied' || kind === 'testFailed') {
    return { labelKey: 'overview.firstTest.openHistory', icon: 'history', variant: 'ghost', onClick: onOpenHistory ?? onRefresh };
  }
  return { labelKey: 'overview.firstTest.refresh', icon: 'refresh', variant: 'ghost', onClick: onRefresh };
}

function TrialGuideStep({
  index,
  status,
  title,
  desc,
}: {
  index: number;
  status: TrialGuideStepStatus;
  title: string;
  desc: string;
}) {
  const { t } = useTranslation();
  const tone = trialGuideTone(status);
  return (
    <div
      style={{
        border: `0.5px solid ${tone.border}`,
        borderRadius: 'var(--ol-r-md)',
        background: tone.bg,
        padding: '10px 11px',
        minWidth: 0,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 7, marginBottom: 6 }}>
        <span
          style={{
            width: 22,
            height: 22,
            borderRadius: 999,
            background: tone.dotBg,
            color: tone.color,
            display: 'inline-flex',
            alignItems: 'center',
            justifyContent: 'center',
            fontSize: 11,
            fontWeight: 700,
            flexShrink: 0,
          }}
        >
          {status === 'done' ? <Icon name="check" size={12} /> : index}
        </span>
        <span style={{ fontSize: 12.5, fontWeight: 700, color: 'var(--ol-ink)', minWidth: 0 }}>{title}</span>
        <span style={{ marginLeft: 'auto', fontSize: 10.5, color: tone.color, fontWeight: 700 }}>
          {t(`overview.trialGuide.status.${status}`)}
        </span>
      </div>
      <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.45 }}>
        {desc}
      </div>
    </div>
  );
}

function trialGuideTone(status: TrialGuideStepStatus): { color: string; bg: string; dotBg: string; border: string } {
  // 状态浅底统一走 *-soft token(双主题化);彩色描边无对应 token,保留原 rgba(见任务报告"未映射清单")。
  if (status === 'done') return { color: 'var(--ol-ok)', bg: 'var(--ol-ok-soft)', dotBg: 'var(--ol-ok-soft)', border: 'rgba(16,185,129,0.22)' };
  if (status === 'active') return { color: 'var(--ol-accent-text)', bg: 'var(--ol-blue-soft)', dotBg: 'var(--ol-blue-soft)', border: 'var(--ol-blue-ring)' };
  if (status === 'blocked') return { color: 'var(--ol-err)', bg: 'rgba(239,68,68,0.06)', dotBg: 'rgba(239,68,68,0.10)', border: 'rgba(239,68,68,0.24)' };
  if (status === 'warning') return { color: 'var(--ol-warn)', bg: 'var(--ol-warn-soft)', dotBg: 'var(--ol-warn-soft)', border: 'rgba(245,158,11,0.24)' };
  return { color: 'var(--ol-ink-4)', bg: 'var(--ol-surface-2)', dotBg: 'var(--ol-line-soft)', border: 'var(--ol-line)' };
}

interface ProviderCardProps {
  kind?: string;
  name: string;
  subname?: string;
  status: 'configured' | 'notConfigured' | 'error';
  /** 覆盖「已配置」文案(如辅助功能 pill 的「已授权」) */
  configuredText?: string;
}

// L 稿状态行:软纸 pill(surface-2 底、无线),信息与原 ProviderCard 等价——
// 供应商类别 / 名称 / provider id(mono)/ 配置状态。
function ProviderCard({ kind, name, subname, status, configuredText }: ProviderCardProps) {
  const { t } = useTranslation();
  const dotColor = status === 'configured' ? 'var(--ol-ok)' : status === 'error' ? 'var(--ol-err)' : 'var(--ol-ink-5)';
  return (
    <div
      style={{
        display: 'flex',
        alignItems: 'center',
        gap: 8,
        minWidth: 0,
        padding: '8px 14px',
        borderRadius: 'var(--ol-r-md)',
        background: 'var(--ol-surface-2)',
        fontSize: 11.5,
        color: 'var(--ol-ink-2)',
      }}
    >
      <span aria-hidden style={{ width: 6, height: 6, borderRadius: 999, background: dotColor, flexShrink: 0 }} />
      {kind && <span style={{ color: 'var(--ol-ink-4)', letterSpacing: '.04em' }}>{kind}</span>}
      <span style={{ color: 'var(--ol-ink)', fontWeight: 600, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{name}</span>
      {subname && <span style={{ fontFamily: 'var(--ol-font-mono)', fontSize: 10.5, color: 'var(--ol-ink-4)' }}>{subname}</span>}
      <span style={{ fontSize: 11, color: status === 'configured' ? 'var(--ol-ok)' : status === 'error' ? 'var(--ol-err)' : 'var(--ol-ink-4)' }}>
        {status === 'configured'
          ? configuredText ?? t('overview.statusConfigured')
          : status === 'error'
            ? t('overview.statusUnknown')
            : t('overview.statusNotConfigured')}
      </span>
    </div>
  );
}

interface MetricProps {
  icon: string;
  label: string;
  value: string;
  trend: string;
  accent?: boolean;
}

function Metric({ icon, label, value, trend, accent }: MetricProps) {
  return (
    <Card padding={16}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 6, marginBottom: 8, color: 'var(--ol-ink-3)' }}>
        <Icon name={icon} size={13} />
        <span style={{ fontSize: 11.5 }}>{label}</span>
      </div>
      {/* 大号轻字重统计数字:mono + tabular-nums,accent 文字走 --ol-accent-text 保 AA */}
      <div style={{ fontSize: 28, fontWeight: 400, fontFamily: 'var(--ol-font-mono)', fontVariantNumeric: 'tabular-nums', letterSpacing: '-0.02em', color: accent ? 'var(--ol-accent-text)' : 'var(--ol-ink)', lineHeight: 1.1 }}>{value}</div>
      <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 6 }}>{trend || ' '}</div>
    </Card>
  );
}

function WeekChart({ data }: { data: number[] }) {
  const max = Math.max(...data, 1);
  return (
    <div style={{ display: 'flex', alignItems: 'flex-end', gap: 8, height: 100 }}>
      {data.map((v, i) => {
        const isToday = i === 6;
        return (
          <div key={i} style={{ flex: 1, display: 'flex', flexDirection: 'column', alignItems: 'center', gap: 4 }}>
            <div style={{ fontSize: 9.5, fontFamily: 'var(--ol-font-mono)', fontVariantNumeric: 'tabular-nums', color: isToday ? 'var(--ol-accent-text)' : 'var(--ol-ink-4)', fontWeight: isToday ? 600 : 400 }}>{v}</div>
            <div
              style={{
                width: '100%',
                height: `${(v / max) * 80}px`,
                minHeight: 2,
                borderRadius: 4,
                background: isToday ? 'var(--ol-blue)' : 'var(--ol-ink)',
                opacity: v === 0 ? 0.15 : isToday ? 1 : 0.85,
                transition: 'height 0.18s var(--ol-motion-soft), opacity 0.18s var(--ol-motion-soft)',
              }}
            />
          </div>
        );
      })}
    </div>
  );
}

function formatTime(iso: string): string {
  const d = new Date(iso);
  if (isNaN(d.getTime())) return iso;
  const now = new Date();
  const sameDay = d.toDateString() === now.toDateString();
  const pad = (n: number) => String(n).padStart(2, '0');
  if (sameDay) return `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  return `${d.getMonth() + 1}/${d.getDate()}`;
}

function formatDuration(ms: number, t: ReturnType<typeof useTranslation>['t']): string {
  if (ms <= 0) return '—';
  const sec = ms / 1000;
  if (sec < 60) return t('common.durationSeconds', { value: sec.toFixed(1) });
  return `${Math.floor(sec / 60)}:${String(Math.floor(sec % 60)).padStart(2, '0')}`;
}

function weekDayLabels(names: string[]): string[] {
  const today = new Date().getDay();
  const out: string[] = [];
  for (let i = 6; i >= 0; i--) {
    out.push(names[(today - i + 7) % 7]);
  }
  return out;
}
