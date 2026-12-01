import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Icon } from '../../components/Icon';
import { executeInlineVoiceCommand, insertText } from '../../lib/ipc';

interface InlineCommandDrawerProps {
  open: boolean;
  onClose: () => void;
}

export function InlineCommandDrawer({ open, onClose }: InlineCommandDrawerProps) {
  const { t } = useTranslation();
  const [instruction, setInstruction] = useState('');
  const [followUpMode, setFollowUpMode] = useState(false);
  const [followUpDraft, setFollowUpDraft] = useState('');
  const [busy, setBusy] = useState(false);
  const [outputText, setOutputText] = useState('');
  const [statusToast, setStatusToast] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  if (!open) return null;

  const runInstruction = async (prompt: string, contextText?: string | null) => {
    const trimmed = prompt.trim();
    if (!trimmed || busy) return;
    setBusy(true);
    setError(null);
    setStatusToast(null);
    try {
      const res = await executeInlineVoiceCommand(trimmed, contextText ?? null);
      setOutputText(res.outputText);
      setFollowUpMode(false);
      setFollowUpDraft('');
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleCopy = async () => {
    if (!outputText) return;
    try {
      await navigator.clipboard.writeText(outputText);
      setStatusToast(t('v2.capsule.copiedToast'));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleInsertClean = async () => {
    if (!outputText) return;
    setBusy(true);
    try {
      await insertText(outputText);
      setStatusToast(t('v2.capsule.insertedToast'));
      window.setTimeout(() => {
        onClose();
      }, 280);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      style={{
        position: 'absolute',
        left: '50%',
        bottom: 'calc(50% + 36px)',
        transform: 'translateX(-50%)',
        width: 348,
        maxWidth: 'calc(100vw - 24px)',
        padding: '10px 12px',
        borderRadius: 14,
        background: 'rgba(255, 255, 255, 0.94)',
        backdropFilter: 'blur(26px) saturate(180%)',
        WebkitBackdropFilter: 'blur(26px) saturate(180%)',
        border: '0.5px solid rgba(37, 99, 235, 0.28)',
        boxShadow: '0 18px 44px -12px rgba(15, 23, 42, 0.32), 0 0 0 0.5px rgba(0,0,0,0.06)',
        color: 'var(--ol-ink)',
        fontFamily: 'var(--ol-font-sans)',
        pointerEvents: 'auto',
        zIndex: 40,
        display: 'grid',
        gap: 8,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: 12, fontWeight: 650, color: 'var(--ol-blue)' }}>
          <Icon name="assistant" size={13} />
          <span>{t('v2.capsule.commandCardTitle')}</span>
        </div>
        <button
          type="button"
          onClick={onClose}
          style={{
            border: 0,
            background: 'transparent',
            color: 'var(--ol-ink-4)',
            cursor: 'pointer',
            padding: 2,
            display: 'inline-flex',
          }}
        >
          <Icon name="x" size={13} />
        </button>
      </div>

      <div style={{ fontSize: 10.5, color: 'var(--ol-ink-4)' }}>
        {t('v2.capsule.commandSelectedHint')}
      </div>

      <div style={{ display: 'flex', gap: 6 }}>
        <input
          value={instruction}
          onChange={e => setInstruction(e.target.value)}
          onKeyDown={e => {
            if (e.key === 'Enter') {
              e.preventDefault();
              void runInstruction(instruction, null);
            }
          }}
          placeholder={t('v2.capsule.commandPlaceholder')}
          style={{
            flex: 1,
            minWidth: 0,
            padding: '6px 9px',
            borderRadius: 8,
            border: '0.5px solid var(--ol-line-strong)',
            background: 'var(--ol-surface-2)',
            color: 'var(--ol-ink)',
            fontSize: 12,
            fontFamily: 'inherit',
          }}
        />
        <button
          type="button"
          disabled={busy || !instruction.trim()}
          onClick={() => void runInstruction(instruction, null)}
          style={{
            padding: '0 11px',
            borderRadius: 8,
            border: 0,
            background: 'var(--ol-blue)',
            color: '#fff',
            fontSize: 11.5,
            fontWeight: 600,
            fontFamily: 'inherit',
            cursor: busy ? 'default' : 'pointer',
            opacity: busy || !instruction.trim() ? 0.55 : 1,
            whiteSpace: 'nowrap',
          }}
        >
          {busy ? t('v2.capsule.commandProcessing') : t('v2.capsule.btnRun')}
        </button>
      </div>

      {outputText && (
        <>
          <div
            style={{
              maxHeight: 132,
              overflowY: 'auto',
              padding: '8px 9px',
              borderRadius: 8,
              background: 'var(--ol-surface-2)',
              border: '0.5px solid var(--ol-line)',
              fontSize: 12,
              lineHeight: 1.55,
              color: 'var(--ol-ink)',
              whiteSpace: 'pre-wrap',
              overflowWrap: 'anywhere',
            }}
          >
            {outputText}
          </div>

          {followUpMode && (
            <div style={{ display: 'flex', gap: 6 }}>
              <input
                value={followUpDraft}
                onChange={e => setFollowUpDraft(e.target.value)}
                onKeyDown={e => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    void runInstruction(followUpDraft, outputText);
                  }
                }}
                placeholder={t('v2.capsule.commandFollowUpPlaceholder')}
                style={{
                  flex: 1,
                  minWidth: 0,
                  padding: '5px 8px',
                  borderRadius: 7,
                  border: '0.5px solid var(--ol-line-strong)',
                  background: 'var(--ol-surface)',
                  color: 'var(--ol-ink)',
                  fontSize: 11.5,
                  fontFamily: 'inherit',
                }}
              />
              <button
                type="button"
                disabled={busy || !followUpDraft.trim()}
                onClick={() => void runInstruction(followUpDraft, outputText)}
                style={{
                  padding: '0 9px',
                  borderRadius: 7,
                  border: '0.5px solid var(--ol-blue)',
                  background: 'var(--ol-blue-soft)',
                  color: 'var(--ol-blue)',
                  fontSize: 11,
                  fontWeight: 600,
                  fontFamily: 'inherit',
                  cursor: 'pointer',
                }}
              >
                {t('v2.capsule.btnRun')}
              </button>
            </div>
          )}

          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
            <div style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}>
              <button
                type="button"
                onClick={() => setFollowUpMode(v => !v)}
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: 4,
                  padding: '4px 8px',
                  borderRadius: 7,
                  border: '0.5px solid var(--ol-line-strong)',
                  background: followUpMode ? 'var(--ol-blue-soft)' : 'var(--ol-surface)',
                  color: followUpMode ? 'var(--ol-blue)' : 'var(--ol-ink-2)',
                  fontSize: 11,
                  fontWeight: 550,
                  fontFamily: 'inherit',
                  cursor: 'pointer',
                }}
              >
                <Icon name="assistant" size={11} />
                {t('v2.capsule.btnFollowUp')}
              </button>
              <button
                type="button"
                onClick={() => void handleCopy()}
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: 4,
                  padding: '4px 8px',
                  borderRadius: 7,
                  border: '0.5px solid var(--ol-line-strong)',
                  background: 'var(--ol-surface)',
                  color: 'var(--ol-ink-2)',
                  fontSize: 11,
                  fontWeight: 550,
                  fontFamily: 'inherit',
                  cursor: 'pointer',
                }}
              >
                <Icon name="copy" size={11} />
                {t('v2.capsule.btnCopy')}
              </button>
            </div>
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleInsertClean()}
              style={{
                display: 'inline-flex',
                alignItems: 'center',
                gap: 4,
                padding: '4px 10px',
                borderRadius: 7,
                border: 0,
                background: 'var(--ol-blue)',
                color: '#fff',
                fontSize: 11,
                fontWeight: 600,
                fontFamily: 'inherit',
                cursor: 'pointer',
              }}
            >
              <Icon name="enter" size={11} />
              {t('v2.capsule.btnInsertClean')}
            </button>
          </div>
        </>
      )}

      {statusToast && (
        <div style={{ fontSize: 11, color: 'var(--ol-ok)', fontWeight: 500 }}>
          {statusToast}
        </div>
      )}
      {error && (
        <div style={{ fontSize: 11, color: 'var(--ol-err)' }}>
          {error}
        </div>
      )}
    </div>
  );
}
