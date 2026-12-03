// 关于面板里嵌入的"检查更新"控件（与底栏共享同一个全局自动更新状态机）。

import { useTranslation } from 'react-i18next';
import { isDialogStatus, useAutoUpdate } from '../../components/AutoUpdate';
import { APP_VERSION_LABEL } from '../../lib/appVersion';
import { Btn } from '../_atoms';

export function AboutUpdateControl({ tagline }: { tagline: string }) {
  const { t } = useTranslation();
  const u = useAutoUpdate();
  return (
    <div>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginTop: 2, flexWrap: 'wrap' }}>
        <span style={{ fontSize: 12, color: 'var(--ol-ink-3)' }}>
          {tagline} · {APP_VERSION_LABEL}
        </span>
        {isDialogStatus(u.status) ? (
          <Btn variant="primary" size="sm" onClick={u.openDialog}>
            {u.status === 'downloaded'
              ? t('settings.about.updateDialog.restartNow')
              : u.busy
                ? t('settings.about.updateDialog.downloadingLabel')
                : t('settings.about.updateDialog.install')}
          </Btn>
        ) : (
          <Btn variant="ghost" size="sm" onClick={() => void u.checkForUpdates()} disabled={u.checking || u.busy}>
            {u.checking ? t('settings.about.checkingUpdate') : t('settings.about.checkUpdateBtn')}
          </Btn>
        )}
      </div>
      {(u.status === 'none' || u.status === 'error' || (!u.autoCheckUpdates && u.status === 'idle')) && (
        <div style={{ fontSize: 11, color: u.status === 'error' ? 'var(--ol-err)' : 'var(--ol-ink-4)', marginTop: 4 }}>
          {u.status === 'none'
            ? t('settings.about.upToDate')
            : u.status === 'error'
              ? u.errorMessage || t('settings.about.updateError')
              : t('settings.about.autoCheckDisabledHint')}
        </div>
      )}
    </div>
  );
}
