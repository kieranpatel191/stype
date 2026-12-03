import { useEffect, useRef, useState, type CSSProperties, type KeyboardEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { currentPlatform, formatComboLabel } from '../lib/hotkey';
import { setShortcutRecordingActive, validateShortcutBinding } from '../lib/ipc';
import type { ShortcutBinding } from '../lib/types';
import { KbdCap } from './ui/KbdCap';

export function ShortcutRecorder({
  value,
  onSave,
  alignRecordButton = false,
  disabled = false,
  accent = false,
  allowMouseQuickPick = false,
}: {
  value: ShortcutBinding;
  onSave: (binding: ShortcutBinding) => Promise<void>;
  alignRecordButton?: boolean;
  disabled?: boolean;
  /** 特权款：透传给 KbdCap，全应用仅主听写键使用。 */
  accent?: boolean;
  allowMouseQuickPick?: boolean;
}) {
  const { t } = useTranslation();
  const [recording, setRecording] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pendingModifier = useRef<ShortcutBinding | null>(null);
  const pendingTimer = useRef<number | null>(null);
  const heldModifierCodes = useRef<Set<string>>(new Set());

  const clearPendingModifier = () => {
    if (pendingTimer.current !== null) {
      window.clearTimeout(pendingTimer.current);
      pendingTimer.current = null;
    }
    pendingModifier.current = null;
  };

  useEffect(() => () => {
    clearPendingModifier();
    void setShortcutRecordingActive(false);
  }, []);

  useEffect(() => {
    void setShortcutRecordingActive(recording);
    return () => {
      if (recording) void setShortcutRecordingActive(false);
    };
  }, [recording]);

  useEffect(() => {
    if (!disabled || !recording) return;
    setRecording(false);
    heldModifierCodes.current.clear();
    clearPendingModifier();
  }, [disabled, recording]);

  const finish = async (binding: ShortcutBinding) => {
    try {
      await validateShortcutBinding(binding);
      await onSave(binding);
      heldModifierCodes.current.clear();
      clearPendingModifier();
      setRecording(false);
      setError(null);
    } catch {
      setError(t('settings.recording.comboConflict'));
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (!recording || disabled) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === 'Escape') {
      setRecording(false);
      setError(null);
      heldModifierCodes.current.clear();
      clearPendingModifier();
      return;
    }
    if (isModifierKey(e.key)) {
      heldModifierCodes.current.add(e.code);
      const primary = modifierPrimaryFromCode(e.code, e.key);
      if (!primary || pendingModifier.current?.primary === primary) return;
      clearPendingModifier();
      const binding = { primary, modifiers: [] };
      pendingModifier.current = binding;
      pendingTimer.current = window.setTimeout(() => {
        if (pendingModifier.current?.primary === primary) {
          void finish(binding);
        }
      }, 650);
      return;
    }
    clearPendingModifier();
    const primary = primaryFromKeyboardEvent(e);
    if (primary) void finish({ primary, modifiers: modifiersFromKeyboardEvent(e, heldModifierCodes.current) });
  };

  const onKeyUp = (e: KeyboardEvent<HTMLDivElement>) => {
    if (!recording || disabled || !isModifierKey(e.key)) return;
    heldModifierCodes.current.delete(e.code);
    e.preventDefault();
    e.stopPropagation();
    const primary = modifierPrimaryFromCode(e.code, e.key);
    if (primary && pendingModifier.current?.primary === primary) {
      const binding = pendingModifier.current;
      clearPendingModifier();
      void finish(binding);
    }
  };

  const rootStyle: CSSProperties = {
    display: 'flex',
    flexDirection: 'column',
    gap: 6,
    width: alignRecordButton ? '100%' : undefined,
  };
  const recorderRowStyle: CSSProperties = {
    display: 'flex',
    alignItems: 'center',
    gap: 8,
    flexWrap: 'wrap',
    width: alignRecordButton ? '100%' : undefined,
  };
  const recordButtonStyle: CSSProperties = {
    fontSize: 12,
    padding: '5px 14px',
    background: recording ? 'var(--ol-blue-soft)' : 'var(--ol-blue)',
    color: recording ? 'var(--ol-accent-text)' : 'var(--ol-white)',
    border: 0,
    borderRadius: 'var(--ol-r-sm)',
    fontFamily: 'inherit',
    fontWeight: 500,
    cursor: recording || disabled ? 'default' : 'pointer',
    opacity: disabled ? 0.68 : 1,
    marginLeft: alignRecordButton ? 'auto' : undefined,
  };

  return (
    <div style={rootStyle}>
      <div style={recorderRowStyle}>
        <KbdCap keys={comboKeyParts(value)} accent={accent} />
        <button
          onClick={() => {
            if (disabled) return;
              setRecording(true);
              setError(null);
              heldModifierCodes.current.clear();
              clearPendingModifier();
          }}
          disabled={recording || disabled}
          style={recordButtonStyle}
        >
          {recording ? t('settings.recording.comboRecordHint') : t('settings.recording.comboRecordBtn')}
        </button>
      </div>
      {recording && (
        <div
          tabIndex={-1}
          onKeyDown={onKeyDown}
          onKeyUp={onKeyUp}
          onMouseDown={e => {
            if (!recording || disabled) return;
            const mousePrimary =
              e.button === 1 ? 'MouseMiddle' : e.button === 3 ? 'Mouse4' : e.button === 4 ? 'Mouse5' : null;
            if (mousePrimary) {
              e.preventDefault();
              e.stopPropagation();
              void finish({ primary: mousePrimary, modifiers: [] });
            }
          }}
          style={{ padding: '8px 12px', borderRadius: 'var(--ol-r-md)', background: 'var(--ol-blue-soft)', border: '1px dashed var(--ol-blue-ring)', fontSize: 12, color: 'var(--ol-accent-text)', outline: 'none' }}
          ref={el => el?.focus()}
        >
          {t('settings.recording.comboRecordHint')}
          {(accent || allowMouseQuickPick) && (
            <div style={{ display: 'flex', gap: 5, flexWrap: 'wrap', marginTop: 6 }}>
              {([
                ['Fn', t('hotkey.triggers.fn')],
                ['Mouse4', t('hotkey.triggers.mouseBack')],
                ['Mouse5', t('hotkey.triggers.mouseForward')],
                ['MouseMiddle', t('hotkey.triggers.mouseMiddle')],
              ] as Array<[string, string]>).map(([primary, label]) => (
                <button
                  key={primary}
                  type="button"
                  onMouseDown={ev => {
                    ev.preventDefault();
                    ev.stopPropagation();
                    void finish({ primary, modifiers: [] });
                  }}
                  style={{
                    padding: '2px 8px',
                    borderRadius: 999,
                    border: '0.5px solid var(--ol-blue)',
                    background: 'var(--ol-surface)',
                    color: 'var(--ol-ink)',
                    fontSize: 11,
                    fontFamily: 'inherit',
                    cursor: 'pointer',
                  }}
                >
                  {label}
                </button>
              ))}
            </div>
          )}
          <div style={{ fontSize: 11, color: 'var(--ol-ink-4)', marginTop: 4 }}>{t('v2.hotkey.escCancelHint')}</div>
        </div>
      )}
      {error && <div style={{ fontSize: 11, color: 'var(--ol-err)' }}>{error}</div>}
    </div>
  );
}

/// 把 formatComboLabel 的显示文本拆成 KbdCap 的键位数组：复用现有格式化逻辑
/// （修饰键符号 / 主键命名不变），只在展示层按键位切开。
/// - 非 mac：label 用 '+' 连接，直接按 '+' 切（primary 单独取，防 primary 本身是 '+'）。
/// - mac：label 无分隔符；修饰符号均为单字符，仅「左⌥ / 右⌥」是双字符组合。
function comboKeyParts(binding: ShortcutBinding): string[] {
  const label = formatComboLabel(binding);
  const primaryLabel = formatComboLabel({ primary: binding.primary, modifiers: [] });
  if (!label.endsWith(primaryLabel)) return [label];
  const modsStr = label.slice(0, label.length - primaryLabel.length);
  if (!currentPlatform().isMac) {
    return [...modsStr.split('+').filter(Boolean), primaryLabel];
  }
  const parts: string[] = [];
  for (let i = 0; i < modsStr.length; i += 1) {
    const ch = modsStr[i];
    if ((ch === '左' || ch === '右') && modsStr[i + 1] === '⌥') {
      parts.push(ch + '⌥');
      i += 1;
    } else {
      parts.push(ch);
    }
  }
  parts.push(primaryLabel);
  return parts;
}

function modifiersFromKeyboardEvent(e: KeyboardEvent, heldCodes: Set<string>): string[] {
  const modifiers: string[] = [];
  if (e.metaKey && e.key !== 'Meta') modifiers.push(currentPlatform().isMac ? 'cmd' : 'super');
  if (e.ctrlKey && e.key !== 'Control') modifiers.push('ctrl');
  if (e.altKey && e.key !== 'Alt') {
    if (currentPlatform().isMac && heldCodes.has('AltLeft')) modifiers.push('leftOption');
    else if (currentPlatform().isMac && heldCodes.has('AltRight')) modifiers.push('rightOption');
    else modifiers.push('alt');
  }
  if (e.shiftKey && e.key !== 'Shift') modifiers.push('shift');
  return modifiers;
}

function isModifierKey(key: string): boolean {
  return key === 'Control' || key === 'Alt' || key === 'Shift' || key === 'Meta';
}

function modifierPrimaryFromCode(code: string, key: string): string {
  if (key === 'Shift') return 'Shift';
  if (code === 'ControlRight') return 'RightControl';
  if (code === 'ControlLeft') return 'LeftControl';
  if (code === 'AltRight') return 'RightOption';
  if (code === 'AltLeft') return 'LeftOption';
  if (code === 'MetaRight' || code === 'MetaLeft') return 'RightCommand';
  return '';
}

function primaryFromKeyboardEvent(e: KeyboardEvent): string {
  const printable = primaryFromPrintableCode(e.code);
  if (printable) return printable;
  if (e.key.length === 1) return e.key;
  const codeToName: Record<string, string> = {
    Space: 'Space',
    Enter: 'Enter',
    Tab: 'Tab',
    Backspace: 'Backspace',
    Delete: 'Delete',
    ArrowUp: 'ArrowUp',
    ArrowDown: 'ArrowDown',
    ArrowLeft: 'ArrowLeft',
    ArrowRight: 'ArrowRight',
    Home: 'Home',
    End: 'End',
    PageUp: 'PageUp',
    PageDown: 'PageDown',
  };
  if (/^F\d{1,2}$/.test(e.key)) return e.key;
  return codeToName[e.code] || e.key;
}

function primaryFromPrintableCode(code: string): string {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  const codeToPrimary: Record<string, string> = {
    Backquote: '`',
    Minus: '-',
    Equal: '=',
    BracketLeft: '[',
    BracketRight: ']',
    Backslash: '\\',
    Semicolon: ';',
    Quote: "'",
    Comma: ',',
    Period: '.',
    Slash: '/',
    IntlBackslash: '\\',
  };
  return codeToPrimary[code] || '';
}
