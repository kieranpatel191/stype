// TypeScript mirror of src-tauri/src/types.rs.
// All keys are camelCase (Rust serializes with #[serde(rename_all = "camelCase")]).
// PolishMode is an exception — Rust uses lowercase serialization.

export type PolishMode = 'raw' | 'light' | 'structured' | 'formal';

export type InsertStatus = 'inserted' | 'pasteSent' | 'copiedFallback' | 'failed';

export interface DictationLatency {
  micReadyMs?: number | null;
  asrFirstPartialMs?: number | null;
  firstVisiblePreviewMs?: number | null;
  asrReadyMs?: number | null;
  asrFinalMs?: number | null;
  sceneRouteMs?: number | null;
  correctionMs?: number | null;
  llmFirstTokenMs?: number | null;
  llmDoneMs?: number | null;
  firstInsertMs?: number | null;
  insertDoneMs?: number | null;
  totalMs?: number | null;
  streamGuardReason?: string | null;
  correctionOutcome?: string | null;
  fastBypassReason?: string | null;
  cachedPromptTokens?: number | null;
}

export interface PersonalTermCorrection {
  from: string;
  to: string;
  phrase: string;
  appMatchers?: string[];
}

export type StylePackKind = 'builtin' | 'imported';

export interface StylePackSessionSnapshot {
  id: string;
  name: string;
  kind: StylePackKind;
  baseMode: PolishMode;
  expertProfileKind?: ExpertProfileKind | null;
  outputLengthLevel?: number | null;
  tags?: string[];
}

export type SceneRecognitionMode = 'off' | 'suggest' | 'auto';
export type SceneRecognitionRuleMode = 'followGlobal' | 'off' | 'suggest' | 'auto';

export interface SceneRecognitionRule {
  id: string;
  label: string;
  enabled: boolean;
  mode: SceneRecognitionRuleMode;
  stylePackId: string;
  appMatchers: string[];
  triggerPhrases: string[];
  excludePhrases: string[];
  minConfidence: number;
}

export interface SceneRecognitionPrefs {
  globalMode: SceneRecognitionMode;
  rules: SceneRecognitionRule[];
  useWindowTitle: boolean;
}

export interface SceneRecognitionRouteSnapshot {
  mode: SceneRecognitionMode;
  baseStylePackId: string;
  selectedStylePackId: string;
  selectedStylePackName: string;
  matchedRuleId?: string | null;
  applied: boolean;
  suggested: boolean;
  confidence: number;
  reasons: string[];
  latencyMs: number;
}

export interface ContextUsageSnapshot {
  usedAppContext: boolean;
  usedSelection: boolean;
  usedClipboard: boolean;
  usedHistoryContext: boolean;
  usedPersonalTerms: boolean;
  usedStylePack: boolean;
  usedSceneRecognition?: boolean;
  usedStyleMemory?: boolean;
}

export interface ContextEvidenceSnapshot {
  historyTurnCount: number;
  historyWindowMinutes: number;
  matchedTermCount: number;
  appliedCorrectionCount: number;
  appliedStyleMemoryCount?: number;
}

export interface DictationResultCardPayload {
  sessionId: string;
  createdAt: string;
  finalTextPreview: string;
  stylePack?: StylePackSessionSnapshot | null;
  stylePackFormatValidation?: StylePackFormatValidationResult | null;
  appName?: string | null;
  appBundleId?: string | null;
  insertStatus: InsertStatus;
  errorCode?: string | null;
  latency?: DictationLatency | null;
  personalTermCorrectionCount: number;
  contextUsage: ContextUsageSnapshot;
  contextEvidence: ContextEvidenceSnapshot;
  sceneRecognitionRoute?: SceneRecognitionRouteSnapshot | null;
}

export type RepolishStrategy = 'currentStylePack' | 'originalStylePack';

export interface DictationSession {
  id: string;
  createdAt: string; // ISO-8601
  rawTranscript: string;
  finalText: string;
  mode: PolishMode;
  appBundleId: string | null;
  appName: string | null;
  windowTitle?: string | null;
  appProfileId?: string | null;
  appProfileLabel?: string | null;
  insertStatus: InsertStatus;
  errorCode: string | null;
  durationMs: number | null;
  latency?: DictationLatency | null;
  stylePack?: StylePackSessionSnapshot | null;
  stylePackFormatValidation?: StylePackFormatValidationResult | null;
  contextUsage?: ContextUsageSnapshot | null;
  contextEvidence?: ContextEvidenceSnapshot | null;
  sceneRecognitionRoute?: SceneRecognitionRouteSnapshot | null;
  dictionaryEntryCount: number | null;
  personalTermCorrectionCount?: number | null;
  personalTermCorrections?: PersonalTermCorrection[] | null;
}

export interface StylePackFormatValidationResult {
  validatorId: string;
  requiredHeadings: string[];
  missingHeadings: string[];
  passed: boolean;
  repairApplied?: boolean;
  repairedHeadings?: string[];
}

export type TermPriority = 'normal' | 'high';

export interface DictionaryEntry {
  id: string;
  phrase: string;
  note: string | null;
  pronunciationAliases?: string[];
  wrongTranscripts?: string[];
  appMatchers?: string[];
  priority?: TermPriority;
  enabled: boolean;
  hits: number;
  createdAt: string;
}

export interface CorrectionRule {
  id: string;
  pattern: string;
  replacement: string;
  enabled: boolean;
  createdAt: string;
}

export interface Snippet {
  id: string;
  name: string;
  triggerPhrases: string[];
  body: string;
  appMatchers: string[];
  enabled: boolean;
  requiresConfirmation: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface SnippetMatch {
  snippet: Snippet;
  triggerPhrase: string;
  requiresConfirmation: boolean;
}

export interface SnippetConfirmationPayload {
  id: string;
  createdAt: string;
  rawPreview: string;
  snippet: Snippet;
  triggerPhrase: string;
  requiresConfirmation: boolean;
}

export interface SnippetConfirmationResolvedPayload {
  id: string;
  status: 'confirmed' | 'dismissed';
}

export interface SnippetDraft {
  name: string;
  triggerPhrases: string[];
  body: string;
  appMatchers: string[];
  requiresConfirmation: boolean;
}

export interface StyleMemoryScopedSummary {
  id: string;
  label: string;
  summary: string;
}

/** 「语音叮嘱」LLM 整理出的候选条目;确认前不落库。 */
export interface StyleMemoryCandidate {
  kind: 'habit' | 'blocked' | 'replacement';
  text: string;
  scopeApp?: string | null;
  wrong?: string | null;
  right?: string | null;
}

export interface StyleMemoryProfile {
  enabled: boolean;
  globalSummary: string;
  appSummaries: StyleMemoryScopedSummary[];
  stylePackSummaries: StyleMemoryScopedSummary[];
  blockedExpressions: string[];
  updatedAt: string;
}

export type RecommendationKind =
  | 'reuseLastResult'
  | 'createSnippet'
  | 'styleMemory'
  | 'translationTarget'
  | 'historyReinsert'
  | 'expertPackSuggestion';

export type RecommendationStatus = 'new' | 'accepted' | 'dismissed' | 'ignored' | 'expired';

export interface RecommendationEvidence {
  count: number;
  windowDays: number;
  apps: string[];
  sourceTypes: string[];
}

export interface RecommendationCandidate {
  id: string;
  kind: RecommendationKind;
  title: string;
  reasonSummary: string;
  sourceEvidence: RecommendationEvidence;
  confidence: number;
  suggestedAction: string;
  safetySummary: string;
  status: RecommendationStatus;
  expiresAt: string;
  draftSnippet?: SnippetDraft;
}

export interface VocabPreset {
  id: string;
  name: string;
  phrases: string[];
}

export interface VocabPresetStore {
  custom: VocabPreset[];
  overrides: VocabPreset[];
  disabledBuiltinPresetIds: string[];
}

export type HotkeyTrigger =
  | 'rightOption'
  | 'leftOption'
  | 'rightControl'
  | 'leftControl'
  | 'rightCommand'
  | 'fn'
  | 'rightAlt'
  | 'mouseMiddle'
  | 'mouseBack'
  | 'mouseForward'
  | 'custom';

export type LiveTranscriptMode = 'smart' | 'always' | 'off';
export type RealtimeOutputMode = 'directCursor' | 'capsulePreview';

export interface WebCitation {
  title: string;
  domain: string;
  url: string;
  snippet: string;
}

export type HotkeyMode = 'toggle' | 'hold' | 'doubleClick' | 'tapOrHold';

export interface HotkeyKey {
  code: string;
}

export interface HotkeyBinding {
  trigger: HotkeyTrigger;
  mode: HotkeyMode;
  keys?: HotkeyKey[] | null;
}

export type HotkeyAdapterKind = 'macEventTap' | 'windowsLowLevel' | 'rdev';

export interface HotkeyCapability {
  adapter: HotkeyAdapterKind;
  availableTriggers: HotkeyTrigger[];
  requiresAccessibilityPermission: boolean;
  supportsModifierOnlyTrigger: boolean;
  supportsSideSpecificModifiers: boolean;
  explicitFallbackAvailable: boolean;
  statusHint: string | null;
}

export interface HotkeyInstallError {
  code: string;
  message: string;
}

export type HotkeyStatusState = 'starting' | 'installed' | 'failed';

export interface HotkeyStatus {
  adapter: HotkeyAdapterKind;
  state: HotkeyStatusState;
  message: string | null;
  lastError: HotkeyInstallError | null;
}

export interface ShortcutBinding {
  /** 主键，例如 "D" / "Space" / "F1" / "RightOption" / "Shift" */
  primary: string;
  /** 修饰符列表，元素小写："cmd" | "shift" | "alt" | "ctrl"。 */
  modifiers: string[];
}

/** 划词语音问答快捷键绑定。null 表示未启用。详见 issue #118。 */
export type QaHotkeyBinding = ShortcutBinding;

/** 自定义录音组合键绑定。当 hotkey.trigger == 'custom' 时使用。 */
export type ComboBinding = ShortcutBinding;

/** 模拟粘贴时按下的快捷键。仅 Windows/Linux 生效；macOS 走 AX 直写。
 *  - ctrlV       : 标准粘贴（默认；大多数编辑器、浏览器、IDE）
 *  - ctrlShiftV  : kitty / alacritty / wezterm / gnome-terminal / foot 等终端
 *  - shiftInsert : xterm / urxvt 等老派 X11 终端
 *  详见 issue #360。 */
export type PasteShortcut = 'ctrlV' | 'ctrlShiftV' | 'shiftInsert';

export type WindowsImeInstallState =
  | 'installed'
  | 'notInstalled'
  | 'registrationBroken'
  | 'notWindows';

export interface WindowsImeStatus {
  state: WindowsImeInstallState;
  usingTsfBackend: boolean;
  message: string;
  dllPath: string | null;
}

/** Auto-update 渠道偏好。stable = 跟正式版（默认）；beta = Settings 里多一个
 *  手动下载 Beta 的入口。不影响 plugin-updater 的自动检查路径。 */
export type UpdateChannel = 'stable' | 'beta';

export interface CustomStylePrompts {
  raw: string;
  light: string;
  structured: string;
  formal: string;
}

export interface StyleSystemPrompts {
  raw: string;
  light: string;
  structured: string;
  formal: string;
}

export interface StylePackExample {
  title?: string | null;
  input: string;
  output: string;
}

export type ExpertProfileKind = 'taskGenerator' | 'humanExpression' | 'hybrid';

export interface ExpertProfile {
  kind: ExpertProfileKind;
  roleIdentity: string;
  useCases: string[];
  userPhrases: string[];
  outputGoal: string;
  outputLengthLevel: number;
  voicePersonality: string;
  outputStructure: string[];
  guardrails: string[];
  examples: StylePackExample[];
  triggerSuggestions: string[];
}

export interface StylePack {
  id: string;
  name: string;
  description: string;
  author?: string | null;
  version: string;
  kind: StylePackKind;
  baseMode: PolishMode;
  prompt: string;
  appProfileIds?: string[];
  toneInstruction?: string | null;
  formatInstruction?: string | null;
  expertProfile?: ExpertProfile | null;
  examples: StylePackExample[];
  tags: string[];
  iconPath?: string | null;
  createdAt?: string | null;
  updatedAt?: string | null;
  enabled: boolean;
  active: boolean;
  recommendedModel?: string | null;
  compatibleAppVersion?: string | null;
}

export interface StylePackRuntimeDiagnostics {
  packId: string;
  packName: string;
  packPrompt: string;
  packPromptChars: number;
  contextPremise: string;
  contextPremiseChars: number;
  hotwordBlock: string;
  hotwordBlockChars: number;
  historyInstruction: string;
  historyInstructionChars: number;
  singleTurnPrompt: string;
  singleTurnPromptChars: number;
  multiTurnPrompt: string;
  multiTurnPromptChars: number;
  workingLanguages: string[];
  hotwords: string[];
  contextWindowMinutes: number;
  includesContextPremise: boolean;
  includesHotwordBlock: boolean;
  includesHistoryInstruction: boolean;
  previewOmitsFrontApp: boolean;
}

export interface UserPreferences {
  hotkey: HotkeyBinding;
  dictationHotkey: ShortcutBinding;
  defaultMode: PolishMode;
  enabledModes: PolishMode[];
  activeStylePackId: string;
  styleSystemPrompts: StyleSystemPrompts;
  customStylePrompts: CustomStylePrompts;
  removedBuiltinStylePackIds: string[];
  recentStylePackIds?: string[];
  /** 场景识别规则；只决定单次听写的 effective style pack，不覆盖 activeStylePackId。 */
  sceneRecognition: SceneRecognitionPrefs;
  launchAtLogin: boolean;
  showCapsule: boolean;
  /** 录音胶囊可见时，显示流式 ASR 返回的实时原始识别字幕。旧配置默认开启。 */
  showLiveTranscript?: boolean;
  /** 录音期间临时静音系统输出，停止/取消/出错后恢复原静音状态。 */
  muteDuringRecording: boolean;
  /** 录音输入设备名称。空字符串 = 使用系统默认麦克风。 */
  microphoneDeviceName: string;
  activeAsrProvider: string;
  activeLlmProvider: string;
  /** LLM 思考模式开关。默认关闭，保持既有尽量关闭思考的行为。详见 issue #402。 */
  llmThinkingEnabled: boolean;
  /** 仅 Windows/Linux：粘贴成功后是否恢复用户原剪贴板。默认 true。详见 issue #111。 */
  restoreClipboardAfterPaste: boolean;
  /** 仅 Windows/Linux：模拟粘贴时按下的快捷键。详见 issue #360：kitty/alacritty
   *  等终端只接受 Ctrl+Shift+V，硬编码 Ctrl+V 会被吞掉，听写文本只剩在剪贴板里。
   *  macOS 走 AX 直写不受影响。默认 'ctrlV' 与历史行为一致。 */
  pasteShortcut: PasteShortcut;
  /** Windows：TSF 失败后是否允许 SendInput / 粘贴类非 TSF 兜底。关闭后可验证是否真实 TSF 上屏。 */
  allowNonTsfInsertionFallback: boolean;
  /** 用户的工作语言（多选，原生名）；作为前提注入 LLM polish/translate prompt 头部。 */
  workingLanguages: string[];
  /** 翻译模式目标语言（单选，原生名）；空串 = 不启用 Shift 翻译。详见 issue #4。 */
  translationTargetLanguage: string;
  /** 中文输出字形偏好：由界面语言（简/繁）自动同步，不单独暴露设置项。 */
  chineseScriptPreference: 'auto' | 'simplified' | 'traditional';
  /** 最终输出语言偏好：由界面语言自动同步，不单独暴露设置项。 */
  outputLanguagePreference: 'auto' | 'zhCn' | 'zhTw' | 'en' | 'ja' | 'ko';
  /** 划词语音问答快捷键。null = 未启用。详见 issue #118。 */
  qaHotkey: QaHotkeyBinding | null;
  /** 发音音色提供方:'volcengine'(豆包大模型 TTS)| 'system'(本机 say)。 */
  ttsProvider: string;
  /** 朗读快捷键(默认 ⌘3)。 */
  readAloudHotkey: ShortcutBinding;
  /** 语音助手快捷键。null = 未绑定。 */
  assistantHotkey: ShortcutBinding | null;
  /** 语音助手热键触发方式：按住式或切换式。 */
  assistantHotkeyMode: 'hold' | 'toggle';
  assistantModelId: string;
  assistantCustomBaseUrl: string;
  assistantExpertModelId: string;
  assistantExpertMode: boolean;
  assistantAuxModelId: string;
  assistantAutoSpeak: boolean;
  assistantResetMinutes: number;
  assistantCloudTts: boolean;
  screenshotAreaHotkey: ShortcutBinding;
  screenshotFullHotkey: ShortcutBinding;
  screenshotSaveDir: string;
  /** 朗读语速(0.5-2.0)。 */
  ttsSpeed: number;
  /** 豆包 TTS 音色名(speaker)。 */
  ttsVoice: string;
  /** 是否把 Q&A 历史写到本地存档。详见 issue #118。 */
  qaSaveHistory: boolean;
  /** 自定义录音组合键。当 hotkey.trigger == 'custom' 时使用。null = 未设置。 */
  customComboHotkey: ComboBinding | null;
  /** 录音中触发翻译的全局快捷键。默认 Shift。 */
  translationHotkey: ShortcutBinding;
  /** 切换到上一个润色风格的全局快捷键。 */
  switchStyleHotkey: ShortcutBinding;
  /** 打开 Stype 主窗口的全局快捷键。 */
  openAppHotkey: ShortcutBinding;
  /** 在自动识别和关闭之间切换的全局快捷键。 */
  sceneRecognitionHotkey: ShortcutBinding;
  /** 当前专家包输出倾向临时调短的全局快捷键。 */
  outputLengthShorterHotkey: ShortcutBinding;
  /** 当前专家包输出倾向临时调长的全局快捷键。 */
  outputLengthLongerHotkey: ShortcutBinding;
  /** 直接指定下一次专家包输出长短 1-7 档的全局快捷键。 */
  outputLengthLevelHotkeys: ShortcutBinding[];
  /** 把最近一次成功结果重新插入当前光标的全局快捷键。 */
  pasteLastResultHotkey: ShortcutBinding;
  /** 采纳最近一次场景识别建议并用推荐专家包重写插入。 */
  acceptSceneSuggestionHotkey: ShortcutBinding;
  /** 切回原文模式并把最近一次听写原文重新输出。 */
  rawModeHotkey: ShortcutBinding;
  /** 独立 ✦ AI 指令 / 选区原位改写快捷键（默认 ⌘2 / Ctrl+2；与四合一双按主键并存）。 */
  aiCommandHotkey?: ShortcutBinding;
  /** 听写结束后是否用 ASR 文本做本地 Snippets 触发检测。默认关闭。 */
  snippetsAfterDictationEnabled: boolean;
  /** 本地 Qwen3-ASR 当前激活的模型 id。仅在 activeAsrProvider === 'local-qwen3' 时有意义。 */
  localAsrActiveModel: string;
  /** 本地模型下载源镜像（'huggingface' / 'hf-mirror'）。 */
  localAsrMirror: string;
  /** 本地 ASR 引擎在内存中的保留时长（秒）。0 = 说完话即释放；
   *  300 = 默认 5 分钟；86400 ≈ 不释放（保持加载）。 */
  localAsrKeepLoadedSecs: number;
  /** Windows Foundry Local Whisper 当前激活的模型 alias。 */
  foundryLocalAsrModel: string;
  /** Windows Foundry Local native runtime 下载源。 */
  foundryLocalRuntimeSource: string;
  /** Windows Foundry Local Whisper 语言 hint。空字符串表示自动检测。 */
  foundryLocalAsrLanguageHint: string;
  /** Windows Foundry Local Whisper 模型在 runtime 中保持加载的秒数。 */
  foundryLocalAsrKeepLoadedSecs: number;
  /** 历史记录保留天数。0 = 不按时间清理（仍受 200 条上限）。默认 7。 */
  historyRetentionDays: number;
  /** 对话感知 polish 上下文窗口（分钟）。0 = 关闭。默认 5。详见 PR-A。 */
  polishContextWindowMinutes: number;
  /** 启动时静默运行（不弹主窗口）。Windows 开机自启场景常用——只想要后台 + 托盘，
   *  不想被主窗口打扰。开后所有启动路径都不弹窗，从菜单栏 / 托盘进入主窗口。默认 false。 */
  startMinimized: boolean;
  /** 自动更新渠道。'stable'（默认）= plugin-updater 仅检查正式版；
   *  'beta' = Settings → About 出现手动下载 Beta 的入口。 */
  updateChannel: UpdateChannel;
  /** 启动时静默检查新版本并在底栏提示。关闭后完全静默不打扰，仍保留手动检查更新。默认 true。 */
  autoCheckUpdates: boolean;
  /** 流式输入：润色 SSE 一边到达一边逐字模拟键盘事件输出到当前焦点。开启后用户感知到
   *  的处理时延显著降低。v1 限定 macOS + OpenAI-compatible provider，其他配置自动回落
   *  到原一次性插入。默认 false 与历史行为一致。 */
  streamingInsert: boolean;
  /** 流式输入成功后是否把最终润色文本写回剪贴板。开启后 Cmd+V 还能重复粘贴该次输出，
   *  与一次性路径行为对齐。默认 true。 */
  streamingInsertSaveClipboard: boolean;
  /** 托盘左键是否弹出自绘快捷面板。false = 旧行为：左键直接打开主窗口。默认 true。
   *  右键始终是原生托盘菜单，不受此开关影响。 */
  trayLeftClickOpensPanel: boolean;
  shortUtteranceBypass?: boolean;
  shortUtteranceMaxChars?: number;
  liveClipboardContextEnabled?: boolean;
  postInsertEditLearningEnabled?: boolean;
  macosAxDirectInsertEnabled?: boolean;
  capsuleMonitorPolicy?: CapsuleMonitorPolicy;
  inlineMetaCommandsEnabled?: boolean;
  semanticTruthLockEnabled?: boolean;
  audioVaultEnabled?: boolean;
  warmStreamHoldSecs?: number;
  phoneticLexiconEnabled?: boolean;
  workspaceSymbolRadarEnabled?: boolean;
  autoSendEnterApps?: string[];
  privacyAirGap?: PrivacyAirGapConfig;
  exclusiveHotkeyTakeover?: boolean;
  v2OmniHotkeyInitialized?: boolean;
  truthLockPolicy?: TruthLockPolicy;
  phoneticFuzzyEnabled?: boolean;
  workspaceSymbolRoots?: string[];
  localAsrAutoFailover?: boolean;
  localAsrTwoPassSynergy?: boolean;
  localAsrContextAware?: boolean;
  localAsrFastVadSegment?: boolean;
  surgicalDiffPreviewEnabled?: boolean;
  whisperModeAgcEnabled?: boolean;
  ambientHostAdaptationEnabled?: boolean;
  liveTranscriptMode?: LiveTranscriptMode;
  realtimeOutputMode?: RealtimeOutputMode;
}

export type SurgicalDiffKind = 'equal' | 'delete' | 'insert';

export interface SurgicalDiffSpan {
  kind: SurgicalDiffKind;
  text: string;
}

export interface SurgicalDiffPreview {
  spans: SurgicalDiffSpan[];
  deletedChars: number;
  insertedChars: number;
  unchangedChars: number;
}

export type CapsuleMorphPayload =
  | { kind: 'none' }
  | {
      kind: 'surgicalDiff';
      sessionId: string;
      instruction: string;
      originalText: string;
      proposedText: string;
      diff: SurgicalDiffPreview;
    }
  | {
      kind: 'commandCard';
      sessionId: string;
      instruction: string;
      outputText: string;
      citations: WebCitation[];
    }
  | {
      kind: 'offlineRescue';
      sessionId: string;
      errorTitle: string;
      durationMs: number;
      localModelReady: boolean;
    }
  | {
      kind: 'xrayToast';
      sessionId: string;
      lockedCount: number;
      autoGuarded: boolean;
      styleLabel: string;
      canRevertRaw: boolean;
    }
  | {
      kind: 'learnedEdit';
      editId: string;
      editKind: StyleEditLearningKind;
      summary: string;
      wrong?: string | null;
      right?: string | null;
      appName?: string | null;
    };

export interface DiscoveredLexiconSource {
  id: string;
  kind: string;
  title: string;
  pathLabel: string;
  estimatedCount: number;
  samplePhrases: string[];
}

export type TruthLockPolicy = 'autoGuard' | 'warnOnly' | 'off';

export interface RunningHostApp {
  name: string;
  bundleId: string;
  matcher: string;
  isPreset: boolean;
}

export interface AudioVaultSummary {
  recordingCount: number;
  totalBytes: number;
  retentionHours: number;
}

export interface WorkspaceRadarInspection {
  enabled: boolean;
  detectedApp?: string | null;
  activeRoot?: string | null;
  activeFile?: string | null;
  symbols: string[];
  configuredRoots: string[];
}

export interface PhoneticLexiconHit {
  from: string;
  to: string;
  matchKind: string;
}

export interface PhoneticLexiconTestResult {
  inputText: string;
  outputText: string;
  hits: PhoneticLexiconHit[];
  dictionaryCount: number;
}

export interface McpServerSelfTestResult {
  ok: boolean;
  protocolVersion: string;
  executablePath: string;
  toolNames: string[];
  historyCount: number;
  lexiconCount: number;
  latencyMs: number;
}

export type HotkeyConflictGesture = 'singleTap' | 'doubleTap' | 'hold' | 'combo';
export type HotkeyConflictSeverity = 'high' | 'medium' | 'resolved';

export interface HotkeyConflictItem {
  id: string;
  appName: string;
  shortcutLabel: string;
  gesture: HotkeyConflictGesture;
  severity: HotkeyConflictSeverity;
  detail: string;
  canTakeover: boolean;
  takenOver: boolean;
  settingsPane?: string | null;
}

export interface HotkeyConflictReport {
  activeTrigger: HotkeyTrigger;
  activeMode: HotkeyMode;
  exclusiveTakeoverEnabled: boolean;
  hasActiveConflict: boolean;
  conflicts: HotkeyConflictItem[];
  recommendedCleanTriggers: HotkeyTrigger[];
}

export interface PrivacyAirGapConfig {
  enabled: boolean;
  protectedAppPatterns: string[];
  blockCloudAsr: boolean;
  blockCloudLlm: boolean;
}

export type DictationTrackMode = 'express' | 'command';

export type PipelineStageKind =
  | 'captureAndAirGap'
  | 'audioAndVault'
  | 'spokenMetaCommand'
  | 'phoneticAndWorkspaceLexicon'
  | 'dualTrackTransform'
  | 'semanticTruthLock'
  | 'targetInsertion';

export type StageOutcomeStatus = 'applied' | 'bypassed' | 'fallback' | 'blocked';

export interface PipelineStageSpan {
  stage: PipelineStageKind;
  status: StageOutcomeStatus;
  durationMs: number;
  summary: string;
  details: string[];
}

export type TruthLockSummaryStatus = 'skipped' | 'verified' | 'warning';

export interface SessionTraceDag {
  sessionId: string;
  trackMode: DictationTrackMode;
  warmStreamHit: boolean;
  preRollMs: number;
  audioArchived: boolean;
  airGapEnforced: boolean;
  airGapMatchedApp?: string | null;
  metaCommandsApplied: string[];
  lexiconHits: string[];
  workspaceSymbolsInjected: number;
  sceneMatchReason?: string | null;
  skillBadge?: string | null;
  truthLockStatus: TruthLockSummaryStatus;
  stages: PipelineStageSpan[];
}

export type TruthAnchorKind = 'numeric' | 'negation' | 'lockedTerm';

export interface TruthAnchor {
  kind: TruthAnchorKind;
  rawToken: string;
  normalizedValue: string;
}

export type DiffOp = 'equal' | 'delete' | 'insert';

export interface DiffSegment {
  op: DiffOp;
  text: string;
}

export interface TruthLockAuditResult {
  status: TruthLockSummaryStatus;
  lockedAnchors: TruthAnchor[];
  missingNumbers: string[];
  missingLockedTerms: string[];
  negationDropped: boolean;
  diffSegments: DiffSegment[];
}

export interface VocabBatchImportResult {
  detectedFormat: string;
  parsedCount: number;
  addedCount: number;
  skippedDuplicates: number;
}

export interface InlineCommandExecutionResult {
  mode: string;
  outputText: string;
  diffSegments: DiffSegment[];
}

export interface StorageHealthStats {
  dbPath: string;
  schemaVersion: number;
  historyCount: number;
  lexiconCount: number;
  traceCount: number;
  audioVaultCount: number;
}

export type CapsuleMonitorPolicy = 'activeCursor' | 'primary';

export interface MicrophoneDevice {
  name: string;
  isDefault: boolean;
}

/** Rust 通过 `qa:state` 事件下发的 payload。
 *  v2 (issue #118 v2)：支持多轮对话，messages 数组每次由后端整段下发（单一可信源）。
 *  v2.1：开 `stream:true`，LLM 答案逐 chunk 通过 `answer_delta` 事件推前端边渲染。 */
export type QaStateKind =
  | 'idle'
  | 'recording'
  | 'loading'
  | 'thinking'
  | 'answer_delta'
  | 'answer'
  | 'preview_ready'
  | 'replace_requested'
  | 'replace_inserted'
  | 'replace_copied'
  | 'replace_failed'
  | 'error';

export interface QaChatMessage {
  role: 'user' | 'assistant';
  content: string;
}

export interface QaStatePayload {
  kind: QaStateKind;
  /** 后端权威：当前已有的多轮对话历史（user → assistant 交替）。answer 事件带完整版。 */
  messages?: QaChatMessage[];
  /** recording 状态时附带的选区预览（前 60 字）。 */
  selection_preview?: string | null;
  /** error 状态时附带的提示。 */
  error?: string;
  /** 改写预览状态：true 表示最后一条 assistant 消息需要用户确认后才可替换选区。 */
  rewrite_preview?: boolean;
  /** replace_* 状态的人话提示。 */
  message?: string | null;
  /** answer_delta 事件时附带的本帧增量字符串。 */
  chunk?: string;
}

export interface AssistantToolCall {
  id: string;
  name: string;
  arguments?: unknown;
}

export interface AssistantTokenUsage {
  promptTokens: number;
  completionTokens: number;
  totalTokens: number;
}

export interface AssistantMessage {
  role: 'system' | 'user' | 'assistant' | 'tool';
  content: string;
  images?: string[];
  toolCallId?: string | null;
  toolCalls?: AssistantToolCall[];
  usage?: AssistantTokenUsage | null;
  createdAt: string;
}

export interface AssistantSession {
  id: string;
  title: string;
  createdAt: string;
  updatedAt: string;
  pinned?: boolean;
  summary?: string;
  systemPromptSnapshot?: string;
  messages: AssistantMessage[];
}

export interface AssistantSessionIndexEntry {
  id: string;
  title: string;
  createdAt: string;
  updatedAt: string;
  pinned?: boolean;
  summary: string;
}

export type MemoryTarget = 'memory' | 'user';

export interface AssistantMemoryFiles {
  persona: string;
  memory: string;
  user: string;
}

export interface AssistantSkillSummary {
  name: string;
  description: string;
  enabled: boolean;
}

export interface AssistantSkill {
  name: string;
  description: string;
  allowedCommands: string[];
  enabled: boolean;
  body: string;
  path: string;
}

export type AssistantStateKind =
  | 'idle'
  | 'recording'
  | 'transcript'
  | 'loading'
  | 'thinking'
  | 'answer_delta'
  | 'reasoning_delta'
  | 'tool'
  | 'answer'
  | 'cancelled'
  | 'error';

export interface AssistantStatePayload {
  kind: AssistantStateKind;
  sessionId?: string | null;
  transcript?: string;
  chunk?: string;
  name?: string;
  messages?: AssistantMessage[];
  lastAnswer?: string;
  error?: string;
}

export interface AssistantPanelSnapshot {
  sessionId: string | null;
  lastAnswer: string;
}

export interface AssistantConfirmPayload {
  id: string;
  summary: string;
  timeoutSeconds: number;
}

export interface UsageSummary {
  llmPromptTokens: number;
  llmCachedPromptTokens?: number;
  llmCacheHitRatio?: number;
  llmCompletionTokens: number;
  llmTotalTokens: number;
  asrSeconds: number;
  llmCostCny: number;
  asrCostCny: number;
  ttsCostCny: number;
  totalCostCny: number;
  updatedAt: string;
}

/** 内置语言列表 — 前端 Settings UI 用，后端只接收原生名字符串拼 prompt。
 *  添加新语言时直接在这里加一项（原生名），无需修改后端。 */
export const SUPPORTED_LANGUAGES: readonly string[] = [
  '简体中文',
  '繁体中文',
  'English',
  '日本語',
  '한국어',
  'Français',
  'Deutsch',
  'Español',
  'Italiano',
  'Português',
  'Русский',
  'العربية',
  'Tiếng Việt',
  'ไทย',
  'हिन्दी',
] as const;

export type CapsuleState =
  | 'idle'
  | 'recording'
  | 'transcribing'
  | 'polishing'
  | 'done'
  | 'cancelled'
  | 'error';

export interface CapsulePayload {
  state: CapsuleState;
  level: number; // 0..1 RMS
  elapsedMs: number;
  message: string | null;
  insertedChars: number | null;
  /** 当前 session 是否处于翻译模式（用户已按过 Shift）。详见 issue #4。 */
  translation: boolean;
  backgroundPolishingCount?: number;
  liveClipboardAttached?: boolean;
  liveClipboardImageAttached?: boolean;
  commandMode?: boolean;
  selectionAttached?: boolean;
  gestureHint?: string | null;
  airGapActive?: boolean;
  liveCursorActive?: boolean;
}

export interface CredentialsStatus {
  activeAsrProvider: string;
  activeLlmProvider: string;
  asrConfigured: boolean;
  llmConfigured: boolean;
  /** 火山 ASR 当前实际采用的鉴权路径；不包含凭据值。 */
  asrAuthMode: 'apiKey' | 'legacy' | 'missing';
  /** 非敏感的火山服务资源标识，用于显示服务版本。 */
  asrResourceId: string | null;
  /** 兼容旧字段（过渡期保留）。 */
  volcengineConfigured: boolean;
  arkConfigured: boolean;
}

export type ProviderDoctorModelCallable = 'unknown' | 'verified' | 'failed';

export type ProviderDoctorLastErrorKind =
  | 'none'
  | 'model_not_open'
  | 'authentication'
  | 'forbidden'
  | 'endpoint_empty'
  | 'network'
  | 'timeout';

export interface ProviderDoctorStatus {
  asrConfigured: boolean;
  llmConfigured: boolean;
  llmDefaultModel: string;
  llmDefaultModelCallable: ProviderDoctorModelCallable;
  lastErrorKind: ProviderDoctorLastErrorKind;
  userMessage: string;
}

export type StypeDoctorCheckStatus = 'ok' | 'warning' | 'blocked' | 'unknown';

export interface StypeDoctorCheck {
  id: string;
  label: string;
  status: StypeDoctorCheckStatus;
  detail: string;
  nextAction: string;
}

export interface StypeDoctorStatus {
  readyForTrial: boolean;
  generatedAt: string;
  checks: StypeDoctorCheck[];
}

export interface TodayMetrics {
  charsToday: number;
  segmentsToday: number;
  avgLatencyMs: number;
  totalDurationMs: number;
}

export type PermissionStatus =
  | 'granted'
  | 'denied'
  | 'notDetermined'
  | 'restricted'
  | 'notApplicable';

export type SpeedHealthGrade = 'excellent' | 'good' | 'slow' | 'bottleneck';

export type SpeedBottleneckKind =
  | 'healthyFast'
  | 'proxyDetourDomestic'
  | 'tunFakeIpHijack'
  | 'missingProxyOverseas'
  | 'llmHiddenThinking'
  | 'micWakeSlow'
  | 'asrEndpointSlow'
  | 'llmEndpointSlow'
  | 'unconfigured';

export type SpeedRemedyActionKind =
  | 'disableLlmThinking'
  | 'copyClashDirectRules'
  | 'enableShortUtteranceBypass'
  | 'openProviderSettings'
  | 'switchToBuiltInMicrophone';

export interface SpeedRemedyAction {
  kind: SpeedRemedyActionKind;
  payload?: string | null;
}

export interface ProxyEnvironmentProbe {
  envProxyConfigured: boolean;
  systemHttpProxyEnabled: boolean;
  systemSocksProxyEnabled: boolean;
  tunInterfaceDetected: boolean;
  tunInterfaceNames: string[];
  fakeIpHijacked: boolean;
  resolvedIps: string[];
  loopbackAcceleratorActive: boolean;
}

export interface EndpointRouteRace {
  targetLabel: string;
  host: string;
  isDomestic: boolean;
  isLocal: boolean;
  stypeBypassesSystemProxy: boolean;
  directMs: number | null;
  directError: string | null;
  proxyMs: number | null;
  proxyError: string | null;
  detourSlowdownRatio: number | null;
  physicalNicMs?: number | null;
}

export interface LlmStreamingProbeResult {
  probed: boolean;
  providerId: string;
  model: string;
  connectAndHeadersMs: number | null;
  ttftMs: number | null;
  totalMs: number | null;
  reasoningTokens: number | null;
  cachedPromptTokens: number | null;
  suspectedThinkingStallMs: number | null;
  error: string | null;
}

export interface DictationWaterfallSummary {
  sampleCount: number;
  medianTotalMs: number | null;
  p90TotalMs: number | null;
  avgMicReadyMs: number | null;
  avgAsrFinalMs: number | null;
  avgLlmFirstTokenMs: number | null;
  avgLlmDoneMs: number | null;
  avgInsertMs: number | null;
  fastBypassCount: number;
}

export interface SpeedDoctorReport {
  generatedAt: string;
  grade: SpeedHealthGrade;
  primaryBottleneck: SpeedBottleneckKind;
  estimatedEndToEndMs: number | null;
  potentialSavingsMs: number | null;
  proxyEnv: ProxyEnvironmentProbe;
  asrRace: EndpointRouteRace;
  llmRace: EndpointRouteRace;
  llmProbe: LlmStreamingProbeResult;
  waterfall: DictationWaterfallSummary;
  remedies: SpeedRemedyAction[];
}

export type StyleEditLearningKind = 'replacement' | 'blockedExpression' | 'scopedAppHabit';

export interface StyleEditLearningCandidate {
  kind: StyleEditLearningKind;
  summary: string;
  wrong?: string | null;
  right?: string | null;
  blocked?: string | null;
  scopeApp?: string | null;
}

export interface UpdateHistoryFinalTextResult {
  session: DictationSession;
  candidates: StyleEditLearningCandidate[];
}

export interface ObservedPostInsertEdit {
  id: string;
  historySessionId: string;
  observedAt: string;
  appName?: string | null;
  originalInserted: string;
  editedSpan: string;
  candidate: StyleEditLearningCandidate;
}

export interface AppCatalogEntry {
  name: string;
  matcher: string;
}

export interface AppCatalogCategory {
  id: string;
  matchers: string[];
  apps: AppCatalogEntry[];
}
