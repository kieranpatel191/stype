import { useCallback, useEffect, useState, type CSSProperties } from 'react';
import { useTranslation } from 'react-i18next';
import { getSpeedDoctorSnapshot, runSpeedDoctorProbe } from '../lib/ipc';
import type {
  EndpointRouteRace,
  SpeedDoctorReport,
  SpeedHealthGrade,
  SpeedRemedyAction,
} from '../lib/types';
import { Btn, Card, Pill } from '../pages/_atoms';
import { useHotkeySettings } from '../state/HotkeySettingsContext';
import { Icon } from './Icon';

interface SpeedDoctorBadgeProps {
  open: boolean;
  onToggle: () => void;
  refreshToken?: number;
}

export function SpeedDoctorBadge({ open, onToggle, refreshToken = 0 }: SpeedDoctorBadgeProps) {
  const { t } = useTranslation();
  const [snapshot, setSnapshot] = useState<SpeedDoctorReport | null>(null);

  useEffect(() => {
    let cancelled = false;
    getSpeedDoctorSnapshot()
      .then(report => {
        if (!cancelled) setSnapshot(report);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [refreshToken]);

  const hasAlert = Boolean(
    snapshot &&
      (snapshot.proxyEnv.fakeIpHijacked ||
        snapshot.grade === 'slow' ||
        snapshot.grade === 'bottleneck'),
  );
  const dotColor = !snapshot
    ? 'var(--ol-ink-5)'
    : hasAlert
      ? 'var(--ol-warn)'
      : 'var(--ol-ok)';

  const metricLabel = !snapshot
    ? t('speedDoctor.badgeReady')
    : hasAlert
      ? t('speedDoctor.badgeAlert')
      : snapshot.estimatedEndToEndMs != null
        ? snapshot.estimatedEndToEndMs <= 800
          ? t('speedDoctor.badgeFast', { ms: snapshot.estimatedEndToEndMs })
          : t('speedDoctor.badgeNormal', { ms: snapshot.estimatedEndToEndMs })
        : t('speedDoctor.badgeReady');

  return (
    <button
      type="button"
      onClick={onToggle}
      aria-expanded={open}
      className="ol-ring"
      style={{
        display: 'inline-flex',
        alignItems: 'center',
        gap: 6,
        padding: open ? '2px 8px' : '2px 4px',
        borderRadius: 6,
        border: open ? '0.5px solid var(--ol-blue)' : '0.5px solid transparent',
        background: open ? 'var(--ol-blue-soft)' : 'transparent',
        fontFamily: 'inherit',
        fontSize: 11.5,
        color: open ? 'var(--ol-accent-text)' : 'var(--ol-ink-3)',
        cursor: 'pointer',
        transition:
          'background 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick), border-color 0.16s var(--ol-motion-quick)',
      }}
    >
      <span
        aria-hidden
        style={{
          width: 5,
          height: 5,
          borderRadius: 999,
          background: dotColor,
          flexShrink: 0,
        }}
      />
      <span style={{ fontWeight: 400, color: open ? 'var(--ol-accent-text)' : 'var(--ol-ink-3)' }}>
        {t('speedDoctor.badgeTitle')}
      </span>
      <span
        style={{
          fontVariantNumeric: 'tabular-nums',
          fontSize: 11.5,
          fontWeight: 450,
          color: hasAlert ? 'var(--ol-warn)' : open ? 'var(--ol-accent-text)' : 'var(--ol-ink)',
        }}
      >
        {metricLabel}
      </span>
      <Icon
        name="chevDown"
        size={12}
        style={{
          color: 'var(--ol-ink-4)',
          transform: open ? 'rotate(180deg)' : 'rotate(0deg)',
          transition: 'transform 0.18s var(--ol-motion-quick)',
        }}
      />
    </button>
  );
}

interface SpeedDoctorPanelProps {
  onOpenProviders?: () => void;
  onOpenRecording?: () => void;
  refreshToken?: number;
  style?: CSSProperties;
}

export function SpeedDoctorPanel({
  onOpenProviders,
  onOpenRecording,
  refreshToken = 0,
  style,
}: SpeedDoctorPanelProps) {
  const { t } = useTranslation();
  const { prefs, updatePrefs } = useHotkeySettings();
  const [report, setReport] = useState<SpeedDoctorReport | null>(null);
  const [probing, setProbing] = useState(false);
  const [toast, setToast] = useState<string | null>(null);

  const showToast = useCallback((message: string) => {
    setToast(message);
    window.setTimeout(() => {
      setToast(prev => (prev === message ? null : prev));
    }, 2600);
  }, []);

  useEffect(() => {
    let cancelled = false;
    getSpeedDoctorSnapshot()
      .then(next => {
        if (!cancelled) setReport(next);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [refreshToken]);

  const handleRunProbe = useCallback(async () => {
    setProbing(true);
    try {
      const live = await runSpeedDoctorProbe();
      setReport(live);
    } finally {
      setProbing(false);
    }
  }, []);

  const handleRemedy = useCallback(
    async (remedy: SpeedRemedyAction) => {
      if (remedy.kind === 'disableLlmThinking') {
        if (prefs) {
          await updatePrefs({ ...prefs, llmThinkingEnabled: false });
          showToast(t('speedDoctor.remedyThinkingDisabledToast'));
          const refreshed = await getSpeedDoctorSnapshot();
          setReport(refreshed);
        }
        return;
      }
      if (remedy.kind === 'copyClashDirectRules' && remedy.payload) {
        try {
          await navigator.clipboard?.writeText(remedy.payload);
          showToast(t('speedDoctor.remedyCopiedRulesToast'));
        } catch {
          // ignore clipboard permission errors
        }
        return;
      }
      if (remedy.kind === 'enableShortUtteranceBypass') {
        if (prefs) {
          await updatePrefs({ ...prefs, shortUtteranceBypass: true });
          showToast(t('speedDoctor.remedyShortBypassToast'));
          const refreshed = await getSpeedDoctorSnapshot();
          setReport(refreshed);
        }
        return;
      }
      if (remedy.kind === 'openProviderSettings') {
        onOpenProviders?.();
        return;
      }
      if (remedy.kind === 'switchToBuiltInMicrophone') {
        onOpenRecording?.();
      }
    },
    [onOpenProviders, onOpenRecording, prefs, showToast, t, updatePrefs],
  );

  if (!report) {
    return null;
  }

  const gradeTone = resolveGradeTone(report.grade);
  const verdictText = buildHumanVerdict(report, t);
  const wf = report.waterfall;
  const totalWaterfallBase = Math.max(
    1,
    (wf.avgMicReadyMs ?? 0) +
      (wf.avgAsrFinalMs ?? 0) +
      (wf.avgLlmDoneMs ?? 0) +
      (wf.avgInsertMs ?? 0),
  );

  return (
    <Card padding={20} style={{ display: 'flex', flexDirection: 'column', gap: 16, ...style }}>
      {/* Top header + primary probe CTA */}
      <div
        style={{
          display: 'flex',
          alignItems: 'flex-start',
          justifyContent: 'space-between',
          gap: 16,
          flexWrap: 'wrap',
        }}
      >
        <div style={{ minWidth: 0, flex: 1 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
            <span style={{ fontSize: 14, fontWeight: 600, color: 'var(--ol-ink)' }}>
              {t('speedDoctor.title')}
            </span>
            <Pill size="sm" tone={gradeTone}>
              {t(gradeLabelKey(report.grade))}
            </Pill>
            {report.potentialSavingsMs != null && report.potentialSavingsMs > 0 && (
              <Pill size="sm" tone="blue">
                {t('speedDoctor.potentialSavings', { ms: report.potentialSavingsMs })}
              </Pill>
            )}
          </div>
          <div style={{ fontSize: 12, color: 'var(--ol-ink-4)', marginTop: 4, lineHeight: 1.5 }}>
            {t('speedDoctor.subtitle')}
          </div>
        </div>

        <Btn
          variant="blue"
          size="sm"
          icon={probing ? 'refresh' : 'bolt'}
          disabled={probing}
          onClick={() => void handleRunProbe()}
        >
          {probing ? t('speedDoctor.probing') : t('speedDoctor.runProbe')}
        </Btn>
      </div>

      {/* Human-friendly diagnosis banner + median KPI + 1-click self-healing */}
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: 18,
          flexWrap: 'wrap',
          padding: '14px 16px',
          borderRadius: 'var(--ol-r-md)',
          background:
            report.grade === 'slow' || report.grade === 'bottleneck'
              ? 'var(--ol-warn-soft)'
              : 'var(--ol-surface-2)',
        }}
      >
        <div style={{ minWidth: 220, flex: 1 }}>
          <div style={{ fontSize: 12.5, color: 'var(--ol-ink)', lineHeight: 1.6 }}>
            {verdictText}
          </div>
          {report.remedies.length > 0 && (
            <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', marginTop: 10 }}>
              {report.remedies.map((remedy, idx) => (
                <Btn
                  key={`${remedy.kind}-${idx}`}
                  size="sm"
                  variant={idx === 0 ? 'primary' : 'ghost'}
                  icon={remedyIcon(remedy.kind)}
                  onClick={() => void handleRemedy(remedy)}
                >
                  {t(remedyLabelKey(remedy.kind))}
                </Btn>
              ))}
            </div>
          )}
          {toast && (
            <div
              role="status"
              style={{
                marginTop: 8,
                fontSize: 11.5,
                fontWeight: 500,
                color: 'var(--ol-ok)',
              }}
            >
              {toast}
            </div>
          )}
        </div>

        {report.estimatedEndToEndMs != null && (
          <div style={{ textAlign: 'right', flexShrink: 0 }}>
            <div style={{ fontSize: 11, color: 'var(--ol-ink-4)' }}>
              {t('speedDoctor.medianLabel')}
            </div>
            <div
              style={{
                fontFamily: 'var(--ol-font-mono)',
                fontVariantNumeric: 'tabular-nums',
                fontSize: 26,
                fontWeight: 600,
                letterSpacing: '-0.02em',
                color:
                  report.grade === 'excellent'
                    ? 'var(--ol-ok)'
                    : report.grade === 'good'
                      ? 'var(--ol-ink)'
                      : 'var(--ol-warn)',
                lineHeight: 1.15,
                marginTop: 2,
              }}
            >
              {report.estimatedEndToEndMs}
              <span style={{ fontSize: 12.5, fontWeight: 500, marginLeft: 3 }}>ms</span>
            </div>
            {wf.p90TotalMs != null && (
              <div
                style={{
                  fontFamily: 'var(--ol-font-mono)',
                  fontVariantNumeric: 'tabular-nums',
                  fontSize: 11,
                  color: 'var(--ol-ink-4)',
                  marginTop: 2,
                }}
              >
                {t('speedDoctor.p90Label', { ms: wf.p90TotalMs })}
              </div>
            )}
          </div>
        )}
      </div>

      {/* 4-stage real dictation latency waterfall */}
      <div>
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 8,
            marginBottom: 8,
            flexWrap: 'wrap',
          }}
        >
          <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink-2)' }}>
            {wf.sampleCount > 0
              ? t('speedDoctor.waterfallTitle', { count: wf.sampleCount })
              : t('speedDoctor.waterfallTitle', { count: 0 })}
          </span>
          <div style={{ display: 'flex', gap: 10, alignItems: 'center', fontSize: 11, color: 'var(--ol-ink-3)' }}>
            {wf.fastBypassCount > 0 && (
              <span style={{ fontFamily: 'var(--ol-font-mono)', fontVariantNumeric: 'tabular-nums', color: 'var(--ol-ok)' }}>
                {t('speedDoctor.fastBypassStat', { count: wf.fastBypassCount })}
              </span>
            )}
            {report.llmProbe.cachedPromptTokens != null && report.llmProbe.cachedPromptTokens > 0 && (
              <span style={{ fontFamily: 'var(--ol-font-mono)', fontVariantNumeric: 'tabular-nums', color: 'var(--ol-accent-text)' }}>
                {t('speedDoctor.cachedTokensStat', { tokens: report.llmProbe.cachedPromptTokens })}
              </span>
            )}
          </div>
        </div>

        {wf.sampleCount === 0 ? (
          <div
            style={{
              padding: '10px 12px',
              borderRadius: 'var(--ol-r-md)',
              background: 'var(--ol-surface-2)',
              fontSize: 12,
              color: 'var(--ol-ink-4)',
            }}
          >
            {t('speedDoctor.waterfallEmpty')}
          </div>
        ) : (
          <>
            <div
              style={{
                display: 'flex',
                height: 10,
                borderRadius: 999,
                overflow: 'hidden',
                background: 'var(--ol-surface-2)',
                gap: 2,
              }}
            >
              <WaterfallSegment
                ms={wf.avgMicReadyMs ?? 0}
                total={totalWaterfallBase}
                color="var(--ol-ink-4)"
              />
              <WaterfallSegment
                ms={wf.avgAsrFinalMs ?? 0}
                total={totalWaterfallBase}
                color="var(--ol-ok)"
              />
              <WaterfallSegment
                ms={wf.avgLlmDoneMs ?? 0}
                total={totalWaterfallBase}
                color="var(--ol-blue)"
              />
              <WaterfallSegment
                ms={wf.avgInsertMs ?? 0}
                total={totalWaterfallBase}
                color="var(--ol-ink-2)"
              />
            </div>

            <div
              style={{
                display: 'grid',
                gridTemplateColumns: 'repeat(4, minmax(0, 1fr))',
                gap: 10,
                marginTop: 10,
              }}
            >
              <StageLegend dot="var(--ol-ink-4)" label={t('speedDoctor.stageMic')} ms={wf.avgMicReadyMs} />
              <StageLegend dot="var(--ol-ok)" label={t('speedDoctor.stageAsr')} ms={wf.avgAsrFinalMs} />
              <StageLegend dot="var(--ol-blue)" label={t('speedDoctor.stageLlm')} ms={wf.avgLlmDoneMs} />
              <StageLegend dot="var(--ol-ink-2)" label={t('speedDoctor.stageInsert')} ms={wf.avgInsertMs} />
            </div>
          </>
        )}
      </div>

      {/* Direct vs System-Proxy A/B Route Race Cards */}
      <div
        style={{
          display: 'grid',
          gridTemplateColumns: 'repeat(auto-fit, minmax(260px, 1fr))',
          gap: 12,
        }}
      >
        <RouteRaceCard
          title={t('speedDoctor.asrRouteTitle')}
          race={report.asrRace}
          fakeIpHijacked={report.proxyEnv.fakeIpHijacked}
          loopbackAccel={false}
        />
        <RouteRaceCard
          title={t('speedDoctor.llmRouteTitle')}
          race={report.llmRace}
          fakeIpHijacked={report.proxyEnv.fakeIpHijacked}
          loopbackAccel={report.proxyEnv.loopbackAcceleratorActive}
          llmProbe={report.llmProbe}
        />
      </div>
    </Card>
  );
}

function WaterfallSegment({ ms, total, color }: { ms: number; total: number; color: string }) {
  if (ms <= 0) return null;
  const pct = Math.max(4, (ms / total) * 100);
  return (
    <div
      style={{
        width: `${pct}%`,
        background: color,
        borderRadius: 999,
        transition: 'width 0.28s var(--ol-motion-soft)',
      }}
    />
  );
}

function StageLegend({ dot, label, ms }: { dot: string; label: string; ms: number | null }) {
  return (
    <div style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0 }}>
      <span
        aria-hidden
        style={{ width: 7, height: 7, borderRadius: 999, background: dot, flexShrink: 0 }}
      />
      <span
        style={{
          fontSize: 11.5,
          color: 'var(--ol-ink-3)',
          overflow: 'hidden',
          textOverflow: 'ellipsis',
          whiteSpace: 'nowrap',
        }}
      >
        {label}
      </span>
      <span
        style={{
          marginLeft: 'auto',
          fontFamily: 'var(--ol-font-mono)',
          fontVariantNumeric: 'tabular-nums',
          fontSize: 11.5,
          fontWeight: 600,
          color: 'var(--ol-ink)',
        }}
      >
        {ms != null ? `${ms}ms` : '—'}
      </span>
    </div>
  );
}

function RouteRaceCard({
  title,
  race,
  fakeIpHijacked,
  loopbackAccel,
  llmProbe,
}: {
  title: string;
  race: EndpointRouteRace;
  fakeIpHijacked: boolean;
  loopbackAccel: boolean;
  llmProbe?: SpeedDoctorReport['llmProbe'];
}) {
  const { t } = useTranslation();
  const maxMs = Math.max(1, race.directMs ?? 0, race.proxyMs ?? 0, race.physicalNicMs ?? 0, 200);

  const tagText = race.isLocal
    ? t('speedDoctor.tagLocalOffline')
    : loopbackAccel
      ? t('speedDoctor.tagLoopbackAccel')
      : fakeIpHijacked && race.isDomestic
        ? t('speedDoctor.tagTunHijacked')
        : race.stypeBypassesSystemProxy && race.isDomestic
          ? t('speedDoctor.tagBypassProxy')
          : t('speedDoctor.tagFollowSystem');

  const tagTone = race.isLocal || loopbackAccel || (race.stypeBypassesSystemProxy && !fakeIpHijacked)
    ? 'ok'
    : fakeIpHijacked && race.isDomestic
      ? 'blue'
      : 'outline';

  return (
    <div
      style={{
        padding: '13px 14px',
        borderRadius: 'var(--ol-r-md)',
        background: 'var(--ol-surface-2)',
        display: 'flex',
        flexDirection: 'column',
        gap: 10,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
        <div style={{ minWidth: 0 }}>
          <div style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{title}</div>
          {race.host && (
            <div
              style={{
                fontFamily: 'var(--ol-font-mono)',
                fontSize: 10.5,
                color: 'var(--ol-ink-4)',
                overflow: 'hidden',
                textOverflow: 'ellipsis',
                whiteSpace: 'nowrap',
                marginTop: 2,
              }}
            >
              {race.host}
            </div>
          )}
        </div>
        <Pill size="sm" tone={tagTone}>
          {tagText}
        </Pill>
      </div>

      {race.isLocal ? (
        <div style={{ fontSize: 11.5, color: 'var(--ol-ok)', fontWeight: 500 }}>
          {t('speedDoctor.tagLocalOffline')}
        </div>
      ) : race.directMs == null && race.proxyMs == null && !race.directError ? (
        <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)' }}>
          {t('speedDoctor.probeIdleHint')}
        </div>
      ) : (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 7 }}>
          {race.physicalNicMs != null && (
            <CompareBarRow
              label={t('speedDoctor.physicalNicLabel')}
              ms={race.physicalNicMs}
              maxMs={maxMs}
              error={null}
              accentColor="var(--ol-ok)"
              failedText={t('speedDoctor.probeFailed')}
            />
          )}
          <CompareBarRow
            label={t('speedDoctor.directLabel')}
            ms={race.directMs}
            maxMs={maxMs}
            error={race.directError}
            accentColor="var(--ol-ok)"
            failedText={t('speedDoctor.probeFailed')}
          />
          <CompareBarRow
            label={t('speedDoctor.proxyLabel')}
            ms={race.proxyMs}
            maxMs={maxMs}
            error={race.proxyError}
            emptyText={t('speedDoctor.noProxyActive')}
            accentColor="var(--ol-warn)"
            failedText={t('speedDoctor.probeFailed')}
          />
        </div>
      )}

      {llmProbe?.probed && llmProbe.ttftMs != null && (
        <div
          style={{
            paddingTop: 8,
            borderTop: '0.5px solid var(--ol-line-soft)',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 8,
            flexWrap: 'wrap',
            fontSize: 11,
            color: 'var(--ol-ink-3)',
          }}
        >
          <span style={{ fontFamily: 'var(--ol-font-mono)', fontVariantNumeric: 'tabular-nums' }}>
            {t('speedDoctor.llmStreamMeta', {
              connect: llmProbe.connectAndHeadersMs ?? 0,
              ttft: llmProbe.ttftMs,
              total: llmProbe.totalMs ?? llmProbe.ttftMs,
            })}
          </span>
          {llmProbe.reasoningTokens != null && llmProbe.reasoningTokens > 0 && (
            <Pill size="sm" tone="blue">
              {t('speedDoctor.llmReasoningBadge', { tokens: llmProbe.reasoningTokens })}
            </Pill>
          )}
          {llmProbe.cachedPromptTokens != null && llmProbe.cachedPromptTokens > 0 && (
            <Pill size="sm" tone="ok">
              {t('speedDoctor.llmCachedBadge', { tokens: llmProbe.cachedPromptTokens })}
            </Pill>
          )}
        </div>
      )}
    </div>
  );
}

function CompareBarRow({
  label,
  ms,
  maxMs,
  error,
  emptyText,
  failedText,
  accentColor,
}: {
  label: string;
  ms: number | null;
  maxMs: number;
  error: string | null;
  emptyText?: string;
  failedText: string;
  accentColor: string;
}) {
  const pct = ms != null ? Math.max(5, Math.min(100, (ms / maxMs) * 100)) : 0;
  return (
    <div style={{ display: 'grid', gridTemplateColumns: '68px minmax(0, 1fr) auto', alignItems: 'center', gap: 8 }}>
      <span style={{ fontSize: 11, color: 'var(--ol-ink-3)' }}>{label}</span>
      <div style={{ height: 6, borderRadius: 999, background: 'var(--ol-line-soft)', overflow: 'hidden' }}>
        {ms != null && (
          <div
            style={{
              width: `${pct}%`,
              height: '100%',
              borderRadius: 999,
              background: accentColor,
              transition: 'width 0.28s var(--ol-motion-soft)',
            }}
          />
        )}
      </div>
      <span
        style={{
          fontFamily: 'var(--ol-font-mono)',
          fontVariantNumeric: 'tabular-nums',
          fontSize: 11,
          color: error ? 'var(--ol-err)' : ms != null ? 'var(--ol-ink)' : 'var(--ol-ink-4)',
        }}
      >
        {ms != null ? `${ms}ms` : error ? failedText : emptyText ?? '—'}
      </span>
    </div>
  );
}

function resolveGradeTone(grade: SpeedHealthGrade): 'ok' | 'default' | 'blue' | 'dark' {
  switch (grade) {
    case 'excellent':
      return 'ok';
    case 'good':
      return 'default';
    case 'slow':
      return 'blue';
    case 'bottleneck':
      return 'dark';
  }
}

function gradeLabelKey(grade: SpeedHealthGrade): string {
  switch (grade) {
    case 'excellent':
      return 'speedDoctor.gradeExcellent';
    case 'good':
      return 'speedDoctor.gradeGood';
    case 'slow':
      return 'speedDoctor.gradeSlow';
    case 'bottleneck':
      return 'speedDoctor.gradeBottleneck';
  }
}

function remedyLabelKey(kind: SpeedRemedyAction['kind']): string {
  switch (kind) {
    case 'disableLlmThinking':
      return 'speedDoctor.remedyDisableThinking';
    case 'copyClashDirectRules':
      return 'speedDoctor.remedyCopyClashRules';
    case 'enableShortUtteranceBypass':
      return 'speedDoctor.remedyEnableShortBypass';
    case 'openProviderSettings':
      return 'speedDoctor.remedyOpenProviders';
    case 'switchToBuiltInMicrophone':
      return 'speedDoctor.remedySwitchMic';
  }
}

function remedyIcon(kind: SpeedRemedyAction['kind']): string {
  switch (kind) {
    case 'disableLlmThinking':
      return 'bolt';
    case 'copyClashDirectRules':
      return 'copy';
    case 'enableShortUtteranceBypass':
      return 'sparkle';
    case 'openProviderSettings':
      return 'settings';
    case 'switchToBuiltInMicrophone':
      return 'mic';
  }
}

function buildHumanVerdict(
  report: SpeedDoctorReport,
  t: ReturnType<typeof useTranslation>['t'],
): string {
  switch (report.primaryBottleneck) {
    case 'tunFakeIpHijack': {
      const fakeIp = report.proxyEnv.resolvedIps.find(ip => /^198\.1[89]\./.test(ip));
      if (report.proxyEnv.fakeIpHijacked || fakeIp) {
        return t('speedDoctor.verdictTunFakeIp', {
          ip: fakeIp || '198.18.0.x',
        });
      }
      const llmDetour = (report.llmRace.directMs ?? 0) - (report.llmRace.physicalNicMs ?? 0);
      const asrDetour = (report.asrRace.directMs ?? 0) - (report.asrRace.physicalNicMs ?? 0);
      const detourRace = llmDetour >= asrDetour ? report.llmRace : report.asrRace;
      const dMs = detourRace.directMs ?? 0;
      const pMs = Math.max(1, detourRace.physicalNicMs ?? 1);
      const ratio = Math.max(1.5, Math.round((dMs / pMs) * 10) / 10);
      return t('speedDoctor.verdictProxyDetour', {
        proxyMs: dMs,
        directMs: pMs,
        ratio,
      });
    }
    case 'proxyDetourDomestic': {
      const target =
        report.llmRace.detourSlowdownRatio != null ? report.llmRace : report.asrRace;
      return t('speedDoctor.verdictProxyDetour', {
        proxyMs: target.proxyMs ?? 0,
        directMs: target.directMs ?? 0,
        ratio: target.detourSlowdownRatio ?? 2,
      });
    }
    case 'missingProxyOverseas': {
      const host = !report.llmRace.isDomestic ? report.llmRace.host : report.asrRace.host;
      return t('speedDoctor.verdictMissingProxyOverseas', { host });
    }
    case 'llmHiddenThinking':
      return t('speedDoctor.verdictLlmHiddenThinking', {
        connectMs: report.llmProbe.connectAndHeadersMs ?? 45,
        stallMs: report.llmProbe.suspectedThinkingStallMs ?? 1500,
        tokens: report.llmProbe.reasoningTokens ?? 0,
      });
    case 'micWakeSlow':
      return t('speedDoctor.verdictMicWakeSlow', {
        micMs: report.waterfall.avgMicReadyMs ?? 600,
      });
    case 'asrEndpointSlow':
      return t('speedDoctor.verdictAsrSlow');
    case 'llmEndpointSlow':
      return t('speedDoctor.verdictLlmSlow');
    case 'unconfigured':
      return t('speedDoctor.verdictUnconfigured');
    case 'healthyFast':
    default: {
      const bestRatio = Math.max(
        report.llmRace.detourSlowdownRatio ?? 0,
        report.asrRace.detourSlowdownRatio ?? 0,
      );
      if (bestRatio >= 2.0) {
        return t('speedDoctor.verdictHealthyWithBypass', { ratio: bestRatio });
      }
      if (report.proxyEnv.loopbackAcceleratorActive) {
        return t('speedDoctor.verdictLoopbackAccelerator');
      }
      return t('speedDoctor.verdictHealthyFast');
    }
  }
}
