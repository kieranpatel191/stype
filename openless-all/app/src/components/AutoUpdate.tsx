// 自建 VPS 静态托管（https://stype.sopc.club/updater/latest.json）全局自动更新状态机与弹窗组件。
//
// 完整覆盖：
// 1. 启动静默检查（4.5s 延迟，无更新或离线静默不打扰；发现新版本亮起底部胶囊徽章）
// 2. 手动检查更新（设置 -> 关于 / 底部版本号一键检查）
// 3. 只读路径与权限不足预检降级（DMG 挂载卷 / AppTranslocation / 目录无写权限 -> 一键下载手动安装包）
// 4. 后台下载进度（可最小化到底部状态条继续工作）+ Ed25519 非对称签名 & SHA-256 双重校验
// 5. 重启前活跃语音保存、子进程释放与 SQLite WAL 刷盘确认
// 6. 更新后首次启动自动弹出 Release Notes（What's New）

import { useEffect, useSyncExternalStore } from 'react';
import { useTranslation } from 'react-i18next';
import {
  getAutoCheckUpdates,
  invokeOrMock,
  isTauri,
  openExternal,
  setAutoCheckUpdates,
} from '../lib/ipc';
import type { UserPreferences } from '../lib/types';
import { APP_VERSION } from '../lib/appVersion';
import { Btn } from '../pages/_atoms';

export type UpdateStatus =
  | 'idle'
  | 'checking'
  | 'available'
  | 'readonlyFallback'
  | 'none'
  | 'downloading'
  | 'verifying'
  | 'installing'
  | 'downloaded'
  | 'error';

interface InstallabilityReport {
  canInPlaceUpdate: boolean;
  installPath: string;
  readonlyKind: 'mountedDmg' | 'appTranslocation' | 'permissionDenied' | 'unbundledDev' | null;
  readonlyReason: string | null;
  manualDownloadUrl: string;
}

interface UpdaterCheckResult {
  available: boolean;
  currentVersion: string;
  version: string | null;
  notes: string | null;
  pubDate: string | null;
  downloadUrl: string | null;
  expectedSha256: string | null;
  installability: InstallabilityReport;
  activeForegroundTask: string | null;
}

interface UpdaterProgressPayload {
  phase: 'downloading' | 'verifying' | 'installing' | 'readyToRestart' | string;
  version: string;
  downloadedBytes: number;
  totalBytes: number | null;
  percent: number | null;
}

interface UpdaterInstallResult {
  version: string;
  sha256: string;
  sha256Verified: boolean;
  ed25519Verified: boolean;
  activeForegroundTask: string | null;
}

export interface PostUpdateReleaseNotes {
  version: string;
  previousVersion: string | null;
  notes: string;
  pubDate: string | null;
}

interface UpdaterStoreSnapshot {
  status: UpdateStatus;
  version: string;
  notes: string | null;
  expectedSha256: string | null;
  verifiedSha256: string | null;
  downloaded: number;
  contentLength: number | null;
  progress: number | null;
  installability: InstallabilityReport | null;
  activeForegroundTask: string | null;
  errorMessage: string | null;
  dialogMinimized: boolean;
  autoCheckUpdates: boolean;
  postUpdateNotes: PostUpdateReleaseNotes | null;
}

const INITIAL_SNAPSHOT: UpdaterStoreSnapshot = {
  status: 'idle',
  version: '',
  notes: null,
  expectedSha256: null,
  verifiedSha256: null,
  downloaded: 0,
  contentLength: null,
  progress: null,
  installability: null,
  activeForegroundTask: null,
  errorMessage: null,
  dialogMinimized: false,
  autoCheckUpdates: true,
  postUpdateNotes: null,
};

let snapshot: UpdaterStoreSnapshot = INITIAL_SNAPSHOT;
const listeners = new Set<() => void>();
let progressListenerBound = false;
let prefsListenerBound = false;
let startupBootstrapped = false;

function setSnapshot(patch: Partial<UpdaterStoreSnapshot>) {
  snapshot = { ...snapshot, ...patch };
  for (const listener of listeners) {
    listener();
  }
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function getSnapshot(): UpdaterStoreSnapshot {
  return snapshot;
}

async function ensureProgressListenerBound() {
  if (!isTauri || progressListenerBound) return;
  progressListenerBound = true;
  try {
    const { listen } = await import('@tauri-apps/api/event');
    await listen<UpdaterProgressPayload>('updater:progress', event => {
      const p = event.payload;
      if (p.phase === 'downloading') {
        const computedPct =
          p.percent ??
          (p.totalBytes && p.totalBytes > 0
            ? Math.min(100, Math.round((p.downloadedBytes / p.totalBytes) * 100))
            : null);
        setSnapshot({
          status: 'downloading',
          version: p.version || snapshot.version,
          downloaded: p.downloadedBytes,
          contentLength: p.totalBytes ?? snapshot.contentLength,
          progress: computedPct,
        });
      } else if (p.phase === 'verifying') {
        setSnapshot({
          status: 'verifying',
          progress: 100,
        });
      } else if (p.phase === 'installing') {
        setSnapshot({
          status: 'installing',
          progress: 100,
        });
      } else if (p.phase === 'readyToRestart') {
        setSnapshot({
          status: 'downloaded',
          progress: 100,
          dialogMinimized: false,
        });
      }
    });
  } catch (err) {
    progressListenerBound = false;
    console.warn('[updater] failed to subscribe updater:progress', err);
  }
}

export async function setAutoCheckUpdatesPreference(enabled: boolean): Promise<void> {
  const prev = snapshot.autoCheckUpdates;
  const shouldClearSilentBadge =
    !enabled && (snapshot.status === 'available' || snapshot.status === 'readonlyFallback');
  setSnapshot({
    autoCheckUpdates: enabled,
    ...(shouldClearSilentBadge ? { status: 'idle', dialogMinimized: false, errorMessage: null } : {}),
  });
  try {
    await setAutoCheckUpdates(enabled);
    if (enabled && snapshot.status === 'idle') {
      void runCheckForUpdates({ silent: true });
    }
  } catch (err) {
    console.warn('[updater] setAutoCheckUpdates failed', err);
    setSnapshot({ autoCheckUpdates: prev });
  }
}

async function ensurePrefsListenerBound() {
  if (!isTauri || prefsListenerBound) return;
  prefsListenerBound = true;
  try {
    const { listen } = await import('@tauri-apps/api/event');
    await listen<UserPreferences>('prefs:changed', event => {
      const nextAuto = event.payload?.autoCheckUpdates;
      if (typeof nextAuto === 'boolean' && nextAuto !== snapshot.autoCheckUpdates) {
        const shouldClearSilentBadge =
          !nextAuto && (snapshot.status === 'available' || snapshot.status === 'readonlyFallback');
        setSnapshot({
          autoCheckUpdates: nextAuto,
          ...(shouldClearSilentBadge ? { status: 'idle', dialogMinimized: false } : {}),
        });
      }
    });
  } catch (err) {
    prefsListenerBound = false;
    console.warn('[updater] failed to subscribe prefs:changed', err);
  }
}

export async function runCheckForUpdates(options?: { silent?: boolean }): Promise<void> {
  const silent = options?.silent === true;
  if (silent && !snapshot.autoCheckUpdates) {
    return;
  }
  if (
    snapshot.status === 'checking' ||
    snapshot.status === 'downloading' ||
    snapshot.status === 'verifying' ||
    snapshot.status === 'installing'
  ) {
    return;
  }

  await ensureProgressListenerBound();

  if (!silent) {
    setSnapshot({
      status: 'checking',
      errorMessage: null,
      dialogMinimized: false,
    });
  }

  try {
    if (!isTauri) {
      if (!silent) setSnapshot({ status: 'none' });
      return;
    }
    const res = await invokeOrMock<UpdaterCheckResult>('updater_check', { silent }, () => ({
      available: false,
      currentVersion: APP_VERSION,
      version: null,
      notes: null,
      pubDate: null,
      downloadUrl: null,
      expectedSha256: null,
      installability: {
        canInPlaceUpdate: true,
        installPath: '/Applications/Stype.app',
        readonlyKind: null,
        readonlyReason: null,
        manualDownloadUrl: 'https://stype.sopc.club/',
      },
      activeForegroundTask: null,
    }));

    if (!res.available || !res.version) {
      if (!silent) {
        setSnapshot({
          status: 'none',
          version: '',
          notes: null,
          installability: res.installability,
        });
      }
      return;
    }

    const nextStatus: UpdateStatus = res.installability.canInPlaceUpdate
      ? 'available'
      : 'readonlyFallback';

    setSnapshot({
      status: nextStatus,
      version: res.version,
      notes: res.notes,
      expectedSha256: res.expectedSha256,
      verifiedSha256: null,
      downloaded: 0,
      contentLength: null,
      progress: null,
      installability: res.installability,
      activeForegroundTask: res.activeForegroundTask,
      errorMessage: null,
      // 启动静默检查不粗暴弹遮罩打断输入，先亮起底部胶囊徽章；手动检查直接展开弹窗
      dialogMinimized: silent,
    });
  } catch (err) {
    console.warn('[updater] check update failed', err);
    if (!silent) {
      setSnapshot({
        status: 'error',
        errorMessage: err instanceof Error ? err.message : String(err),
      });
    }
  }
}

export async function runInstallUpdate(): Promise<void> {
  if (snapshot.status !== 'available') return;
  await ensureProgressListenerBound();
  setSnapshot({
    status: 'downloading',
    downloaded: 0,
    contentLength: null,
    progress: 0,
    errorMessage: null,
  });

  try {
    const res = await invokeOrMock<UpdaterInstallResult>('updater_download_and_install', undefined, () => ({
      version: snapshot.version,
      sha256: '',
      sha256Verified: true,
      ed25519Verified: true,
      activeForegroundTask: null,
    }));
    setSnapshot({
      status: 'downloaded',
      verifiedSha256: res.sha256 || snapshot.expectedSha256,
      activeForegroundTask: res.activeForegroundTask,
      progress: 100,
      dialogMinimized: false,
    });
  } catch (err) {
    const rawMsg = err instanceof Error ? err.message : String(err);
    if (rawMsg.startsWith('READONLY_INSTALL_TARGET::')) {
      const reason = rawMsg.slice('READONLY_INSTALL_TARGET::'.length);
      setSnapshot({
        status: 'readonlyFallback',
        dialogMinimized: false,
        installability: {
          canInPlaceUpdate: false,
          installPath: snapshot.installability?.installPath ?? '',
          readonlyKind: 'permissionDenied',
          readonlyReason: reason,
          manualDownloadUrl: snapshot.installability?.manualDownloadUrl ?? 'https://stype.sopc.club/',
        },
      });
      return;
    }
    console.error('[updater] install update failed', err);
    setSnapshot({
      status: 'error',
      dialogMinimized: false,
      errorMessage: rawMsg,
    });
  }
}

export async function runConfirmRestart(): Promise<void> {
  if (!isTauri) return;
  await invokeOrMock<void>('updater_confirm_restart', undefined, () => undefined);
}

export function minimizeUpdateDialog() {
  setSnapshot({ dialogMinimized: true });
}

export function openUpdateDialog() {
  setSnapshot({ dialogMinimized: false });
}

export async function dismissUpdateDialog(): Promise<void> {
  if (
    snapshot.status === 'downloading' ||
    snapshot.status === 'verifying' ||
    snapshot.status === 'installing'
  ) {
    minimizeUpdateDialog();
    return;
  }
  if (snapshot.status === 'downloaded') {
    minimizeUpdateDialog();
    return;
  }
  setSnapshot({
    status: 'idle',
    dialogMinimized: false,
    errorMessage: null,
  });
}

export async function acknowledgePostUpdateNotes(): Promise<void> {
  const ver = snapshot.postUpdateNotes?.version;
  setSnapshot({ postUpdateNotes: null });
  if (ver && isTauri) {
    await invokeOrMock<void>('updater_ack_post_update_notes', { version: ver }, () => undefined);
  }
}

export function bootstrapUpdaterLifecycleOnce() {
  if (startupBootstrapped || !isTauri) return;
  startupBootstrapped = true;

  void ensurePrefsListenerBound();
  const prefReady = getAutoCheckUpdates()
    .then(enabled => {
      setSnapshot({ autoCheckUpdates: enabled });
      return enabled;
    })
    .catch(() => true);

  // 1. 启动 1.2 秒后检查是否刚刚完成版本更新，若是则展示首次启动 Release Notes
  window.setTimeout(() => {
    void invokeOrMock<PostUpdateReleaseNotes | null>(
      'updater_consume_post_update_notes',
      undefined,
      () => null,
    )
      .then(notes => {
        if (notes && notes.notes) {
          setSnapshot({ postUpdateNotes: notes });
        }
      })
      .catch(err => console.warn('[updater] consume post-update notes failed', err));
  }, 1_200);

  // 2. 启动 4.5 秒后若用户开启了「自动检查更新」，执行一次后台静默检查（关闭时零网络请求、零打扰）
  window.setTimeout(() => {
    void prefReady.then(enabled => {
      if (enabled && snapshot.autoCheckUpdates) {
        void runCheckForUpdates({ silent: true });
      }
    });
  }, 4_500);
}

export interface UseAutoUpdate {
  status: UpdateStatus;
  version: string;
  notes: string | null;
  expectedSha256: string | null;
  verifiedSha256: string | null;
  progress: number | null;
  downloaded: number;
  contentLength: number | null;
  installability: InstallabilityReport | null;
  activeForegroundTask: string | null;
  errorMessage: string | null;
  dialogMinimized: boolean;
  autoCheckUpdates: boolean;
  postUpdateNotes: PostUpdateReleaseNotes | null;
  checking: boolean;
  busy: boolean;
  checkForUpdates: () => Promise<void>;
  setAutoCheck: (enabled: boolean) => Promise<void>;
  installUpdate: () => Promise<void>;
  confirmRestart: () => Promise<void>;
  minimizeDialog: () => void;
  openDialog: () => void;
  dismissDialog: () => Promise<void>;
  ackPostUpdateNotes: () => Promise<void>;
}

export function useAutoUpdate(): UseAutoUpdate {
  const snap = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  useEffect(() => {
    bootstrapUpdaterLifecycleOnce();
  }, []);

  const checking = snap.status === 'checking';
  const busy =
    snap.status === 'downloading' ||
    snap.status === 'verifying' ||
    snap.status === 'installing';

  return {
    ...snap,
    checking,
    busy,
    checkForUpdates: () => runCheckForUpdates({ silent: false }),
    setAutoCheck: setAutoCheckUpdatesPreference,
    installUpdate: runInstallUpdate,
    confirmRestart: runConfirmRestart,
    minimizeDialog: minimizeUpdateDialog,
    openDialog: openUpdateDialog,
    dismissDialog: dismissUpdateDialog,
    ackPostUpdateNotes: acknowledgePostUpdateNotes,
  };
}

export function isDialogStatus(
  status: UpdateStatus,
): status is 'available' | 'readonlyFallback' | 'downloading' | 'verifying' | 'installing' | 'downloaded' {
  return (
    status === 'available' ||
    status === 'readonlyFallback' ||
    status === 'downloading' ||
    status === 'verifying' ||
    status === 'installing' ||
    status === 'downloaded'
  );
}

export function GlobalUpdaterModals() {
  const u = useAutoUpdate();
  return (
    <>
      {isDialogStatus(u.status) && !u.dialogMinimized && (
        <UpdateDialog
          status={u.status}
          version={u.version}
          notes={u.notes}
          verifiedSha256={u.verifiedSha256 ?? u.expectedSha256}
          progress={u.progress}
          downloaded={u.downloaded}
          contentLength={u.contentLength}
          installability={u.installability}
          activeForegroundTask={u.activeForegroundTask}
          autoCheckUpdates={u.autoCheckUpdates}
          onDisableAutoCheck={() => void u.setAutoCheck(false)}
          onInstall={() => void u.installUpdate()}
          onRestart={() => void u.confirmRestart()}
          onBackground={u.minimizeDialog}
          onClose={() => void u.dismissDialog()}
        />
      )}
      {u.postUpdateNotes && (
        <PostUpdateReleaseNotesDialog
          data={u.postUpdateNotes}
          onClose={() => void u.ackPostUpdateNotes()}
        />
      )}
    </>
  );
}

export function UpdateDialog({
  status,
  version,
  notes,
  verifiedSha256,
  progress,
  downloaded,
  contentLength,
  installability,
  activeForegroundTask,
  autoCheckUpdates,
  onDisableAutoCheck,
  onInstall,
  onRestart,
  onBackground,
  onClose,
}: {
  status: 'available' | 'readonlyFallback' | 'downloading' | 'verifying' | 'installing' | 'downloaded';
  version: string;
  notes?: string | null;
  verifiedSha256?: string | null;
  progress: number | null;
  downloaded: number;
  contentLength: number | null;
  installability?: InstallabilityReport | null;
  activeForegroundTask?: string | null;
  autoCheckUpdates?: boolean;
  onDisableAutoCheck?: () => void;
  onInstall: () => void;
  onRestart?: () => void;
  onBackground?: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const downloading = status === 'downloading';
  const verifying = status === 'verifying';
  const installing = status === 'installing';
  const isReadonly = status === 'readonlyFallback';

  const dialogTitle = isReadonly
    ? t('settings.about.updateDialog.readonlyTitle')
    : verifying
      ? t('settings.about.updateDialog.installing.title')
      : t(`settings.about.updateDialog.${status}.title`);

  const dialogDesc = isReadonly
    ? installability?.readonlyReason ?? ''
    : verifying
      ? t('settings.about.updateDialog.verifyingLabel')
      : t(`settings.about.updateDialog.${status}.desc`, { version });

  return (
    <div
      role="dialog"
      aria-modal="true"
      style={{
        position: 'fixed',
        inset: 0,
        background: 'rgba(17, 17, 20, 0.24)',
        backdropFilter: 'blur(6px)',
        WebkitBackdropFilter: 'blur(6px)',
        display: 'grid',
        placeItems: 'center',
        zIndex: 1100,
        padding: 16,
      }}
    >
      <div
        style={{
          width: 'min(440px, 100%)',
          borderRadius: 16,
          background: 'var(--ol-surface)',
          border: '0.5px solid var(--ol-line-strong)',
          boxShadow: '0 22px 48px rgba(0,0,0,0.18)',
          padding: 20,
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, marginBottom: 8 }}>
          <div style={{ fontSize: 15.5, fontWeight: 680, color: 'var(--ol-ink)' }}>{dialogTitle}</div>
          {version && (
            <span
              style={{
                fontSize: 11,
                fontWeight: 600,
                padding: '2px 8px',
                borderRadius: 999,
                background: 'rgba(200, 107, 75, 0.12)',
                color: '#B45335',
              }}
            >
              v{version}
            </span>
          )}
        </div>

        <div style={{ fontSize: 12.5, color: 'var(--ol-ink-2)', lineHeight: 1.6, marginBottom: 12 }}>
          {dialogDesc}
        </div>

        {isReadonly && installability?.installPath && (
          <div
            style={{
              marginBottom: 12,
              padding: '8px 10px',
              borderRadius: 8,
              background: 'var(--ol-surface-2)',
              fontSize: 11,
              color: 'var(--ol-ink-3)',
              wordBreak: 'break-all',
            }}
          >
            {installability.installPath}
          </div>
        )}

        {notes && (status === 'available' || status === 'readonlyFallback' || status === 'downloaded') && (
          <div style={{ marginBottom: 14 }}>
            <div style={{ fontSize: 11, fontWeight: 650, color: 'var(--ol-ink-4)', marginBottom: 5 }}>
              {t('settings.about.updateDialog.releaseNotesLabel')}
            </div>
            <div
              style={{
                maxHeight: 150,
                overflowY: 'auto',
                padding: '10px 12px',
                borderRadius: 10,
                background: 'var(--ol-surface-2)',
                fontSize: 12,
                color: 'var(--ol-ink-2)',
                lineHeight: 1.65,
                whiteSpace: 'pre-wrap',
              }}
            >
              {notes}
            </div>
          </div>
        )}

        {(downloading || verifying || installing || status === 'downloaded') && (
          <div style={{ marginBottom: 14 }}>
            <div
              style={{
                height: 7,
                borderRadius: 999,
                background: 'var(--ol-surface-2)',
                overflow: 'hidden',
              }}
            >
              <div
                style={{
                  height: '100%',
                  width: `${status === 'downloaded' || verifying || installing ? 100 : progress ?? 8}%`,
                  background: status === 'downloaded' ? 'var(--ol-ok)' : '#C86B4B',
                  transition: 'width 0.18s ease-out',
                }}
              />
            </div>
            <div style={{ display: 'flex', justifyContent: 'space-between', gap: 8, marginTop: 6, fontSize: 11, color: 'var(--ol-ink-4)' }}>
              <span>
                {verifying
                  ? t('settings.about.updateDialog.verifyingLabel')
                  : installing
                    ? t('settings.about.updateDialog.installingLabel')
                    : status === 'downloaded'
                      ? t('settings.about.updateDialog.securityVerifiedBadge')
                      : progress === null
                        ? t('settings.about.updateDialog.progressUnknown', { downloaded: formatBytes(downloaded) })
                        : t('settings.about.updateDialog.progress', {
                            progress,
                            downloaded: formatBytes(downloaded),
                            total: formatBytes(contentLength ?? 0),
                          })}
              </span>
              {verifiedSha256 && status === 'downloaded' && (
                <span style={{ fontVariantNumeric: 'tabular-nums' }}>
                  SHA-256 {verifiedSha256.slice(0, 10)}…
                </span>
              )}
            </div>
          </div>
        )}

        {status === 'downloaded' && (
          <div
            style={{
              marginBottom: 14,
              padding: '9px 11px',
              borderRadius: 9,
              background: activeForegroundTask ? 'var(--ol-warn-soft)' : 'var(--ol-surface-2)',
              fontSize: 11.5,
              color: activeForegroundTask ? 'var(--ol-warn)' : 'var(--ol-ink-3)',
              lineHeight: 1.55,
            }}
          >
            {activeForegroundTask || t('settings.about.updateDialog.quiesceSafetyHint')}
          </div>
        )}

        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
          <div>
            {(status === 'available' || isReadonly) && autoCheckUpdates !== false && onDisableAutoCheck && (
              <button
                type="button"
                onClick={onDisableAutoCheck}
                style={{
                  background: 'transparent',
                  border: 'none',
                  padding: 0,
                  fontSize: 11,
                  color: 'var(--ol-ink-4)',
                  cursor: 'pointer',
                  fontFamily: 'inherit',
                  textDecoration: 'underline',
                  textUnderlineOffset: 3,
                }}
              >
                {t('settings.about.updateDialog.disableAutoCheckBtn')}
              </button>
            )}
          </div>
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, flexWrap: 'wrap', marginLeft: 'auto' }}>
          {status === 'available' && (
            <>
              <Btn size="sm" variant="ghost" onClick={onClose}>
                {t('common.cancel')}
              </Btn>
              <Btn variant="primary" size="sm" onClick={onInstall}>
                {t('settings.about.updateDialog.install')}
              </Btn>
            </>
          )}
          {isReadonly && (
            <>
              <Btn size="sm" variant="ghost" onClick={onClose}>
                {t('common.cancel')}
              </Btn>
              <Btn
                variant="primary"
                size="sm"
                onClick={() => void openExternal(installability?.manualDownloadUrl || 'https://stype.sopc.club/')}
              >
                {t('settings.about.updateDialog.downloadManualBtn')}
              </Btn>
            </>
          )}
          {downloading && onBackground && (
            <Btn size="sm" variant="ghost" onClick={onBackground}>
              {t('settings.about.updateDialog.backgroundRunBtn')}
            </Btn>
          )}
          {(verifying || installing) && (
            <Btn size="sm" disabled>
              {verifying
                ? t('settings.about.updateDialog.verifyingLabel')
                : t('settings.about.updateDialog.installingLabel')}
            </Btn>
          )}
          {status === 'downloaded' && (
            <>
              <Btn size="sm" variant="ghost" onClick={onClose}>
                {t('settings.about.updateDialog.later')}
              </Btn>
              <Btn variant="primary" size="sm" onClick={() => onRestart?.()}>
                {t('settings.about.updateDialog.restartNow')}
              </Btn>
            </>
          )}
          </div>
        </div>
      </div>
    </div>
  );
}

function PostUpdateReleaseNotesDialog({
  data,
  onClose,
}: {
  data: PostUpdateReleaseNotes;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div
      role="dialog"
      aria-modal="true"
      style={{
        position: 'fixed',
        inset: 0,
        background: 'rgba(17, 17, 20, 0.22)',
        backdropFilter: 'blur(6px)',
        WebkitBackdropFilter: 'blur(6px)',
        display: 'grid',
        placeItems: 'center',
        zIndex: 1090,
        padding: 16,
      }}
    >
      <div
        style={{
          width: 'min(460px, 100%)',
          borderRadius: 16,
          background: 'var(--ol-surface)',
          border: '0.5px solid var(--ol-line-strong)',
          boxShadow: '0 22px 48px rgba(0,0,0,0.18)',
          padding: 22,
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10, marginBottom: 6 }}>
          <div style={{ fontSize: 16, fontWeight: 700, color: 'var(--ol-ink)' }}>
            {t('settings.about.updateDialog.postUpdateTitle', { version: data.version })}
          </div>
          {data.previousVersion && (
            <span style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', fontVariantNumeric: 'tabular-nums' }}>
              v{data.previousVersion} → v{data.version}
            </span>
          )}
        </div>
        <div style={{ fontSize: 12.5, color: 'var(--ol-ink-3)', marginBottom: 12 }}>
          {t('settings.about.updateDialog.postUpdateSub')}
        </div>
        <div
          style={{
            maxHeight: 220,
            overflowY: 'auto',
            padding: '12px 14px',
            borderRadius: 11,
            background: 'var(--ol-surface-2)',
            fontSize: 12.5,
            color: 'var(--ol-ink-2)',
            lineHeight: 1.7,
            whiteSpace: 'pre-wrap',
            marginBottom: 16,
          }}
        >
          {data.notes}
        </div>
        <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
          <Btn variant="primary" size="sm" onClick={onClose}>
            {t('settings.about.updateDialog.postUpdateGotIt')}
          </Btn>
        </div>
      </div>
    </div>
  );
}

function formatBytes(value: number) {
  if (!Number.isFinite(value) || value <= 0) return '0 B';
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KB`;
  return `${(value / 1024 / 1024).toFixed(1)} MB`;
}
