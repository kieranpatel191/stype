import React from "react";
import ReactDOM from "react-dom/client";
import { App } from "./App";
import i18n from "./i18n"; // 副作用：触发 i18next init
import "./styles/tokens.css";
import "./styles/global.css";
import { readTheme, applyTheme } from "./lib/theme";

// 首帧前挂载外观主题,避免 token 闪切。
applyTheme(readTheme());

const params = new URLSearchParams(window.location.search);
const windowKind = params.get("window");
const currentWindowKind = windowKind ?? "main";
const isCapsule = windowKind === "capsule";
const isQa = windowKind === "qa";
const isAssistant = windowKind === "assistant";
const isPanel = windowKind === "panel";
const isAnnotate = windowKind === "annotate";

document.documentElement.dataset.olWindow = currentWindowKind;
document.body.dataset.olWindow = currentWindowKind;

const root = ReactDOM.createRoot(document.getElementById("root")!);
let didRender = false;

const frontendStartupProbe = async (stage: string, detail?: string) => {
  if (globalThis.window === undefined || !("__TAURI_INTERNALS__" in window)) return;
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("frontend_startup_probe", { stage, detail });
  } catch (error) {
    console.warn("[startup] frontend probe failed", error);
  }
};

void frontendStartupProbe("module-loaded", `window=${windowKind ?? "main"}`);

window.addEventListener("error", event => {
  const detail = `${event.message || "unknown"} @ ${event.filename || "unknown"}:${event.lineno ?? 0}:${event.colno ?? 0}`;
  void frontendStartupProbe("window-error", detail);
});

window.addEventListener("unhandledrejection", event => {
  const reason = event.reason instanceof Error
    ? `${event.reason.name}: ${event.reason.message}`
    : String(event.reason ?? "unknown");
  void frontendStartupProbe("unhandled-rejection", reason);
});

const renderApp = () => {
  if (didRender) return;
  didRender = true;
  void frontendStartupProbe("render-app", `window=${windowKind ?? "main"}`);
  root.render(
    <React.StrictMode>
      <StartupErrorBoundary>
        <App
          isCapsule={isCapsule}
          isQa={isQa}
          isAssistant={isAssistant}
          isPanel={isPanel}
          isAnnotate={isAnnotate}
        />
      </StartupErrorBoundary>
    </React.StrictMode>,
  );
  window.setTimeout(() => {
    void frontendStartupProbe("render-tick", `window=${windowKind ?? "main"}`);
  }, 0);
};

class StartupErrorBoundary extends React.Component<
  { children: React.ReactNode },
  { error: Error | null }
> {
  state: { error: Error | null } = { error: null };

  static getDerivedStateFromError(error: Error) {
    return { error };
  }

  componentDidCatch(error: Error, info: React.ErrorInfo) {
    const stack = (info.componentStack ?? "").replace(/\s+/g, " ").slice(0, 180);
    void frontendStartupProbe("react-error", `${error.name}: ${error.message}; ${stack}`);
  }

  render() {
    if (!this.state.error) return this.props.children;
    return (
      <div style={{
        minHeight: "100vh",
        display: "grid",
        placeItems: "center",
        background: "#fff7ed",
        color: "#7c2d12",
        fontFamily: "-apple-system, BlinkMacSystemFont, 'PingFang SC', sans-serif",
        padding: 24,
      }}>
        <div style={{
          maxWidth: 520,
          background: "rgba(255,255,255,0.88)",
          border: "1px solid rgba(124,45,18,0.16)",
          borderRadius: 14,
          boxShadow: "0 20px 60px -30px rgba(124,45,18,0.35)",
          padding: 20,
        }}>
          <div style={{ fontSize: 16, fontWeight: 700, marginBottom: 8 }}>Stype 启动遇到问题</div>
          <div style={{ fontSize: 13, lineHeight: 1.65 }}>
            前端错误已经写入 OpenLess 日志。请保留这个窗口，方便继续排查。
          </div>
          <pre style={{
            margin: "14px 0 0",
            whiteSpace: "pre-wrap",
            wordBreak: "break-word",
            fontSize: 12,
            lineHeight: 1.5,
            color: "#9a3412",
          }}>{this.state.error.message}</pre>
        </div>
      </div>
    );
  }
}

// i18n 必须就绪后才能渲染：否则首次渲染拿到的 t() 返回 key 字面量。
// react-i18next useSuspense=false 时不会自动等，只有事件触发后重渲染才能拿到译文。
if (i18n.isInitialized) {
  void frontendStartupProbe("i18n-ready-sync");
  renderApp();
} else {
  void frontendStartupProbe("i18n-waiting");
  const onInitialized = () => {
    i18n.off("initialized", onInitialized);
    void frontendStartupProbe("i18n-initialized-event");
    renderApp();
  };
  i18n.on("initialized", onInitialized);
  window.setTimeout(() => {
    if (didRender) return;
    console.warn("[startup] i18n init timeout; rendering app to avoid a blank window");
    i18n.off("initialized", onInitialized);
    void frontendStartupProbe("i18n-timeout-fallback");
    renderApp();
  }, 1000);
}
