// Annotate.tsx — 冻屏蒙层截图(?window=annotate,微信式交互)。
// 链路:⌘4 → 整个主屏瞬间冻结落盘 → 本窗铺满主屏显示冻结画面(原位原尺寸)
// → 蒙层上拖选区域 → 工具条贴着选区出现,就地加框/箭头/文字
// → 双击选区/Enter/点复制 = 裁剪成品进剪贴板(+可选落盘)并关窗;Esc 放弃。
// 停留在"画面原处"是本设计的全部意义:没有窗口跳转,没有尺寸变化。

import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { isTauri, screenshotAnnotateReady, screenshotCopyAnnotated, screenshotReadPng } from '../lib/ipc';

type Tool = 'move' | 'rect' | 'arrow' | 'text';
type Stage = 'select' | 'annotate';

interface Shape {
  tool: Tool;
  color: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  text?: string;
}

interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

const COLORS = ['#e5484d', '#d97706', '#3dc000'];
const STROKE = 3;
const FONT = '600 26px Archivo, "PingFang SC", sans-serif';
const OUTSIDE_MASK = 'rgba(0, 0, 0, 0.15)';
const IDLE_MASK = 'rgba(0, 0, 0, 0.07)';

function normRect(x1: number, y1: number, x2: number, y2: number): Rect {
  return {
    x: Math.min(x1, x2),
    y: Math.min(y1, y2),
    w: Math.abs(x2 - x1),
    h: Math.abs(y2 - y1),
  };
}

type Handle = 'nw' | 'n' | 'ne' | 'e' | 'se' | 's' | 'sw' | 'w';

const MIN_SEL = 14; // 选区最小边长(图片像素)

/** 命中测试:点 (x,y) 落在选区哪个手柄上(hit=手柄半径,图片像素)。 */
function hitHandle(x: number, y: number, sel: Rect, hit: number): Handle | null {
  const xs: Array<[number, 'w' | 'c' | 'e']> = [[sel.x, 'w'], [sel.x + sel.w / 2, 'c'], [sel.x + sel.w, 'e']];
  const ys: Array<[number, 'n' | 'c' | 's']> = [[sel.y, 'n'], [sel.y + sel.h / 2, 'c'], [sel.y + sel.h, 's']];
  for (const [hx, hpos] of xs) {
    for (const [hy, vpos] of ys) {
      if (hpos === 'c' && vpos === 'c') continue; // 中心不是手柄
      if (Math.abs(x - hx) <= hit && Math.abs(y - hy) <= hit) {
        const v = vpos === 'c' ? '' : vpos;
        const h = hpos === 'c' ? '' : hpos;
        return (v + h) as Handle;
      }
    }
  }
  return null;
}

const HANDLE_CURSOR: Record<Handle, string> = {
  nw: 'nwse-resize',
  se: 'nwse-resize',
  ne: 'nesw-resize',
  sw: 'nesw-resize',
  n: 'ns-resize',
  s: 'ns-resize',
  e: 'ew-resize',
  w: 'ew-resize',
};

/** 按手柄把光标位置应用到选区(带最小尺寸与画布边界收敛)。 */
function resizeRect(sel: Rect, handle: Handle, x: number, y: number, maxW: number, maxH: number): Rect {
  let { x: left, y: top } = sel;
  let right = sel.x + sel.w;
  let bottom = sel.y + sel.h;
  const cx = Math.max(0, Math.min(x, maxW));
  const cy = Math.max(0, Math.min(y, maxH));
  if (handle.includes('w')) left = Math.min(cx, right - MIN_SEL);
  if (handle.includes('e')) right = Math.max(cx, left + MIN_SEL);
  if (handle.includes('n')) top = Math.min(cy, bottom - MIN_SEL);
  if (handle.includes('s')) bottom = Math.max(cy, top + MIN_SEL);
  return { x: left, y: top, w: right - left, h: bottom - top };
}

function drawShape(ctx: CanvasRenderingContext2D, shape: Shape) {
  ctx.strokeStyle = shape.color;
  ctx.fillStyle = shape.color;
  ctx.lineWidth = STROKE;
  ctx.lineJoin = 'round';
  ctx.lineCap = 'round';
  if (shape.tool === 'rect') {
    ctx.strokeRect(
      Math.min(shape.x1, shape.x2),
      Math.min(shape.y1, shape.y2),
      Math.abs(shape.x2 - shape.x1),
      Math.abs(shape.y2 - shape.y1),
    );
  } else if (shape.tool === 'arrow') {
    const { x1, y1, x2, y2 } = shape;
    ctx.beginPath();
    ctx.moveTo(x1, y1);
    ctx.lineTo(x2, y2);
    ctx.stroke();
    const angle = Math.atan2(y2 - y1, x2 - x1);
    const head = 16;
    ctx.beginPath();
    ctx.moveTo(x2, y2);
    ctx.lineTo(x2 - head * Math.cos(angle - Math.PI / 7), y2 - head * Math.sin(angle - Math.PI / 7));
    ctx.moveTo(x2, y2);
    ctx.lineTo(x2 - head * Math.cos(angle + Math.PI / 7), y2 - head * Math.sin(angle + Math.PI / 7));
    ctx.stroke();
  } else if (shape.tool === 'text' && shape.text) {
    ctx.font = FONT;
    ctx.lineWidth = 5;
    ctx.strokeStyle = 'rgba(255,255,255,0.9)';
    ctx.strokeText(shape.text, shape.x1, shape.y1);
    ctx.fillText(shape.text, shape.x1, shape.y1);
  }
}

export function Annotate() {
  const { t } = useTranslation();
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const imgRef = useRef<HTMLImageElement | null>(null);
  const [imgReady, setImgReady] = useState(false);
  const [stage, setStage] = useState<Stage>('select');
  // 选区(图片物理像素坐标)
  const [selDraft, setSelDraft] = useState<{ x1: number; y1: number; x2: number; y2: number } | null>(null);
  const [selection, setSelection] = useState<Rect | null>(null);
  const [shapes, setShapes] = useState<Shape[]>([]);
  const [draft, setDraft] = useState<Shape | null>(null);
  const [tool, setTool] = useState<Tool>('move');
  const [color, setColor] = useState(COLORS[0]);
  const [copied, setCopied] = useState(false);
  const [textEntry, setTextEntry] = useState<{ x: number; y: number; value: string } | null>(null);
  // move 工具:按下点相对选区左上角的偏移(拖动锚)
  const dragAnchor = useRef<{ dx: number; dy: number } | null>(null);
  // 边框手柄:正在拖拽的手柄名(nw/n/ne/e/se/s/sw/w)
  const resizeHandle = useRef<Handle | null>(null);
  // 悬停手柄 → 对应缩放光标
  const [hoverCursor, setHoverCursor] = useState<string | null>(null);
  const scaleRef = useRef(1); // 图片物理像素 → CSS 像素
  const onCopyRef = useRef<() => void>(() => {});
  const pendingRevealRef = useRef(false);
  const [overlayVisible, setOverlayVisible] = useState(!isTauri);

  const resetAll = useCallback(() => {
    setStage('select');
    setSelDraft(null);
    setSelection(null);
    setShapes([]);
    setDraft(null);
    setTextEntry(null);
    setTool('move');
    setCopied(false);
  }, []);

  const closeWindow = useCallback(() => {
    setOverlayVisible(false);
    resetAll();
    if (!isTauri) return;
    void import('@tauri-apps/api/webviewWindow').then(({ getCurrentWebviewWindow }) => {
      void getCurrentWebviewWindow().hide();
    });
  }, [resetAll]);

  // 浏览器联调:合成假冻屏,交互可脱离 Tauri 复现/测试。
  useEffect(() => {
    if (isTauri) return;
    const mock = document.createElement('canvas');
    mock.width = 1800;
    mock.height = 1100;
    const ctx = mock.getContext('2d');
    if (!ctx) return;
    ctx.fillStyle = '#dde7f0';
    ctx.fillRect(0, 0, 1800, 1100);
    ctx.fillStyle = '#5b7a99';
    ctx.font = '64px sans-serif';
    ctx.fillText('MOCK FROZEN SCREEN', 480, 560);
    const img = new Image();
    img.onload = () => {
      imgRef.current = img;
      setImgReady(true);
    };
    img.src = mock.toDataURL('image/png');
  }, []);

  // 收冻屏事件 → 读底图,重置到选区阶段
  useEffect(() => {
    if (!isTauri) return undefined;
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    (async () => {
      const { listen } = await import('@tauri-apps/api/event');
      const handle = await listen<string>('shot:annotate', async event => {
        try {
          pendingRevealRef.current = true;
          setOverlayVisible(false);
          setImgReady(false);
          const b64 = await screenshotReadPng(event.payload);
          const img = new Image();
          img.onload = () => {
            imgRef.current = img;
            resetAll();
            setImgReady(true);
          };
          img.src = `data:image/png;base64,${b64}`;
        } catch (error) {
          console.error('[annotate] load frozen screen failed', error);
        }
      });
      if (cancelled) handle();
      else unlisten = handle;
    })();
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, [resetAll]);

  // 重绘:冻结底图 + 蒙层(选区外压暗) + 选区框 + 标注
  useEffect(() => {
    const canvas = canvasRef.current;
    const img = imgRef.current;
    if (!canvas || !img || !imgReady) return;
    canvas.width = img.naturalWidth;
    canvas.height = img.naturalHeight;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.drawImage(img, 0, 0);

    const sel = selection
      ?? (selDraft ? normRect(selDraft.x1, selDraft.y1, selDraft.x2, selDraft.y2) : null);

    // 蒙层:轻压不喧宾(用户反馈重蒙层视觉干扰大)
    ctx.fillStyle = OUTSIDE_MASK;
    if (sel && sel.w > 0 && sel.h > 0) {
      ctx.fillRect(0, 0, canvas.width, sel.y);
      ctx.fillRect(0, sel.y, sel.x, sel.h);
      ctx.fillRect(sel.x + sel.w, sel.y, canvas.width - sel.x - sel.w, sel.h);
      ctx.fillRect(0, sel.y + sel.h, canvas.width, canvas.height - sel.y - sel.h);
      // 选区描边(中性白,配一圈暗晕保证浅底可见) + 尺寸角标
      ctx.strokeStyle = 'rgba(0,0,0,0.35)';
      ctx.lineWidth = 4;
      ctx.strokeRect(sel.x + 1, sel.y + 1, sel.w - 2, sel.h - 2);
      ctx.strokeStyle = 'rgba(255,255,255,0.95)';
      ctx.lineWidth = 2;
      ctx.strokeRect(sel.x + 1, sel.y + 1, sel.w - 2, sel.h - 2);
      const label = `${Math.round(sel.w)} × ${Math.round(sel.h)}`;
      ctx.font = '500 22px "SF Mono", Menlo, monospace';
      const tw = ctx.measureText(label).width;
      const lx = sel.x;
      const ly = Math.max(30, sel.y - 10);
      ctx.fillStyle = 'rgba(0,0,0,0.62)';
      ctx.fillRect(lx, ly - 24, tw + 16, 32);
      ctx.fillStyle = '#fff';
      ctx.fillText(label, lx + 8, ly);
      // 八向手柄(白点描边):四角+四边中点,可拖拽改范围
      if (stage === 'annotate' && selection) {
        const rect = canvas.getBoundingClientRect();
        const k = rect.width > 0 ? canvas.width / rect.width : 2;
        const r = 4.5 * k;
        const pts: Array<[number, number]> = [
          [sel.x, sel.y], [sel.x + sel.w / 2, sel.y], [sel.x + sel.w, sel.y],
          [sel.x + sel.w, sel.y + sel.h / 2], [sel.x + sel.w, sel.y + sel.h],
          [sel.x + sel.w / 2, sel.y + sel.h], [sel.x, sel.y + sel.h], [sel.x, sel.y + sel.h / 2],
        ];
        for (const [px, py] of pts) {
          ctx.beginPath();
          ctx.arc(px, py, r, 0, Math.PI * 2);
          ctx.fillStyle = '#fff';
          ctx.fill();
          ctx.lineWidth = 1.5 * k * 0.6;
          ctx.strokeStyle = 'rgba(0,0,0,0.35)';
          ctx.stroke();
        }
      }
    } else {
      // 未选区:更轻的全屏罩,只提示"处于截图态"
      ctx.fillStyle = IDLE_MASK;
      ctx.fillRect(0, 0, canvas.width, canvas.height);
    }

    for (const shape of [...shapes, ...(draft ? [draft] : [])]) {
      drawShape(ctx, shape);
    }
    if (pendingRevealRef.current) {
      pendingRevealRef.current = false;
      const reveal = () => requestAnimationFrame(() => setOverlayVisible(true));
      if (isTauri) void screenshotAnnotateReady().finally(reveal);
      else reveal();
    }
  }, [shapes, draft, imgReady, selection, selDraft, stage]);

  const toCanvasPoint = (event: React.MouseEvent) => {
    const canvas = canvasRef.current;
    if (!canvas) return { x: 0, y: 0 };
    const rect = canvas.getBoundingClientRect();
    scaleRef.current = canvas.width / rect.width;
    return {
      x: (event.clientX - rect.left) * (canvas.width / rect.width),
      y: (event.clientY - rect.top) * (canvas.height / rect.height),
    };
  };

  const onMouseDown = (event: React.MouseEvent) => {
    const { x, y } = toCanvasPoint(event);
    if (stage === 'select') {
      setSelDraft({ x1: x, y1: y, x2: x, y2: y });
      return;
    }
    if (textEntry) return; // 输入中:blur 会先提交
    // 边框手柄优先:任何工具下都能抓手柄改范围
    if (selection) {
      const hit = 9 * (scaleRef.current || 1);
      const handle = hitHandle(x, y, selection, hit);
      if (handle) {
        resizeHandle.current = handle;
        return;
      }
    }
    if (tool === 'move') {
      // 选区内按住 = 拖动整个选区(标注跟随);选区外按下忽略。
      if (selection && x >= selection.x && x <= selection.x + selection.w
        && y >= selection.y && y <= selection.y + selection.h) {
        dragAnchor.current = { dx: x - selection.x, dy: y - selection.y };
      }
      return;
    }
    if (tool === 'text') {
      // preventDefault:阻断 mousedown 的默认聚焦转移,否则输入框闪现即消失。
      event.preventDefault();
      setTextEntry({ x, y, value: '' });
      return;
    }
    setDraft({ tool, color, x1: x, y1: y, x2: x, y2: y });
  };

  const onMouseMove = (event: React.MouseEvent) => {
    if (stage === 'select') {
      if (!selDraft) return;
      const { x, y } = toCanvasPoint(event);
      setSelDraft({ ...selDraft, x2: x, y2: y });
      return;
    }
    if (resizeHandle.current && selection) {
      const { x, y } = toCanvasPoint(event);
      const canvas = canvasRef.current;
      setSelection(resizeRect(selection, resizeHandle.current, x, y, canvas?.width ?? 0, canvas?.height ?? 0));
      return;
    }
    // 悬停手柄给缩放光标(未在拖任何东西时)
    if (stage === 'annotate' && selection && !dragAnchor.current && !draft) {
      const { x, y } = toCanvasPoint(event);
      const handle = hitHandle(x, y, selection, 9 * (scaleRef.current || 1));
      const next = handle ? HANDLE_CURSOR[handle] : null;
      if (next !== hoverCursor) setHoverCursor(next);
    }
    if (tool === 'move' && dragAnchor.current && selection) {
      const { x, y } = toCanvasPoint(event);
      const canvas = canvasRef.current;
      const maxX = (canvas?.width ?? 0) - selection.w;
      const maxY = (canvas?.height ?? 0) - selection.h;
      const nx = Math.max(0, Math.min(x - dragAnchor.current.dx, maxX));
      const ny = Math.max(0, Math.min(y - dragAnchor.current.dy, maxY));
      const shiftX = nx - selection.x;
      const shiftY = ny - selection.y;
      if (shiftX !== 0 || shiftY !== 0) {
        setSelection({ ...selection, x: nx, y: ny });
        // 已画标注跟随选区平移,保持相对位置
        setShapes(current => current.map(shape => ({
          ...shape,
          x1: shape.x1 + shiftX,
          y1: shape.y1 + shiftY,
          x2: shape.x2 + shiftX,
          y2: shape.y2 + shiftY,
        })));
      }
      return;
    }
    if (!draft) return;
    const { x, y } = toCanvasPoint(event);
    setDraft({ ...draft, x2: x, y2: y });
  };

  const onMouseUp = () => {
    if (stage === 'select') {
      if (!selDraft) return;
      const rect = normRect(selDraft.x1, selDraft.y1, selDraft.x2, selDraft.y2);
      setSelDraft(null);
      if (rect.w > 8 && rect.h > 8) {
        setSelection(rect);
        setStage('annotate');
      }
      return;
    }
    dragAnchor.current = null;
    resizeHandle.current = null;
    if (!draft) return;
    if (Math.abs(draft.x2 - draft.x1) > 4 || Math.abs(draft.y2 - draft.y1) > 4) {
      setShapes(current => [...current, draft]);
    }
    setDraft(null);
  };

  const commitText = () => {
    if (textEntry && textEntry.value.trim()) {
      setShapes(current => [
        ...current,
        { tool: 'text', color, x1: textEntry.x, y1: textEntry.y, x2: textEntry.x, y2: textEntry.y, text: textEntry.value.trim() },
      ]);
    }
    setTextEntry(null);
  };

  /** 确认:裁选区 + 标注 → PNG → 剪贴板(+可选落盘,后端做)→ 关窗。 */
  const onCopy = async () => {
    const img = imgRef.current;
    if (!img || !selection) return;
    commitText();
    requestAnimationFrame(() => {
      const out = document.createElement('canvas');
      out.width = Math.round(selection.w);
      out.height = Math.round(selection.h);
      const ctx = out.getContext('2d');
      if (!ctx) return;
      ctx.drawImage(img, selection.x, selection.y, selection.w, selection.h, 0, 0, selection.w, selection.h);
      // 标注按选区偏移重画
      ctx.translate(-selection.x, -selection.y);
      for (const shape of shapes) {
        drawShape(ctx, shape);
      }
      out.toBlob(async blob => {
        if (!blob) return;
        const buf = new Uint8Array(await blob.arrayBuffer());
        let binary = '';
        const chunk = 0x8000;
        for (let i = 0; i < buf.length; i += chunk) {
          binary += String.fromCharCode(...buf.subarray(i, i + chunk));
        }
        try {
          await screenshotCopyAnnotated(btoa(binary));
          setCopied(true);
          window.setTimeout(closeWindow, 500);
        } catch (error) {
          console.error('[annotate] copy failed', error);
        }
      }, 'image/png');
    });
  };
  onCopyRef.current = () => void onCopy();

  // 键盘:Esc 放弃(输入中先关输入);Enter 确认;⌘Z 撤销
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        if (textEntry) setTextEntry(null);
        else closeWindow();
      }
      if (event.key === 'Enter' && !textEntry && stage === 'annotate') {
        event.preventDefault();
        onCopyRef.current();
      }
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'z') {
        event.preventDefault();
        setShapes(current => current.slice(0, -1));
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [closeWindow, textEntry, stage]);

  // 工具条位置:贴选区下缘(CSS 像素),越界翻到选区上缘/屏内收敛
  const toolbarPos = (() => {
    if (stage !== 'annotate' || !selection) return null;
    const scale = scaleRef.current || 1;
    const cssX = selection.x / scale;
    const cssY = (selection.y + selection.h) / scale + 10;
    const width = 340;
    const left = Math.max(8, Math.min(cssX, window.innerWidth - width - 8));
    const top = cssY + 44 > window.innerHeight
      ? Math.max(8, selection.y / scale - 54)
      : cssY;
    return { left, top };
  })();

  const toolBtnStyle = (active: boolean): React.CSSProperties => ({
    width: 30,
    height: 30,
    display: 'inline-flex',
    alignItems: 'center',
    justifyContent: 'center',
    padding: 0,
    borderRadius: 999,
    border: 0,
    // 主题 token:纸面上的墨色图标,选中态走 accent(与主 app 按钮同语言)
    background: active ? 'var(--ol-blue)' : 'transparent',
    color: active ? 'var(--ol-white)' : 'var(--ol-ink-2)',
    cursor: 'default',
  });

  return (
    <div
      style={{
        position: 'fixed',
        inset: 0,
        overflow: 'hidden',
        background: 'transparent',
        opacity: overlayVisible ? 1 : 0,
        transition: 'opacity 140ms ease-out',
        willChange: 'opacity',
        fontFamily: 'var(--ol-font-sans)',
        cursor: stage === 'select' ? 'crosshair' : 'default',
      }}
    >
      {imgReady && (
        <canvas
          ref={canvasRef}
          onMouseDown={onMouseDown}
          onMouseMove={onMouseMove}
          onMouseUp={onMouseUp}
          onMouseLeave={onMouseUp}
          onDoubleClick={() => {
            // 微信习惯:冻结区双击 = 确认复制并关闭。
            // 文字工具下双击的第一下 mousedown 会开一个空输入框——
            // 空的直接丢弃并确认;已输入内容的先提交不确认(避免误关)。
            if (stage !== 'annotate') return;
            if (textEntry) {
              if (textEntry.value.trim()) {
                commitText();
                return;
              }
              setTextEntry(null);
            }
            void onCopy();
          }}
          style={{ width: '100vw', height: '100vh', display: 'block', cursor: hoverCursor ?? (stage === 'annotate' ? (tool === 'move' ? 'move' : tool === 'text' ? 'text' : 'crosshair') : undefined) }}
        />
      )}

      {/* 选区阶段提示 */}
      {imgReady && stage === 'select' && !selDraft && (
        <div
          style={{
            position: 'fixed',
            top: 18,
            left: '50%',
            transform: 'translateX(-50%)',
            padding: '7px 16px',
            borderRadius: 999,
            background: 'rgba(0,0,0,0.46)',
            color: 'rgba(255,255,255,0.92)',
            fontSize: 13,
            pointerEvents: 'none',
          }}
        >
          {t('annotate.selectHint')}
        </div>
      )}

      {/* 标注工具条:贴着选区 */}
      {toolbarPos && (
        <div
          style={{
            position: 'fixed',
            left: toolbarPos.left,
            top: toolbarPos.top,
            display: 'flex',
            alignItems: 'center',
            gap: 8,
            padding: '8px 12px',
            borderRadius: 999,
            // 与胶囊同源的纸面磨砂语言(白底/细环/内高光),不做独立黑设计
            background: 'rgba(255, 255, 255, 0.88)',
            backdropFilter: 'blur(28px) saturate(180%)',
            WebkitBackdropFilter: 'blur(28px) saturate(180%)',
            border: '1px solid rgba(255, 255, 255, 0.55)',
            boxShadow: '0 18px 50px -10px rgba(0, 0, 0, 0.28), 0 0 0 0.5px rgba(0, 0, 0, 0.08), inset 0 0.5px 0 rgba(255, 255, 255, 0.55)',
            fontFamily: 'var(--ol-font-sans)',
          }}
        >
          <Tip label={t('annotate.move')}><button type="button" style={toolBtnStyle(tool === 'move')} onClick={() => setTool('move')}><ToolIcon name="move" /></button></Tip>
          <Tip label={t('annotate.rect')}><button type="button" style={toolBtnStyle(tool === 'rect')} onClick={() => setTool('rect')}><ToolIcon name="rect" /></button></Tip>
          <Tip label={t('annotate.arrow')}><button type="button" style={toolBtnStyle(tool === 'arrow')} onClick={() => setTool('arrow')}><ToolIcon name="arrow" /></button></Tip>
          <Tip label={t('annotate.text')}><button type="button" style={toolBtnStyle(tool === 'text')} onClick={() => setTool('text')}><ToolIcon name="text" /></button></Tip>
          <span style={{ width: 1, height: 18, background: 'var(--ol-line)', margin: '0 3px' }} />
          {/* 颜色收敛:单个当前色点,点击在三色间循环(不铺彩色块) */}
          <Tip label={t('annotate.color')}>
            <button
              type="button"
              onClick={() => setColor(COLORS[(COLORS.indexOf(color) + 1) % COLORS.length])}
              style={{ ...toolBtnStyle(false), background: 'transparent' }}
            >
              <span aria-hidden style={{ width: 12, height: 12, borderRadius: 999, background: color, boxShadow: '0 0 0 1.5px rgba(0,0,0,0.10)' }} />
            </button>
          </Tip>
          <Tip label={t('annotate.undo')}>
            <button type="button" style={{ ...toolBtnStyle(false), opacity: shapes.length === 0 ? 0.32 : 1 }} onClick={() => setShapes(current => current.slice(0, -1))} disabled={shapes.length === 0}>
              <ToolIcon name="undo" />
            </button>
          </Tip>
          <span style={{ width: 1, height: 18, background: 'var(--ol-line)', margin: '0 3px' }} />
          <Tip label={copied ? t('annotate.copied') : t('annotate.copy')}>
            <button
              type="button"
              onClick={() => void onCopy()}
              style={{
                ...toolBtnStyle(true),
                background: copied ? 'var(--ol-ok)' : 'var(--ol-blue)',
                width: 34,
              }}
            >
              <ToolIcon name="check" />
            </button>
          </Tip>
        </div>
      )}

      {/* 文字输入:落点处内联 */}
      {textEntry && (
        <input
          ref={node => {
            // 挂载后下一帧聚焦:躲开本次点击的原生焦点处理。
            if (node) requestAnimationFrame(() => node.focus());
          }}
          value={textEntry.value}
          onChange={event => setTextEntry({ ...textEntry, value: event.target.value })}
          onKeyDown={event => {
            if (event.key === 'Enter') commitText();
            event.stopPropagation();
          }}
          onBlur={commitText}
          placeholder={t('annotate.textPlaceholder')}
          style={{
            position: 'fixed',
            left: textEntry.x / (scaleRef.current || 1),
            top: textEntry.y / (scaleRef.current || 1) - 30,
            border: `1.5px solid ${color}`,
            borderRadius: 6,
            padding: '4px 9px',
            fontSize: 14,
            fontFamily: 'inherit',
            background: 'rgba(255,255,255,0.96)',
            color: '#1c1917',
            outline: 'none',
            minWidth: 140,
          }}
        />
      )}
    </div>
  );
}

/** 悬停小提示:胶囊同源纸面语言(墨底白字小气泡,上方居中)。 */
function Tip({ label, children }: { label: string; children: React.ReactNode }) {
  const [show, setShow] = useState(false);
  const timer = useRef<number | null>(null);
  return (
    <span
      style={{ position: 'relative', display: 'inline-flex' }}
      onMouseEnter={() => {
        timer.current = window.setTimeout(() => setShow(true), 350);
      }}
      onMouseLeave={() => {
        if (timer.current !== null) window.clearTimeout(timer.current);
        timer.current = null;
        setShow(false);
      }}
    >
      {children}
      {show && (
        <span
          style={{
            position: 'absolute',
            bottom: 'calc(100% + 7px)',
            left: '50%',
            transform: 'translateX(-50%)',
            padding: '3px 9px',
            borderRadius: 6,
            background: 'var(--ol-ink)',
            color: 'var(--ol-white)',
            fontSize: 11,
            whiteSpace: 'nowrap',
            pointerEvents: 'none',
            boxShadow: '0 4px 12px rgba(0,0,0,0.18)',
          }}
        >
          {label}
        </span>
      )}
    </span>
  );
}

/** 工具条线条图标:单色 stroke,16px。干净克制,不搞彩色块。 */
function ToolIcon({ name }: { name: 'move' | 'rect' | 'arrow' | 'text' | 'undo' | 'check' }) {
  const paths: Record<string, string> = {
    move: 'M8 1v14M1 8h14M8 1 5.5 3.5M8 1l2.5 2.5M8 15l-2.5-2.5M8 15l2.5-2.5M1 8l2.5-2.5M1 8l2.5 2.5M15 8l-2.5-2.5M15 8l-2.5 2.5',
    rect: 'M2.5 3.5h11v9h-11z',
    arrow: 'M2.5 13.5 13 3M13 3H6.6M13 3v6.4',
    text: 'M3 3.5h10M8 3.5V13',
    undo: 'M6.5 3 3 6.5 6.5 10M3 6.5h7a3.5 3.5 0 0 1 0 7H8',
    check: 'M2.5 8.5 6.5 12.5 13.5 4',
  };
  return (
    <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      <path d={paths[name]} />
    </svg>
  );
}
