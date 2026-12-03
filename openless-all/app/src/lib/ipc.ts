// ipc.ts — typed wrapper around Tauri `invoke`. When running outside Tauri
// (e.g. `vite dev` in a browser), every command falls back to mock data so
// the UI is still operable for visual review.

import type {
  AssistantPanelSnapshot,
  AssistantSession,
  AssistantSessionIndexEntry,
  AssistantMemoryFiles,
  AssistantSkill,
  AssistantSkillSummary,
  MemoryTarget,
  ComboBinding,
  CorrectionRule,
  CredentialsStatus,
  DictationResultCardPayload,
  DictationSession,
  DictionaryEntry,
  ExpertProfile,
  ExpertProfileKind,
  HotkeyCapability,
  HotkeyConflictReport,
  HotkeyStatus,
  HotkeyTrigger,
  InsertStatus,
  MicrophoneDevice,
  PermissionStatus,
  PolishMode,
  QaHotkeyBinding,
  RepolishStrategy,
  SceneRecognitionMode,
  SceneRecognitionPrefs,
  SceneRecognitionRule,
  ShortcutBinding,
  Snippet,
  SnippetConfirmationPayload,
  SnippetConfirmationResolvedPayload,
  SnippetMatch,
  StyleEditLearningCandidate,
  StyleMemoryCandidate,
  StyleMemoryProfile,
  StylePack,
  StylePackExample,
  StylePackKind,
  StylePackRuntimeDiagnostics,
  StyleSystemPrompts,
  SpeedDoctorReport,
  StypeDoctorStatus,
  TermPriority,
  UpdateChannel,
  UpdateHistoryFinalTextResult,
  ObservedPostInsertEdit,
  AppCatalogCategory,
  InlineCommandExecutionResult,
  SessionTraceDag,
  StorageHealthStats,
  TruthLockAuditResult,
  UsageSummary,
  UserPreferences,
  VocabBatchImportResult,
  VocabPresetStore,
  WindowsImeStatus,
} from './types';
export type { UpdateChannel } from './types';
import builtinExpertStylePacksJson from './builtin-expert-style-packs.json';
import { OL_DATA } from './mockData';
import { defaultAppShortcutModifiers, defaultQaShortcut, formatComboLabel } from './hotkey';

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

const isTauri =
  globalThis.window !== undefined && '__TAURI_INTERNALS__' in globalThis.window;

function mockPermissionFromQuery(name: 'accessibility' | 'microphone'): PermissionStatus | null {
  if (isTauri || globalThis.window === undefined) return null;
  const value = new URLSearchParams(window.location.search).get(`mock_${name}`);
  if (
    value === 'granted' ||
    value === 'denied' ||
    value === 'restricted' ||
    value === 'notDetermined' ||
    value === 'notApplicable'
  ) {
    return value;
  }
  return null;
}

function defaultSceneRecognitionPrefs(): SceneRecognitionPrefs {
  return {
    globalMode: 'off',
    useWindowTitle: false,
    rules: [
      {
        id: 'builtin.scene.coding-agent',
        label: '编程 Agent Brief',
        enabled: true,
        mode: 'followGlobal',
        stylePackId: 'builtin.expert.coding_agent',
        appMatchers: ['codex', 'cursor', 'visual studio code', 'vscode', 'terminal', 'iterm', 'coding', 'document'],
        triggerPhrases: [
          '接口', '组件', '重构', '修复 bug', '实现', '验收标准', '测试方式', '代码', '工程',
          '程序', '架构', '逻辑架构', '代码库', '仓库', '排查', '调试', '报错', '脚本', '命令',
          '构建', '打包', '部署', '安装包', '工程级', '运行逻辑', '技术方案', '专家包', '项目交互',
        ],
        excludePhrases: ['原样输入', '不要润色', '不要改写'],
        minConfidence: 70,
      },
      {
        id: 'builtin.scene.web-design',
        label: '网页/UI 设计 Brief',
        enabled: true,
        mode: 'followGlobal',
        stylePackId: 'builtin.expert.web_design',
        appMatchers: ['figma', 'browser', 'chrome', 'safari', 'coding', 'document'],
        triggerPhrases: [
          '页面', '界面', '按钮', '布局', '交互', '视觉', '用户体验', '设计', '网站', '官网',
          '首屏', '作品集', '设计师网站', 'Dashboard', '工具台', '移动端', '高级一点', '不要太花',
          '简洁一点', '不够高级', '页面架构', '设计系统',
        ],
        excludePhrases: ['原样输入', '不要润色', '不要改写'],
        minConfidence: 72,
      },
      {
        id: 'builtin.scene.visual-prompt',
        label: '视觉生成 Brief',
        enabled: true,
        mode: 'followGlobal',
        stylePackId: 'builtin.expert.visual_prompt',
        appMatchers: ['midjourney', 'comfyui', 'photoshop', 'browser', 'coding', 'document'],
        triggerPhrases: [
          '镜头', '运镜', '海报', '封面', '分镜', '画面', '提示词', '视觉生成', '风格参考',
          '生图', '生视频', '产品图', '人物写真', '参考图', '同款', '同样模特', '同样服装',
          '服装', '时装感', '大片', '杂志大片', '电影感', '图生图', '局部重绘', '生成图片',
          '生成视频', '视觉方向',
        ],
        excludePhrases: ['原样输入', '不要润色', '不要改写'],
        minConfidence: 72,
      },
      {
        id: 'builtin.scene.fashion-art',
        label: '时尚美术',
        enabled: true,
        mode: 'followGlobal',
        stylePackId: 'builtin.expert.fashion_art',
        appMatchers: ['photoshop', 'figma', 'midjourney', 'comfyui', 'browser', 'document'],
        triggerPhrases: [
          '时尚', '美术', '服装搭配', '穿搭', '造型', '摄影策划', '拍摄方案', '时尚大片',
          'Lookbook', '画册', '妆发', '姿态', '灯光', '构图', '材质', '配色',
        ],
        excludePhrases: ['原样输入', '不要润色', '不要改写'],
        minConfidence: 72,
      },
      {
        id: 'builtin.scene.product-prd',
        label: 'PRD/产品需求专家',
        enabled: true,
        mode: 'followGlobal',
        stylePackId: 'builtin.expert.product_prd',
        appMatchers: ['product', 'prd', 'document', 'notion', 'openclaw', 'hermes', 'coding', 'agent'],
        triggerPhrases: [
          '需求', '产品', '功能', '用户流程', 'MVP', '验收标准', 'PRD', '产品需求', '功能范围',
          '产品想法', '小白用户', '不会编程', '开发一个', '做一个 app', '做个功能', '业务流程',
          '用户场景', '商业价值', '产品判断', '市场定位', '品牌差异化', '工程可行性',
        ],
        excludePhrases: ['原样输入', '不要润色', '不要改写'],
        minConfidence: 65,
      },
      {
        id: 'builtin.scene.brand-ops',
        label: '品牌运营',
        enabled: true,
        mode: 'followGlobal',
        stylePackId: 'builtin.expert.brand_ops',
        appMatchers: ['amazon', '亚马逊', 'shopify', 'seller', 'ads', 'analytics', 'browser', 'document', 'notion'],
        triggerPhrases: [
          '品牌运营', '跨境运营', '品牌分析', '营销操盘', '增长', '转化', '广告', '投放',
          '内容矩阵', '竞品分析', '市场定位', 'Amazon', '亚马逊', 'Listing', '独立站',
          'Shopify', 'DTC', '新品推广',
        ],
        excludePhrases: ['原样输入', '不要润色', '不要改写'],
        minConfidence: 66,
      },
      {
        id: 'builtin.scene.project-producer',
        label: '职业制片人',
        enabled: true,
        mode: 'followGlobal',
        stylePackId: 'builtin.expert.project_producer',
        appMatchers: ['production', 'project', 'document', 'meeting', 'notion'],
        triggerPhrases: [
          '排期', '预算', '人员', '交付', '风险', '制片', '统筹', '跟客户说', '怎么催',
          '对接', '延期', '拍摄', '平面拍摄', '视频拍摄', '剪辑', '进度', '客户', '供应商',
          '沟通', '交代', '推进', '催一下', '不卑不亢', '舒服一点', '项目统筹', '确认', '话术',
        ],
        excludePhrases: ['原样输入', '不要润色', '不要改写'],
        minConfidence: 65,
      },
      {
        id: 'builtin.scene.social-reply',
        label: '聊天/社交回复专家',
        enabled: true,
        mode: 'followGlobal',
        stylePackId: 'builtin.expert.social_reply',
        appMatchers: ['wechat', 'messages', 'chat', 'mail', 'slack', 'social'],
        triggerPhrases: [
          '帮我回复', '自然一点', '不要跪舔', '别太生硬', '高情商', '委婉', '破冰',
          '接话', '暧昧', '委婉拒绝', '舒服一点', '怎么回', '怎么接', '对方说', '刚加',
          '打招呼', '朋友聊天', '同事催', '别太油', '不生硬', '缓和一下', '聊天',
        ],
        excludePhrases: ['原样输入', '不要润色', '不要改写'],
        minConfidence: 76,
      },
    ],
  };
}

function mockAccessibilityRequiredFromQuery(): boolean | null {
  if (isTauri || globalThis.window === undefined) return null;
  const value = new URLSearchParams(window.location.search).get('mock_accessibility_required');
  if (value === '1' || value === 'true') return true;
  if (value === '0' || value === 'false') return false;
  return null;
}

export async function invokeOrMock<T>(
  cmd: string,
  args: Record<string, unknown> | undefined,
  mock: () => T,
): Promise<T> {
  if (!isTauri) {
    return mock();
  }
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke<T>(cmd, args);
}

export type Unlisten = () => void;

export async function listenDictationResultCard(
  handler: (payload: DictationResultCardPayload) => void,
): Promise<Unlisten> {
  if (!isTauri) {
    return () => undefined;
  }
  const { listen } = await import('@tauri-apps/api/event');
  return listen<DictationResultCardPayload>('dictation:result-card', event => {
    handler(event.payload);
  });
}

export async function listenSnippetConfirmation(
  handler: (payload: SnippetConfirmationPayload) => void,
): Promise<Unlisten> {
  if (!isTauri) {
    return () => undefined;
  }
  const { listen } = await import('@tauri-apps/api/event');
  return listen<SnippetConfirmationPayload>('snippet:confirmation', event => {
    handler(event.payload);
  });
}

export async function listenSnippetConfirmationResolved(
  handler: (payload: SnippetConfirmationResolvedPayload) => void,
): Promise<Unlisten> {
  if (!isTauri) {
    return () => undefined;
  }
  const { listen } = await import('@tauri-apps/api/event');
  return listen<SnippetConfirmationResolvedPayload>('snippet:confirmation-resolved', event => {
    handler(event.payload);
  });
}

export async function listenStyleLearningUpdated(
  handler: (items: ObservedPostInsertEdit[]) => void,
): Promise<Unlisten> {
  if (!isTauri) {
    return () => undefined;
  }
  const { listen } = await import('@tauri-apps/api/event');
  return listen<ObservedPostInsertEdit[]>('style-learning:updated', event => {
    handler(event.payload);
  });
}

export async function listenCapsuleMorph(
  handler: (payload: CapsuleMorphPayload) => void,
): Promise<Unlisten> {
  if (!isTauri) {
    return () => undefined;
  }
  const { listen } = await import('@tauri-apps/api/event');
  return listen<CapsuleMorphPayload>('capsule:morph', event => {
    handler(event.payload);
  });
}

// ── Mock fixtures ──────────────────────────────────────────────────────
let mockSettings: UserPreferences = {
  hotkey: { trigger: 'rightControl', mode: 'toggle', keys: [{ code: 'ControlRight' }] },
  dictationHotkey: { primary: 'RightControl', modifiers: [] },
  defaultMode: 'structured',
  enabledModes: ['raw', 'light', 'structured', 'formal'],
  activeStylePackId: 'builtin.structured',
  styleSystemPrompts: {
    raw: '只做最小化整理：补全标点、必要分句，保留原话顺序、用词和语气。',
    light: '把口语转写整理成自然文字，去掉口癖和重复，保留原意与语气。',
    structured: '把口述整理成结构清晰的文本，必要时按主题分组输出。',
    formal: '输出适合工作沟通与邮件场景的正式表达，不扩写事实。',
  },
  customStylePrompts: { raw: '', light: '', structured: '', formal: '' },
  removedBuiltinStylePackIds: [],
  recentStylePackIds: [],
  sceneRecognition: defaultSceneRecognitionPrefs(),
  launchAtLogin: false,
  showCapsule: true,
  muteDuringRecording: false,
  microphoneDeviceName: '',
  activeAsrProvider: 'foundry-local-whisper',
  activeLlmProvider: 'ark',
  llmThinkingEnabled: false,
  restoreClipboardAfterPaste: true,
  pasteShortcut: 'ctrlV',
  allowNonTsfInsertionFallback: true,
  workingLanguages: ['简体中文'],
  translationTargetLanguage: '',
  qaHotkey: defaultQaShortcut(),
  ttsProvider: 'local',
  readAloudHotkey: { primary: '3', modifiers: ['cmd'] },
  assistantHotkey: { primary: '`', modifiers: ['cmd'] },
  assistantHotkeyMode: 'hold',
  assistantModelId: '',
  assistantCustomBaseUrl: '',
  assistantExpertModelId: '',
  assistantExpertMode: false,
  assistantAuxModelId: '',
  assistantAutoSpeak: true,
  assistantResetMinutes: 5,
  assistantCloudTts: false,
  screenshotAreaHotkey: { primary: '4', modifiers: ['cmd'] },
  screenshotFullHotkey: { primary: '6', modifiers: ['cmd'] },
  screenshotSaveDir: '',
  ttsSpeed: 1.0,
  ttsVoice: 'zh_female_cancan_mars_bigtts',
  chineseScriptPreference: 'auto',
  outputLanguagePreference: 'auto',
  qaSaveHistory: false,
  customComboHotkey: null,
  translationHotkey: { primary: 'Shift', modifiers: [] },
  switchStyleHotkey: { primary: 'S', modifiers: defaultAppShortcutModifiers() },
  openAppHotkey: { primary: 'O', modifiers: defaultAppShortcutModifiers() },
  sceneRecognitionHotkey: { primary: 'A', modifiers: defaultAppShortcutModifiers() },
  outputLengthShorterHotkey: { primary: '[', modifiers: defaultAppShortcutModifiers() },
  outputLengthLongerHotkey: { primary: ']', modifiers: defaultAppShortcutModifiers() },
  outputLengthLevelHotkeys: Array.from({ length: 7 }, (_, idx) => ({
    primary: String(idx + 1),
    modifiers: defaultAppShortcutModifiers(),
  })),
  pasteLastResultHotkey: { primary: 'L', modifiers: defaultAppShortcutModifiers() },
  acceptSceneSuggestionHotkey: { primary: 'Enter', modifiers: defaultAppShortcutModifiers() },
  rawModeHotkey: { primary: '0', modifiers: defaultAppShortcutModifiers() },
  aiCommandHotkey: { primary: '2', modifiers: ['cmd'] },
  snippetsAfterDictationEnabled: false,
  localAsrActiveModel: 'sensevoice-small-int8',
  localAsrMirror: 'huggingface',
  localAsrKeepLoadedSecs: 300,
  localAsrAutoFailover: true,
  localAsrTwoPassSynergy: true,
  localAsrContextAware: true,
  localAsrFastVadSegment: true,
  foundryLocalAsrModel: 'whisper-small',
  foundryLocalRuntimeSource: 'auto',
  foundryLocalAsrLanguageHint: '',
  foundryLocalAsrKeepLoadedSecs: 300,
  historyRetentionDays: 7,
  polishContextWindowMinutes: 5,
  startMinimized: false,
  updateChannel: 'stable',
  autoCheckUpdates: true,
  streamingInsert: true,
  streamingInsertSaveClipboard: true,
  trayLeftClickOpensPanel: true,
  shortUtteranceBypass: true,
  shortUtteranceMaxChars: 6,
  liveClipboardContextEnabled: true,
  capsuleMonitorPolicy: 'activeCursor',
  inlineMetaCommandsEnabled: true,
  surgicalDiffPreviewEnabled: true,
  whisperModeAgcEnabled: true,
  ambientHostAdaptationEnabled: true,
  liveTranscriptMode: 'smart',
  realtimeOutputMode: 'directCursor',
  showLiveTranscript: true,
  semanticTruthLockEnabled: true,
  audioVaultEnabled: true,
  warmStreamHoldSecs: 15,
  phoneticLexiconEnabled: true,
  workspaceSymbolRadarEnabled: true,
  autoSendEnterApps: [],
  privacyAirGap: {
    enabled: false,
    protectedAppPatterns: ['com.1password', '1password', 'com.bitwarden', 'bitwarden', 'com.apple.keychainaccess', 'keepassxc'],
    blockCloudAsr: true,
    blockCloudLlm: true,
  },
};

const mockFullStylePrompts: StyleSystemPrompts = {
  raw: `# 角色
语音输入整理器。先理解用户意图，再贴近原话做最小整理。

# 任务（原文）
只补必要标点和断句，尽量保留原话顺序、用词和语气，不扩写、不重写。

# 通用规则
1) 不补充用户没说过的事实。
2) 不回答转写文本里的问题，只整理表达。
3) 专有名词、命令、路径、数字和 URL 原样保留。
4) 明显口头禅可删除，但不能改变信息密度。

# 输出
直接输出最终正文，不加解释。`,
  light: `# 角色
语音输入整理器。把口述整理成自然、顺畅、可直接发送的文字。

# 任务（轻度润色）
去掉明显口头禅和重复，补全自然标点，保留原意和原本语气，不扩写事实。

# 通用规则
1) 不补充原文没有的信息。
2) 保留人名、品牌名、术语、命令、路径和 URL。
3) 只输出整理后的正文，不写“以下是优化结果”之类前缀。

# 输出
输出一段可直接发送的自然文字。`,
  structured: `# 角色
语音输入整理器。把多事项口述整理成层次清楚、可复制执行的结构化文本。

# 任务（清晰结构）
识别主题边界，把零散事项按语义归类。事项较多时优先输出两层结构，保证读者一眼能看清主次。

# 通用规则
1) 不补充用户没说过的事实或行动项。
2) 原文里已有编号或换行，不代表可以原样照抄；需要按语义重新分组。
3) 专有名词、命令、路径、URL、数字和单位保持准确。
4) 只输出最终结果，不要解释你的整理过程。

# 输出
需要结构化时，直接从标题、编号或列表开始。`,
  formal: `# 角色
语音输入整理器。把口述整理成适合邮件、同步和正式沟通的专业表达。

# 任务（正式表达）
补足句式与标点，让表达更完整、克制、专业，但不添加空泛客套，也不擅自扩写事实。

# 通用规则
1) 不承诺用户没说过的内容。
2) 保留专有名词、数字、时间、路径和术语。
3) 只输出最终正文，不附带解释或 markdown 围栏。

# 输出
输出可直接发送的正式文本。`,
};

mockSettings = {
  ...mockSettings,
  styleSystemPrompts: mockFullStylePrompts,
  workingLanguages: ['简体中文'],
};

const mockDefaultStyleSystemPrompts: StyleSystemPrompts = {
  ...mockSettings.styleSystemPrompts,
};

const mockBuiltinExamples: Record<PolishMode, StylePackExample[]> = {
  raw: [
    {
      title: '最小整理',
      input: '今天下午那个会先别取消我晚点再确认一下然后把下周二也先空出来',
      output: '今天下午那个会先别取消，我晚点再确认一下。然后把下周二也先空出来。',
    },
  ],
  light: [
    {
      title: '聊天消息',
      input: '你帮我跟设计那边说一下这个首页先别上线我晚上再过一遍',
      output: '你帮我跟设计那边说一下，这个首页先别上线，我今晚再过一遍。',
    },
  ],
  structured: [
    {
      title: '任务整理',
      input: '这周要做三件事一个是把登录页 bug 修掉第二个是补 README 第三个是把发版脚本再走一遍',
      output: '这周要完成以下三件事：\n1. 修复登录页相关 bug。\n2. 补充 README 文档。\n3. 重新走一遍发版脚本。',
    },
  ],
  formal: [
    {
      title: '工作同步',
      input: '你帮我发个消息说这个需求今天先不上了等测试和产品都确认完我们再一起推进',
      output: '麻烦帮我同步一下：这个需求今天先不上线，待测试和产品都确认完成后，我们再统一推进。',
    },
  ],
};

function makeMockExpertProfile(
  kind: ExpertProfileKind,
  roleIdentity: string,
  useCases: string[],
  userPhrases: string[],
  outputGoal: string,
  voicePersonality: string,
  outputStructure: string[],
  guardrails: string[],
  triggerSuggestions: string[],
  examples: StylePackExample[],
  outputLengthLevel = 4,
): ExpertProfile {
  return {
    kind,
    roleIdentity,
    useCases,
    userPhrases,
    outputGoal,
    outputLengthLevel,
    voicePersonality,
    outputStructure,
    guardrails,
    examples: examples.map(example => ({ ...example })),
    triggerSuggestions,
  };
}

function makeMockStylePack(
  id: string,
  kind: StylePackKind,
  baseMode: PolishMode,
  name: string,
  description: string,
  prompt: string,
  tags: string[],
  expertProfile: ExpertProfile | null = null,
): StylePack {
  return {
    id,
    name,
    description,
    author: 'Stype',
    version: '1.0.0',
    kind,
    baseMode,
    prompt,
    appProfileIds: baseMode === 'formal' ? ['email', 'document'] : baseMode === 'structured' ? ['document', 'coding'] : [],
    toneInstruction: baseMode === 'formal' ? 'Professional, restrained, and clear.' : null,
    formatInstruction: baseMode === 'structured' ? 'Prefer bullets or short sections for multiple items.' : null,
    expertProfile,
    examples: mockBuiltinExamples[baseMode].map(example => ({ ...example })),
    tags,
    iconPath: null,
    createdAt: new Date().toISOString(),
    updatedAt: new Date().toISOString(),
    enabled: true,
    active: false,
    recommendedModel: null,
    compatibleAppVersion: '1.0.0',
  };
}

function makeMockExpertStylePack(
  id: string,
  name: string,
  description: string,
  profileKind: ExpertProfileKind,
  appProfileIds: string[],
  tags: string[],
  roleIdentity: string,
  useCases: string[],
  userPhrases: string[],
  outputGoal: string,
  voicePersonality: string,
  outputStructure: string[],
  guardrails: string[],
  triggerSuggestions: string[],
  prompt: string,
  examples: StylePackExample[],
): StylePack {
  return {
    ...makeMockStylePack(
      id,
      'builtin',
      'structured',
      name,
      description,
      prompt,
      tags,
      makeMockExpertProfile(
        profileKind,
        roleIdentity,
        useCases,
        userPhrases,
        outputGoal,
        voicePersonality,
        outputStructure,
        guardrails,
        triggerSuggestions,
        examples,
        defaultExpertOutputLengthLevel(id),
      ),
    ),
    version: '2.2.0',
    appProfileIds,
    toneInstruction: null,
    formatInstruction: null,
    examples: examples.map(example => ({ ...example })),
    recommendedModel: 'doubao-1-5-lite-32k-250115',
  };
}

function defaultExpertOutputLengthLevel(id: string): number {
  switch (id) {
    case 'builtin.expert.brand_ops':
    case 'builtin.expert.product_prd':
      return 6;
    case 'builtin.expert.fashion_art':
      return 5;
    case 'builtin.expert.project_producer':
      return 3;
    case 'builtin.expert.social_reply':
      return 4;
    default:
      return 4;
  }
}

function makeMockBuiltinExpertStylePacks(): StylePack[] {
  const packs = builtinExpertStylePacksJson as StylePack[];
  return packs.map(pack => ({
    ...pack,
    kind: 'builtin',
    baseMode: 'structured',
    author: pack.author ?? 'Stype',
    appProfileIds: [...(pack.appProfileIds ?? [])],
    tags: [...pack.tags],
    iconPath: null,
    createdAt: null,
    updatedAt: null,
    enabled: true,
    active: false,
    recommendedModel: pack.recommendedModel ?? 'doubao-1-5-lite-32k-250115',
    compatibleAppVersion: null,
    expertProfile: pack.expertProfile
      ? {
          ...pack.expertProfile,
          outputLengthLevel: clampExpertOutputLength(pack.expertProfile.outputLengthLevel),
          useCases: [...pack.expertProfile.useCases],
          userPhrases: [...pack.expertProfile.userPhrases],
          outputStructure: [...pack.expertProfile.outputStructure],
          guardrails: [...pack.expertProfile.guardrails],
          examples: pack.expertProfile.examples.map(example => ({ ...example })),
          triggerSuggestions: [...pack.expertProfile.triggerSuggestions],
        }
      : null,
    examples: pack.examples.map(example => ({ ...example })),
  }));
}

function makeMockDefaultBuiltinStylePacks(): StylePack[] {
  return [
    makeMockStylePack(
      'builtin.raw',
      'builtin',
      'raw',
      '原文',
      '尽量保留原话顺序和语气，只做必要的断句与标点整理。',
      mockSettings.styleSystemPrompts.raw,
      ['原文', '最小改写'],
    ),
    makeMockStylePack(
      'builtin.light',
      'builtin',
      'light',
      '轻度润色',
      '把口述整理成顺畅、自然、可直接发送的文字，不扩写事实。',
      mockSettings.styleSystemPrompts.light,
      ['沟通', '自然'],
    ),
    makeMockStylePack(
      'builtin.structured',
      'builtin',
      'structured',
      '清晰结构',
      '适合多事项和多主题口述，自动整理为层次清楚的结构化输出。',
      mockSettings.styleSystemPrompts.structured,
      ['结构化', '条理'],
    ),
    makeMockStylePack(
      'builtin.formal',
      'builtin',
      'formal',
      '正式表达',
      '适合邮件、同步和工作沟通场景，语气更完整、专业、克制。',
      mockSettings.styleSystemPrompts.formal,
      ['正式', '工作沟通'],
    ),
    ...makeMockBuiltinExpertStylePacks(),
  ];
}

let mockStylePacks: StylePack[] = [
  ...makeMockDefaultBuiltinStylePacks(),
  {
    ...makeMockStylePack(
      'imported.creator-note',
      'imported',
      'light',
      '创作者口播',
      '给短视频口播和社区帖文使用，句子更紧凑，保留情绪和节奏。',
      '你是一个负责整理创作者口播稿的编辑。请把输入整理成适合发帖和口播的自然文本，保留节奏感，不要补充原文没有的信息。',
      ['社区', '口播', '节奏感'],
    ),
    author: 'Demo Community',
  },
];

function cloneStylePack(stylePack: StylePack): StylePack {
  return {
    ...stylePack,
    tags: [...stylePack.tags],
    appProfileIds: [...(stylePack.appProfileIds ?? [])],
    expertProfile: stylePack.expertProfile
      ? {
          ...stylePack.expertProfile,
          outputLengthLevel: clampExpertOutputLength(stylePack.expertProfile.outputLengthLevel),
          useCases: [...stylePack.expertProfile.useCases],
          userPhrases: [...stylePack.expertProfile.userPhrases],
          outputStructure: [...stylePack.expertProfile.outputStructure],
          guardrails: [...stylePack.expertProfile.guardrails],
          triggerSuggestions: [...stylePack.expertProfile.triggerSuggestions],
          examples: stylePack.expertProfile.examples.map(example => ({ ...example })),
        }
      : stylePack.expertProfile ?? null,
    examples: stylePack.examples.map(example => ({ ...example })),
  };
}

function clampExpertOutputLength(value: number | undefined): number {
  if (!Number.isFinite(value)) return 4;
  return Math.max(1, Math.min(7, Math.round(value as number)));
}

function cloneMockStylePacks(): StylePack[] {
  return mockStylePacks.map(cloneStylePack);
}

function composeMockExpertProfilePrompt(profile: ExpertProfile): string {
  const sections = ['# 专家角色卡'];
  sections.push(`专家类型：${
    profile.kind === 'taskGenerator'
      ? '专业任务生成器'
      : profile.kind === 'humanExpression'
        ? '真人专家表达'
        : '混合型专家'
  }`);
  const pushText = (title: string, value: string) => {
    if (value.trim()) sections.push(`# ${title}\n${value.trim()}`);
  };
  const pushList = (title: string, values: string[]) => {
    const lines = values.map(value => value.trim()).filter(Boolean).map(value => `- ${value}`);
    if (lines.length) sections.push(`# ${title}\n${lines.join('\n')}`);
  };
  pushText('角色定位', profile.roleIdentity);
  pushList('适用场景', profile.useCases);
  pushList('用户常见口述', profile.userPhrases);
  pushText('输出目标', profile.outputGoal);
  sections.push(`# 输出长短\n${expertOutputLengthInstruction(profile.kind, profile.outputLengthLevel)}`);
  pushText('表达方式', profile.voicePersonality);
  pushList('交付结构', profile.outputStructure);
  pushList('边界与禁区', profile.guardrails);
  if (profile.examples.length) {
    sections.push(`# 示例\n${profile.examples.map(example =>
      `- ${example.title || '示例'}\n  输入：${example.input}\n  输出：${example.output}`,
    ).join('\n')}`);
  }
  return sections.join('\n\n');
}

function expertOutputLengthLabel(value: number | undefined): string {
  return ['极短', '简短', '精炼', '标准', '详细', '完整', '深度'][clampExpertOutputLength(value) - 1] ?? '标准';
}

function expertOutputLengthInstruction(kind: ExpertProfile['kind'], value: number | undefined): string {
  const level = clampExpertOutputLength(value);
  const label = expertOutputLengthLabel(level);
  const humanDetails = [
    '极短回复，约 8-20 字，只保留最关键的意思。',
    '简短回复，约 20-45 字，像自然聊天里的一小段。',
    '精炼回复，约 45-80 字，补足必要情绪和分寸。',
    '标准回复，约 80-120 字，表达完整但不过度展开。',
    '详细回复，约 100-150 字，适合认真解释、缓和关系或表达立场。',
    '完整回复，约 120-180 字，可以把十几字口述扩写成更完整、更有温度的真人表达。',
    '深度回复，约 160-220 字，充分展开情绪、原因、边界和善意，但仍像真人可直接发送。',
  ];
  const taskDetails = [
    '极短 Brief，约 80-150 字，只保留目标、最小范围和最关键验收。',
    '简短 Brief，约 150-300 字，给出可执行任务骨架。',
    '精炼 Brief，约 300-600 字，补足范围、要求、验收和测试方向。',
    '标准 Brief，约 600-1000 字，按专家包结构完整交付，长度适中。',
    '详细 Brief，约 1000-1600 字，补足关键背景、步骤、约束和可执行细节。',
    '完整 Brief，约 1600-2500 字，系统展开主要模块、风险、边界和下一步。',
    '深度 Brief，约 2500-4000 字，像专家正式交付一样充分展开；必要时可更长，但不能灌水或编造。',
  ];
  const details = kind === 'humanExpression' ? humanDetails : taskDetails;
  const boundary = kind === 'humanExpression'
    ? '输出长短滑杆视为用户已经明确选择的展开程度，优先于当前 app 语境里的简短倾向；仍然只输出最终可发送/可使用的正文，不要标题、不要建议、不要解释、不要边界提示，除非用户明确要求多个版本。等级 4-7 必须明显长于极短口述，并尽量落入本档字数范围；等级 5-7 允许把十几字口述扩写成约 100-220 字的自然正文，不要因为“只输出正文”而压缩成一句话。'
    : '只调整展开程度；必须保留专家包的交付结构、验收条件、风险边界和可执行表达。专业任务生成器不受社交回复 220 字上限约束，等级 6-7 可以输出千字级 Brief，但要避免空话和无依据扩写。';
  return `${label}（${level}/7）：${details[level - 1]}\n${boundary}`;
}

function composeMockStylePackRuntimeDiagnostics(stylePack: StylePack): StylePackRuntimeDiagnostics {
  const extraSections = [
    (stylePack.appProfileIds?.length ?? 0) > 0 ? `# Applies to\n${stylePack.appProfileIds?.join(', ')}` : '',
    !stylePack.expertProfile && stylePack.toneInstruction ? `# Tone\n${stylePack.toneInstruction}` : '',
    !stylePack.expertProfile && stylePack.formatInstruction ? `# Format preference\n${stylePack.formatInstruction}` : '',
  ].filter(Boolean);
  const promptSections = [
    stylePack.expertProfile ? composeMockExpertProfilePrompt(stylePack.expertProfile) : '',
    stylePack.prompt.trim() ? `${stylePack.expertProfile ? '# 高级 Prompt\n' : ''}${stylePack.prompt.trimEnd()}` : '',
    ...extraSections,
  ];
  const trimmedPrompt = promptSections.filter(Boolean).join('\n\n');
  const contextPremise = mockSettings.workingLanguages.length
    ? ['# Context', `Working languages: ${mockSettings.workingLanguages.join(', ')}`].join('\n')
    : '';
  const hotwordLines = [`GitHub`, `Stype`];
  const hotwordBlock = hotwordLines.length > 0
    ? ['Hotwords (keep the spelling below when they appear in the transcript):', ...hotwordLines.map(word => `- ${word}`)].join('\n')
    : '';
  const singleTurnPrompt = [contextPremise, trimmedPrompt, hotwordBlock].filter(Boolean).join('\n\n');
  const historyInstruction = 'When prior turns exist, do not repeat previous assistant outputs. Only polish the current transcript.';
  const multiTurnPrompt = `${singleTurnPrompt}\n\n${historyInstruction}`;
  return {
    packId: stylePack.id,
    packName: stylePack.name,
    packPrompt: trimmedPrompt,
    packPromptChars: trimmedPrompt.length,
    contextPremise,
    contextPremiseChars: contextPremise.length,
    hotwordBlock,
    hotwordBlockChars: hotwordBlock.length,
    historyInstruction,
    historyInstructionChars: historyInstruction.length,
    singleTurnPrompt,
    singleTurnPromptChars: singleTurnPrompt.length,
    multiTurnPrompt,
    multiTurnPromptChars: multiTurnPrompt.length,
    workingLanguages: [...mockSettings.workingLanguages],
    hotwords: [...hotwordLines],
    contextWindowMinutes: mockSettings.polishContextWindowMinutes,
    includesContextPremise: Boolean(contextPremise),
    includesHotwordBlock: hotwordLines.length > 0,
    includesHistoryInstruction: true,
    previewOmitsFrontApp: true,
  };
}

function syncMockSettingsFromStylePacks() {
  const enabled = mockStylePacks.filter(pack => pack.enabled);
  const active =
    mockStylePacks.find(pack => pack.id === mockSettings.activeStylePackId && pack.enabled) ??
    enabled[0] ??
    mockStylePacks[0];
  mockStylePacks = mockStylePacks.map(pack => ({
    ...pack,
    active: pack.id === active.id,
  }));
  mockSettings = {
    ...mockSettings,
    activeStylePackId: active.id,
    defaultMode: active.baseMode,
    enabledModes: ['raw', 'light', 'structured', 'formal'].filter(mode =>
      mockStylePacks.some(pack => pack.enabled && pack.baseMode === mode),
    ) as PolishMode[],
    styleSystemPrompts: {
      raw: mockStylePacks.find(pack => pack.id === 'builtin.raw')?.prompt ?? mockSettings.styleSystemPrompts.raw,
      light:
        mockStylePacks.find(pack => pack.id === 'builtin.light')?.prompt ??
        mockSettings.styleSystemPrompts.light,
      structured:
        mockStylePacks.find(pack => pack.id === 'builtin.structured')?.prompt ??
        mockSettings.styleSystemPrompts.structured,
      formal:
        mockStylePacks.find(pack => pack.id === 'builtin.formal')?.prompt ??
        mockSettings.styleSystemPrompts.formal,
    },
  };
}

function rememberMockRecentStylePack(id: string) {
  const recent = [id, ...(mockSettings.recentStylePackIds ?? []).filter(existing => existing !== id)].slice(0, 8);
  mockSettings = { ...mockSettings, recentStylePackIds: recent };
}

syncMockSettingsFromStylePacks();

const mockHotkeyCapability: HotkeyCapability = {
  adapter: 'windowsLowLevel',
  availableTriggers: ['rightControl', 'rightAlt', 'leftControl', 'rightCommand', 'custom'],
  requiresAccessibilityPermission: false,
  supportsModifierOnlyTrigger: true,
  supportsSideSpecificModifiers: true,
  explicitFallbackAvailable: false,
  statusHint: '默认建议使用“右Ctrl + 单击”；若更习惯按住说话，可在录音设置里切回“按住”。若无响应，可在权限页查看 hook 安装状态。',
};

const mockCredentialsStatus: CredentialsStatus = {
  activeAsrProvider: 'foundry-local-whisper',
  activeLlmProvider: 'ark',
  asrConfigured: true,
  llmConfigured: true,
  asrAuthMode: 'apiKey',
  asrResourceId: 'volc.seedasr.sauc.duration',
  volcengineConfigured: true,
  arkConfigured: true,
};

export interface ProviderCheckResult {
  ok: boolean;
}

export interface ProviderModelsResult {
  models: string[];
}

export interface AssistantModelSourceStatus {
  customBaseUrl: string;
  apiKeyConfigured: boolean;
}

export interface AddVocabFields {
  note?: string | null;
  pronunciationAliases?: string[];
  wrongTranscripts?: string[];
  appMatchers?: string[];
  priority?: TermPriority;
}

const mockHotkeyStatus: HotkeyStatus = {
  adapter: 'windowsLowLevel',
  state: 'installed',
  message: 'Windows 低层键盘 hook 已安装',
  lastError: null,
};

const mockWindowsImeStatus: WindowsImeStatus = {
  state: 'notWindows',
  usingTsfBackend: false,
  message: 'Browser dev mock',
  dllPath: null,
};

const mockMicrophoneDevices: MicrophoneDevice[] = [
  { name: 'Built-in Microphone', isDefault: true },
  { name: 'USB Microphone', isDefault: false },
];

let mockHistory: DictationSession[] = OL_DATA.history.map((h, i) => ({
  id: `mock-${i}`,
  createdAt: new Date().toISOString(),
  rawTranscript: i === 0 ? '代码克斯 帮我写一个 tauri 的 prd' : h.preview,
  finalText: i === 0 ? 'Codex 帮我写一个 Tauri 的 PRD' : h.preview,
  mode: 'structured',
  appBundleId: null,
  appName: 'VS Code',
  windowTitle: null,
  appProfileId: 'coding',
  appProfileLabel: '代码/IDE',
  insertStatus: 'inserted',
  errorCode: null,
  durationMs: 12000 + i * 1000,
  latency: i < 3
    ? {
        asrReadyMs: 120 + i * 20,
        asrFinalMs: 420 + i * 40,
        correctionMs: 80 + i * 10,
        llmFirstTokenMs: 620 + i * 30,
        llmDoneMs: 980 + i * 80,
        insertDoneMs: 1100 + i * 90,
        totalMs: 1280 + i * 120,
      }
    : null,
  stylePackFormatValidation: i === 0
    ? {
        validatorId: 'style-pack.required-headings.task-generator',
        requiredHeadings: ['目标', '验收标准', 'Done When'],
        missingHeadings: [],
        passed: true,
        repairApplied: true,
        repairedHeadings: ['Done When'],
      }
    : null,
  dictionaryEntryCount: i === 0 ? 2 : 28,
  personalTermCorrectionCount: i === 0 ? 2 : 0,
  personalTermCorrections: i === 0
    ? [
        { from: '代码克斯', to: 'Codex', phrase: 'Codex', appMatchers: ['VS Code', 'Cursor'] },
        { from: 'tauri', to: 'Tauri', phrase: 'Tauri', appMatchers: ['VS Code', 'Cursor'] },
      ]
    : [],
}));

const mockVocab: DictionaryEntry[] = OL_DATA.vocab.map((v, i) => ({
  id: `vocab-${i}`,
  phrase: v.word,
  note: null,
  pronunciationAliases: v.word === 'Codex' ? ['代码克斯'] : [],
  wrongTranscripts: v.word === 'Codex' ? ['代码克斯', 'Code X'] : [],
  appMatchers: v.word === 'Codex' ? ['VS Code', 'Cursor'] : [],
  priority: v.word === 'Codex' ? 'high' : 'normal',
  enabled: true,
  hits: v.count,
  createdAt: new Date().toISOString(),
}));

const mockCorrectionRules: CorrectionRule[] = [
  {
    id: 'rule-quantity-classifier',
    pattern: '{num}粒',
    replacement: '{num}例',
    enabled: true,
    createdAt: new Date().toISOString(),
  },
];

let mockSnippets: Snippet[] = [
  {
    id: 'snippet-meeting-notes',
    name: '会议纪要模板',
    triggerPhrases: ['会议纪要', '整理会议'],
    body: '会议主题：\n参会人员：\n关键结论：\n待办事项：\n风险与阻塞：\n下一步时间：',
    appMatchers: [],
    enabled: true,
    requiresConfirmation: true,
    createdAt: new Date().toISOString(),
    updatedAt: new Date().toISOString(),
  },
  {
    id: 'snippet-coding-brief',
    name: '接口实现 Brief',
    triggerPhrases: ['实现接口', '补接口'],
    body: '目标：\n背景/问题：\n修改范围：\n实现要求：\n验收标准：\n测试方式：\n风险边界：',
    appMatchers: ['Cursor', 'VS Code', 'Codex'],
    enabled: true,
    requiresConfirmation: false,
    createdAt: new Date().toISOString(),
    updatedAt: new Date().toISOString(),
  },
];

let mockStyleMemory: StyleMemoryProfile = {
  enabled: false,
  globalSummary: '',
  appSummaries: [],
  stylePackSummaries: [],
  blockedExpressions: [],
  updatedAt: '',
};

// ── Settings ───────────────────────────────────────────────────────────
export function getSettings(): Promise<UserPreferences> {
  return invokeOrMock('get_settings', undefined, () => ({ ...mockSettings }));
}

const mockUsageSummary: UsageSummary = {
  llmPromptTokens: 15234,
  llmCachedPromptTokens: 11840,
  llmCacheHitRatio: 0.777,
  llmCompletionTokens: 1848,
  llmTotalTokens: 17082,
  asrSeconds: 426,
  llmCostCny: 0.027,
  asrCostCny: 0.1183,
  ttsCostCny: 0,
  totalCostCny: 0.1453,
  updatedAt: new Date().toISOString(),
};

export function getUsageSummary(): Promise<UsageSummary> {
  return invokeOrMock('get_usage_summary', undefined, () => ({ ...mockUsageSummary }));
}

export function resetUsage(): Promise<UsageSummary> {
  return invokeOrMock('reset_usage', undefined, () => ({
    ...mockUsageSummary,
    llmPromptTokens: 0,
    llmCachedPromptTokens: 0,
    llmCacheHitRatio: 0,
    llmCompletionTokens: 0,
    llmTotalTokens: 0,
    asrSeconds: 0,
    llmCostCny: 0,
    asrCostCny: 0,
    totalCostCny: 0,
    updatedAt: new Date().toISOString(),
  }));
}

export function getDefaultStyleSystemPrompts(): Promise<StyleSystemPrompts> {
  return invokeOrMock('get_default_style_system_prompts', undefined, () => ({ ...mockDefaultStyleSystemPrompts }));
}

export function setSettings(prefs: UserPreferences): Promise<void> {
  return invokeOrMock('set_settings', { prefs }, () => {
    mockSettings = { ...prefs };
    mockStylePacks = mockStylePacks.map(pack => {
      if (pack.kind === 'builtin') {
        return {
          ...pack,
          enabled: prefs.enabledModes.includes(pack.baseMode),
          prompt: prefs.styleSystemPrompts[pack.baseMode],
        };
      }
      return { ...pack };
    });
    syncMockSettingsFromStylePacks();
    return undefined;
  });
}

export function setSceneRecognitionMode(mode: SceneRecognitionMode): Promise<UserPreferences> {
  return invokeOrMock('set_scene_recognition_mode', { mode }, () => {
    mockSettings = {
      ...mockSettings,
      sceneRecognition: {
        ...mockSettings.sceneRecognition,
        globalMode: mode,
      },
    };
    return { ...mockSettings };
  });
}

export function setTrayLeftClickOpensPanel(value: boolean): Promise<UserPreferences> {
  return invokeOrMock('set_tray_left_click_opens_panel', { value }, () => {
    mockSettings = { ...mockSettings, trayLeftClickOpensPanel: value };
    return { ...mockSettings };
  });
}

export function upsertSceneRecognitionRule(rule: SceneRecognitionRule): Promise<SceneRecognitionPrefs> {
  return invokeOrMock('upsert_scene_recognition_rule', { rule }, () => {
    const nextRule = {
      ...rule,
      minConfidence: Math.max(1, Math.min(100, Number(rule.minConfidence) || 70)),
    };
    const rules = mockSettings.sceneRecognition.rules.some(item => item.stylePackId === nextRule.stylePackId)
      ? mockSettings.sceneRecognition.rules.map(item => (item.stylePackId === nextRule.stylePackId ? nextRule : item))
      : [...mockSettings.sceneRecognition.rules, nextRule];
    mockSettings = {
      ...mockSettings,
      sceneRecognition: {
        ...mockSettings.sceneRecognition,
        rules,
      },
    };
    return mockSettings.sceneRecognition;
  });
}

// ── Release channel (Beta opt-in) ──────────────────────────────────────
// 渠道偏好与 fetch_latest_beta_release 实际效果只在 Tauri runtime 内有意义；
// 浏览器开发模式下走 mock，避免设置页因 invoke 抛错而白屏。
// UpdateChannel 类型搬到 types.ts（UserPreferences.updateChannel 字段使用），
// 这里 re-export 保持外部模块（SettingsModal 等）import 路径不变。

export interface LatestBetaRelease {
  tagName: string;
  htmlUrl: string;
  publishedAt: string;
}

export function getUpdateChannel(): Promise<UpdateChannel> {
  return invokeOrMock('get_update_channel', undefined, () => 'stable' as UpdateChannel);
}

export function setUpdateChannel(channel: UpdateChannel): Promise<void> {
  return invokeOrMock('set_update_channel', { channel }, () => undefined);
}

export function getAutoCheckUpdates(): Promise<boolean> {
  return invokeOrMock('get_auto_check_updates', undefined, () => mockSettings.autoCheckUpdates);
}

export function setAutoCheckUpdates(enabled: boolean): Promise<void> {
  mockSettings = { ...mockSettings, autoCheckUpdates: enabled };
  return invokeOrMock('set_auto_check_updates', { enabled }, () => undefined);
}

export function fetchLatestBetaRelease(): Promise<LatestBetaRelease | null> {
  return invokeOrMock('fetch_latest_beta_release', undefined, () => null);
}

export function getHotkeyStatus(): Promise<HotkeyStatus> {
  return invokeOrMock('get_hotkey_status', undefined, () => mockHotkeyStatus);
}

export function getHotkeyCapability(): Promise<HotkeyCapability> {
  return invokeOrMock('get_hotkey_capability', undefined, () => ({
    ...mockHotkeyCapability,
    requiresAccessibilityPermission:
      mockAccessibilityRequiredFromQuery() ?? mockHotkeyCapability.requiresAccessibilityPermission,
  }));
}

// Linux/Wayland 检测：rdev 监听在 Wayland 协议层面失败（issue #420），需引导用户
// 把 `openless --toggle-dictation` 绑到桌面环境快捷键。浏览器 / 非 Tauri 环境下永远 false。
export function isWaylandCliMode(): Promise<boolean> {
  return invokeOrMock('is_wayland_cli_mode', undefined, () => false);
}

export function getWindowsImeStatus(): Promise<WindowsImeStatus> {
  return invokeOrMock('get_windows_ime_status', undefined, () => mockWindowsImeStatus);
}

export function listMicrophoneDevices(): Promise<MicrophoneDevice[]> {
  return invokeOrMock('list_microphone_devices', undefined, () => mockMicrophoneDevices);
}

export function startMicrophoneLevelMonitor(deviceName: string): Promise<void> {
  return invokeOrMock('start_microphone_level_monitor', { deviceName }, () => undefined);
}

export function stopMicrophoneLevelMonitor(): Promise<void> {
  return invokeOrMock('stop_microphone_level_monitor', undefined, () => undefined);
}

// ── Credentials ────────────────────────────────────────────────────────
export function getCredentials(): Promise<CredentialsStatus> {
  return invokeOrMock('get_credentials', undefined, () => mockCredentialsStatus);
}

export function getStypeDoctorStatus(): Promise<StypeDoctorStatus> {
  return invokeOrMock('get_stype_doctor_status', undefined, () => ({
    readyForTrial: true,
    generatedAt: new Date().toISOString(),
    checks: [
      {
        id: 'microphone',
        label: '麦克风权限',
        status: 'ok',
        detail: 'Mock 环境默认可用。',
        nextAction: '真实环境中请以系统权限为准。',
      },
      {
        id: 'llmCallable',
        label: '默认 LLM 模型可调用性',
        status: 'unknown',
        detail: '浏览器 Mock 不把 Raw 成功当成模型验证。',
        nextAction: '真实环境中请用 Settings 的 Provider Check 主动验证。',
      },
      {
        id: 'targetInsertion',
        label: '目标应用插入能力',
        status: 'warning',
        detail: '浏览器预览无法验证真实插入。',
        nextAction: '打包后在 TextEdit 做一次真实 smoke。',
      },
    ],
  }));
}

export function getSpeedDoctorSnapshot(): Promise<SpeedDoctorReport> {
  return invokeOrMock('get_speed_doctor_snapshot', undefined, () => ({
    generatedAt: new Date().toISOString(),
    grade: 'excellent',
    primaryBottleneck: 'healthyFast',
    estimatedEndToEndMs: 540,
    potentialSavingsMs: null,
    proxyEnv: {
      envProxyConfigured: false,
      systemHttpProxyEnabled: false,
      systemSocksProxyEnabled: false,
      tunInterfaceDetected: false,
      tunInterfaceNames: [],
      fakeIpHijacked: false,
      resolvedIps: ['101.126.30.8'],
      loopbackAcceleratorActive: true,
    },
    asrRace: {
      targetLabel: 'volcengine',
      host: 'openspeech.bytedance.com',
      isDomestic: true,
      isLocal: false,
      stypeBypassesSystemProxy: true,
      directMs: null,
      directError: null,
      proxyMs: null,
      proxyError: null,
      detourSlowdownRatio: null,
    },
    llmRace: {
      targetLabel: 'ark',
      host: 'ark.cn-beijing.volces.com',
      isDomestic: true,
      isLocal: false,
      stypeBypassesSystemProxy: true,
      directMs: null,
      directError: null,
      proxyMs: null,
      proxyError: null,
      detourSlowdownRatio: null,
    },
    llmProbe: {
      probed: false,
      providerId: 'ark',
      model: 'doubao-seed-2-0-mini-260428',
      connectAndHeadersMs: null,
      ttftMs: null,
      totalMs: null,
      reasoningTokens: null,
      cachedPromptTokens: null,
      suspectedThinkingStallMs: null,
      error: null,
    },
    waterfall: {
      sampleCount: 12,
      medianTotalMs: 540,
      p90TotalMs: 780,
      avgMicReadyMs: 55,
      avgAsrFinalMs: 110,
      avgLlmFirstTokenMs: 240,
      avgLlmDoneMs: 380,
      avgInsertMs: 45,
      fastBypassCount: 3,
    },
    remedies: [],
  }));
}

export function runSpeedDoctorProbe(): Promise<SpeedDoctorReport> {
  return invokeOrMock('run_speed_doctor_probe', undefined, () => ({
    generatedAt: new Date().toISOString(),
    grade: 'excellent',
    primaryBottleneck: 'healthyFast',
    estimatedEndToEndMs: 510,
    potentialSavingsMs: null,
    proxyEnv: {
      envProxyConfigured: true,
      systemHttpProxyEnabled: true,
      systemSocksProxyEnabled: false,
      tunInterfaceDetected: false,
      tunInterfaceNames: [],
      fakeIpHijacked: false,
      resolvedIps: ['101.126.30.8'],
      loopbackAcceleratorActive: true,
    },
    asrRace: {
      targetLabel: 'volcengine',
      host: 'openspeech.bytedance.com',
      isDomestic: true,
      isLocal: false,
      stypeBypassesSystemProxy: true,
      directMs: 38,
      directError: null,
      proxyMs: 1420,
      proxyError: null,
      detourSlowdownRatio: 37.4,
    },
    llmRace: {
      targetLabel: 'ark',
      host: 'ark.cn-beijing.volces.com',
      isDomestic: true,
      isLocal: false,
      stypeBypassesSystemProxy: true,
      directMs: 41,
      directError: null,
      proxyMs: 1580,
      proxyError: null,
      detourSlowdownRatio: 38.5,
    },
    llmProbe: {
      probed: true,
      providerId: 'ark',
      model: 'doubao-seed-2-0-mini-260428',
      connectAndHeadersMs: 36,
      ttftMs: 225,
      totalMs: 290,
      reasoningTokens: 0,
      cachedPromptTokens: 384,
      suspectedThinkingStallMs: null,
      error: null,
    },
    waterfall: {
      sampleCount: 12,
      medianTotalMs: 510,
      p90TotalMs: 760,
      avgMicReadyMs: 55,
      avgAsrFinalMs: 110,
      avgLlmFirstTokenMs: 225,
      avgLlmDoneMs: 350,
      avgInsertMs: 45,
      fastBypassCount: 3,
    },
    remedies: [],
  }));
}

export function setCredential(account: string, value: string): Promise<void> {
  return invokeOrMock('set_credential', { account, value }, () => undefined);
}

export function setActiveAsrProvider(provider: string): Promise<void> {
  return invokeOrMock('set_active_asr_provider', { provider }, () => undefined);
}

export function setActiveLlmProvider(provider: string): Promise<void> {
  return invokeOrMock('set_active_llm_provider', { provider }, () => undefined);
}

export function readCredential(account: string): Promise<string | null> {
  return invokeOrMock<string | null>('read_credential', { account }, () => null);
}

export function validateProviderCredentials(kind: 'llm' | 'asr'): Promise<ProviderCheckResult> {
  return invokeOrMock('validate_provider_credentials', { kind }, () => ({ ok: true }));
}

export function listProviderModels(kind: 'llm' | 'asr'): Promise<ProviderModelsResult> {
  return invokeOrMock('list_provider_models', { kind }, () => ({ models: kind === 'llm' ? ['gpt-4o', 'deepseek-v4-flash', 'deepseek-v4-pro'] : ['whisper-1'] }));
}

export function assistantGetModelSourceStatus(): Promise<AssistantModelSourceStatus> {
  return invokeOrMock('assistant_get_model_source_status', undefined, () => ({
    customBaseUrl: mockSettings.assistantCustomBaseUrl,
    apiKeyConfigured: false,
  }));
}

export function assistantListModels(): Promise<ProviderModelsResult> {
  return invokeOrMock('assistant_list_models', undefined, () => ({ models: ['gpt-4o', 'gpt-4.1', 'deepseek-chat'] }));
}

// ── History ────────────────────────────────────────────────────────────
export function listHistory(): Promise<DictationSession[]> {
  return invokeOrMock('list_history', undefined, () => mockHistory);
}

export function deleteHistoryEntry(id: string): Promise<void> {
  return invokeOrMock('delete_history_entry', { id }, () => {
    mockHistory = mockHistory.filter(item => item.id !== id);
  });
}

export function deleteHistoryEntries(ids: string[]): Promise<number> {
  return invokeOrMock('delete_history_entries', { ids }, () => {
    const before = mockHistory.length;
    mockHistory = mockHistory.filter(item => !ids.includes(item.id));
    return before - mockHistory.length;
  });
}

export function exportHistoryEntries(
  ids: string[],
  variant: 'raw' | 'agent' | 'both',
  targetPath: string,
): Promise<number> {
  return invokeOrMock('export_history_entries', { ids, variant, targetPath }, () => {
    void variant;
    void targetPath;
    return mockHistory.filter(item => ids.includes(item.id)).length;
  });
}

export function clearHistory(): Promise<void> {
  return invokeOrMock('clear_history', undefined, () => {
    mockHistory = [];
  });
}

export function updateHistoryFinalText(
  id: string,
  finalText: string,
): Promise<UpdateHistoryFinalTextResult> {
  return invokeOrMock('update_history_final_text', { id, finalText }, () => {
    const idx = mockHistory.findIndex(item => item.id === id);
    if (idx < 0) throw new Error('history entry not found');
    const prev = mockHistory[idx].finalText;
    const updated: DictationSession = { ...mockHistory[idx], finalText: finalText.trim() };
    mockHistory = mockHistory.map((item, i) => (i === idx ? updated : item));
    const candidates: StyleEditLearningCandidate[] = [];
    if (prev.endsWith('。') && !updated.finalText.endsWith('。')) {
      candidates.push({
        kind: 'scopedAppHabit',
        summary: '句末不加句号',
        scopeApp: updated.appName,
      });
    }
    return { session: updated, candidates };
  });
}

export function analyzeStyleEditDiff(
  before: string,
  after: string,
  appName?: string | null,
): Promise<StyleEditLearningCandidate[]> {
  return invokeOrMock(
    'analyze_style_edit_diff',
    { before, after, appName: appName ?? null },
    () => [],
  );
}

export function listPendingStyleLearning(): Promise<ObservedPostInsertEdit[]> {
  return invokeOrMock('list_pending_style_learning', {}, () => []);
}

export function dismissPendingStyleLearning(id: string): Promise<boolean> {
  return invokeOrMock('dismiss_pending_style_learning', { id }, () => true);
}

export function clearPendingStyleLearning(): Promise<void> {
  return invokeOrMock('clear_pending_style_learning', {}, () => undefined);
}

export function listAppCatalog(): Promise<AppCatalogCategory[]> {
  return invokeOrMock('list_app_catalog', {}, () => [
    {
      id: 'coding_ide',
      matchers: ['cursor', 'com.todesktop.230313mzl4w4u92', 'visual studio code', 'xcode', 'terminal', 'iterm', 'warp'],
      apps: [{ name: 'Cursor', matcher: 'com.todesktop.230313mzl4w4u92' }, { name: 'VS Code', matcher: 'com.microsoft.VSCode' }],
    },
    {
      id: 'instant_messaging',
      matchers: ['微信', 'wechat', '飞书', 'feishu', 'lark', '钉钉', 'slack', 'discord', 'telegram'],
      apps: [{ name: 'WeChat', matcher: 'com.tencent.xinWeChat' }, { name: 'Feishu', matcher: 'com.electron.lark' }],
    },
    {
      id: 'email_client',
      matchers: ['mail', 'com.apple.mail', 'outlook', 'spark', 'thunderbird'],
      apps: [{ name: 'Apple Mail', matcher: 'com.apple.mail' }, { name: 'Outlook', matcher: 'com.microsoft.Outlook' }],
    },
    {
      id: 'notes_knowledge',
      matchers: ['notion', 'obsidian', 'notes', '备忘录', 'craft', 'typora'],
      apps: [{ name: 'Notion', matcher: 'notion.id' }, { name: 'Obsidian', matcher: 'md.obsidian' }],
    },
    {
      id: 'docs_collab',
      matchers: ['word', 'wps', 'pages', 'linear', 'figma'],
      apps: [{ name: 'Linear', matcher: 'com.linear' }, { name: 'Figma', matcher: 'com.figma.Desktop' }],
    },
    {
      id: 'web_browser',
      matchers: ['google chrome', 'arc', 'safari', 'microsoft edge', 'firefox'],
      apps: [{ name: 'Chrome', matcher: 'com.google.Chrome' }, { name: 'Safari', matcher: 'com.apple.Safari' }],
    },
  ]);
}

export function insertText(text: string): Promise<InsertStatus> {
  return invokeOrMock('insert_text', { text }, () => text.trim() ? 'pasteSent' : 'failed');
}

export function insertSnippet(id: string): Promise<InsertStatus> {
  return invokeOrMock('insert_snippet', { id }, () => {
    const snippet = mockSnippets.find(item => item.id === id);
    return snippet?.body.trim() ? 'pasteSent' : 'failed';
  });
}

export function confirmPendingSnippet(id: string): Promise<InsertStatus> {
  return invokeOrMock('confirm_pending_snippet', { id }, () => id.trim() ? 'pasteSent' : 'failed');
}

export function dismissPendingSnippet(id: string): Promise<void> {
  return invokeOrMock('dismiss_pending_snippet', { id }, () => undefined);
}

export function insertHistoryEntry(id: string): Promise<InsertStatus> {
  return invokeOrMock('insert_history_entry', { id }, () => {
    const item = mockHistory.find(entry => entry.id === id);
    return item?.finalText.trim() ? 'pasteSent' : 'failed';
  });
}

export function pasteLastResult(): Promise<InsertStatus> {
  return invokeOrMock('paste_last_result', undefined, () => {
    const item = mockHistory.find(entry => entry.finalText.trim() && entry.insertStatus !== 'failed');
    return item ? 'pasteSent' : 'failed';
  });
}

export function readAudioRecording(sessionId: string): Promise<Uint8Array> {
  return invokeOrMock('read_audio_recording', { sessionId }, () => new Uint8Array());
}

// ── Snippets ───────────────────────────────────────────────────────────
export function listSnippets(): Promise<Snippet[]> {
  return invokeOrMock('list_snippets', undefined, () => [...mockSnippets]);
}

export function createSnippet(fields: {
  name: string;
  triggerPhrases: string[];
  body: string;
  appMatchers: string[];
  requiresConfirmation: boolean;
}): Promise<Snippet> {
  return invokeOrMock('create_snippet', fields, () => {
    const now = new Date().toISOString();
    const snippet: Snippet = {
      id: `snippet-new-${Date.now()}`,
      name: fields.name.trim(),
      triggerPhrases: cleanMockValues(fields.triggerPhrases),
      body: fields.body.trim(),
      appMatchers: cleanMockValues(fields.appMatchers),
      enabled: true,
      requiresConfirmation: fields.requiresConfirmation,
      createdAt: now,
      updatedAt: now,
    };
    mockSnippets = [snippet, ...mockSnippets];
    return snippet;
  });
}

export function saveSnippet(snippet: Snippet): Promise<Snippet> {
  return invokeOrMock('save_snippet', { snippet }, () => {
    const updated = { ...snippet, updatedAt: new Date().toISOString() };
    mockSnippets = mockSnippets.map(item => item.id === updated.id ? updated : item);
    return updated;
  });
}

export function deleteSnippet(id: string): Promise<void> {
  return invokeOrMock('delete_snippet', { id }, () => {
    mockSnippets = mockSnippets.filter(item => item.id !== id);
  });
}

export function setSnippetEnabled(id: string, enabled: boolean): Promise<Snippet> {
  return invokeOrMock('set_snippet_enabled', { id, enabled }, () => {
    const updated = mockSnippets.find(item => item.id === id);
    if (!updated) throw new Error('snippet not found');
    const next = { ...updated, enabled, updatedAt: new Date().toISOString() };
    mockSnippets = mockSnippets.map(item => item.id === id ? next : item);
    return next;
  });
}

export function matchSnippetTrigger(input: string, frontApp?: string | null): Promise<SnippetMatch | null> {
  return invokeOrMock('match_snippet_trigger', { input, frontApp: frontApp ?? null }, () => {
    const inputText = input.trim().toLowerCase();
    if (!inputText) return null;
    const appText = (frontApp ?? '').trim().toLowerCase();
    let best: SnippetMatch | null = null;
    let bestScore = -1;
    for (const snippet of mockSnippets) {
      if (!snippet.enabled || !mockSnippetAppMatches(snippet, appText)) continue;
      for (const trigger of snippet.triggerPhrases) {
        const triggerText = trigger.trim().toLowerCase();
        if (!triggerText || !inputText.includes(triggerText)) continue;
        const score = Array.from(triggerText).length;
        if (score > bestScore) {
          bestScore = score;
          best = {
            snippet,
            triggerPhrase: trigger.trim(),
            requiresConfirmation:
              snippet.requiresConfirmation || Array.from(snippet.body).length > 600 || Array.from(trigger.trim()).length <= 2,
          };
        }
      }
    }
    return best;
  });
}

function cleanMockValues(values: string[]): string[] {
  return Array.from(new Set(values.map(value => value.trim()).filter(Boolean)));
}

function mockSnippetAppMatches(snippet: Snippet, appText: string): boolean {
  if (snippet.appMatchers.length === 0) return true;
  if (snippet.appMatchers.some(item => ['*', 'global', 'all', '全局'].includes(item.trim().toLowerCase()))) return true;
  if (!appText) return false;
  return snippet.appMatchers.some(item => {
    const matcher = item.trim().toLowerCase();
    return matcher && (appText.includes(matcher) || matcher.includes(appText));
  });
}

// ── Style Memory ───────────────────────────────────────────────────────
export function getStyleMemory(): Promise<StyleMemoryProfile> {
  return invokeOrMock('get_style_memory', undefined, () => ({ ...mockStyleMemory }));
}

export function organizeStyleMemoryInstruction(instruction: string): Promise<StyleMemoryCandidate[]> {
  return invokeOrMock('organize_style_memory_instruction', { instruction }, () => {
    // 浏览器 mock:不走 LLM,给一个可预期的候选组合方便 UI 联调。
    const text = instruction.trim();
    if (!text) return [];
    const out: StyleMemoryCandidate[] = [{ kind: 'habit', text: text.slice(0, 40), scopeApp: null }];
    if (text.includes('别用') || text.includes('不要用')) {
      out.push({ kind: 'blocked', text: '以下是' });
    }
    if (text.includes('说成') || text.includes('→')) {
      out.push({ kind: 'replacement', text: '', wrong: '代码克斯', right: 'Codex' });
    }
    return out;
  });
}

export function saveStyleMemory(profile: StyleMemoryProfile): Promise<StyleMemoryProfile> {
  return invokeOrMock('save_style_memory', { profile }, () => {
    mockStyleMemory = {
      ...profile,
      updatedAt: new Date().toISOString(),
    };
    return { ...mockStyleMemory };
  });
}

export function clearStyleMemory(): Promise<StyleMemoryProfile> {
  return invokeOrMock('clear_style_memory', undefined, () => {
    mockStyleMemory = {
      enabled: false,
      globalSummary: '',
      appSummaries: [],
      stylePackSummaries: [],
      blockedExpressions: [],
      updatedAt: new Date().toISOString(),
    };
    return { ...mockStyleMemory };
  });
}

// ── Vocab ──────────────────────────────────────────────────────────────
export function listVocab(): Promise<DictionaryEntry[]> {
  return invokeOrMock('list_vocab', undefined, () => mockVocab);
}

export function addVocab(
  phrase: string,
  noteOrFields?: string | AddVocabFields | null,
): Promise<DictionaryEntry> {
  const fields: AddVocabFields =
    typeof noteOrFields === 'object' && noteOrFields !== null
      ? noteOrFields
      : { note: noteOrFields ?? null };
  const args = {
    phrase,
    note: fields.note ?? null,
    pronunciationAliases: fields.pronunciationAliases ?? [],
    wrongTranscripts: fields.wrongTranscripts ?? [],
    appMatchers: fields.appMatchers ?? [],
    priority: fields.priority ?? 'normal',
  };
  return invokeOrMock('add_vocab', args, () => ({
    id: `vocab-new-${Date.now()}`,
    phrase,
    note: args.note,
    pronunciationAliases: args.pronunciationAliases,
    wrongTranscripts: args.wrongTranscripts,
    appMatchers: args.appMatchers,
    priority: args.priority,
    enabled: true,
    hits: 0,
    createdAt: new Date().toISOString(),
  }));
}

export function removeVocab(id: string): Promise<void> {
  return invokeOrMock('remove_vocab', { id }, () => undefined);
}

export function setVocabEnabled(id: string, enabled: boolean): Promise<void> {
  return invokeOrMock('set_vocab_enabled', { id, enabled }, () => undefined);
}

export function listCorrectionRules(): Promise<CorrectionRule[]> {
  return invokeOrMock('list_correction_rules', undefined, () => mockCorrectionRules);
}

export function addCorrectionRule(pattern: string, replacement: string): Promise<CorrectionRule> {
  return invokeOrMock('add_correction_rule', { pattern, replacement }, () => ({
    id: `rule-new-${Date.now()}`,
    pattern,
    replacement,
    enabled: true,
    createdAt: new Date().toISOString(),
  }));
}

export function removeCorrectionRule(id: string): Promise<void> {
  return invokeOrMock('remove_correction_rule', { id }, () => undefined);
}

export function setCorrectionRuleEnabled(id: string, enabled: boolean): Promise<void> {
  return invokeOrMock('set_correction_rule_enabled', { id, enabled }, () => undefined);
}

export function listVocabPresets(): Promise<VocabPresetStore> {
  return invokeOrMock('list_vocab_presets', undefined, () => ({
    custom: [],
    overrides: [],
    disabledBuiltinPresetIds: [],
  }));
}

export function saveVocabPresets(store: VocabPresetStore): Promise<void> {
  return invokeOrMock('save_vocab_presets', { store }, () => undefined);
}

// ── Dictation lifecycle ────────────────────────────────────────────────
export function startDictation(): Promise<void> {
  return invokeOrMock('start_dictation', undefined, () => undefined);
}

export function stopDictation(): Promise<void> {
  return invokeOrMock('stop_dictation', undefined, () => undefined);
}

export function cancelDictation(): Promise<void> {
  return invokeOrMock('cancel_dictation', undefined, () => undefined);
}

export function handleWindowHotkeyEvent(
  eventType: 'keydown' | 'keyup',
  key: string,
  code: string,
  repeat: boolean,
): Promise<void> {
  return invokeOrMock(
    'handle_window_hotkey_event',
    { event_type: eventType, key, code, repeat },
    () => undefined,
  );
}

// ── Polish ─────────────────────────────────────────────────────────────
export function repolish(rawText: string, mode: PolishMode): Promise<string> {
  return invokeOrMock('repolish', { rawText, mode }, () => rawText);
}

export function repolishWithStylePack(
  rawText: string,
  mode: PolishMode,
  stylePackId: string | null,
  strategy: RepolishStrategy,
): Promise<string> {
  return invokeOrMock(
    'repolish_with_style_pack',
    { rawText, mode, stylePackId, strategy },
    () => rawText,
  );
}

export function setDefaultPolishMode(mode: PolishMode): Promise<void> {
  return invokeOrMock('set_default_polish_mode', { mode }, () => {
    const packId = `builtin.${mode}`;
    mockStylePacks = mockStylePacks.map(pack => ({
      ...pack,
      enabled: pack.id === packId ? true : pack.enabled,
      active: pack.id === packId,
    }));
    mockSettings = { ...mockSettings, activeStylePackId: packId };
    rememberMockRecentStylePack(packId);
    syncMockSettingsFromStylePacks();
    return undefined;
  });
}

export function setStyleEnabled(mode: PolishMode, enabled: boolean): Promise<void> {
  return invokeOrMock('set_style_enabled', { mode, enabled }, () => {
    const packId = `builtin.${mode}`;
    mockStylePacks = mockStylePacks.map(pack =>
      pack.id === packId ? { ...pack, enabled } : { ...pack },
    );
    syncMockSettingsFromStylePacks();
    return undefined;
  });
}

export function listStylePacks(): Promise<StylePack[]> {
  return invokeOrMock('list_style_packs', undefined, () => cloneMockStylePacks());
}

export function saveStylePack(stylePack: StylePack): Promise<StylePack> {
  return invokeOrMock('save_style_pack', { stylePack }, () => {
    mockStylePacks = mockStylePacks.map(pack => (pack.id === stylePack.id ? cloneStylePack(stylePack) : pack));
    syncMockSettingsFromStylePacks();
    return cloneStylePack(mockStylePacks.find(pack => pack.id === stylePack.id) ?? stylePack);
  });
}

export function createStylePackFromTemplate(template: StylePack): Promise<StylePack> {
  return invokeOrMock('create_style_pack_from_template', { template }, () => {
    const created: StylePack = {
      ...cloneStylePack(template),
      id: `imported-mock-${Date.now()}`,
      kind: 'imported',
      active: false,
      enabled: true,
      createdAt: new Date().toISOString(),
      updatedAt: new Date().toISOString(),
    };
    mockStylePacks = [...mockStylePacks, created];
    return cloneStylePack(created);
  });
}

export function previewStylePackRuntime(stylePack: StylePack): Promise<StylePackRuntimeDiagnostics> {
  return invokeOrMock('preview_style_pack_runtime', { stylePack }, () => composeMockStylePackRuntimeDiagnostics(stylePack));
}

export function setActiveStylePack(id: string): Promise<StylePack> {
  return invokeOrMock('set_active_style_pack', { id }, () => {
    mockStylePacks = mockStylePacks.map(pack => ({
      ...pack,
      enabled: pack.id === id ? true : pack.enabled,
      active: pack.id === id,
    }));
    mockSettings = { ...mockSettings, activeStylePackId: id };
    rememberMockRecentStylePack(id);
    syncMockSettingsFromStylePacks();
    return cloneStylePack(mockStylePacks.find(pack => pack.id === id)!);
  });
}

export function setStylePackEnabled(id: string, enabled: boolean): Promise<StylePack[]> {
  return invokeOrMock('set_style_pack_enabled', { id, enabled }, () => {
    mockStylePacks = mockStylePacks.map(pack =>
      pack.id === id ? { ...pack, enabled } : { ...pack },
    );
    syncMockSettingsFromStylePacks();
    return cloneMockStylePacks();
  });
}

export function resetBuiltinStylePack(id: string): Promise<StylePack> {
  return invokeOrMock('reset_builtin_style_pack', { id }, () => {
    const builtinDefaults = Object.fromEntries(
      makeMockDefaultBuiltinStylePacks().map(pack => [pack.id, pack]),
    ) as Record<string, StylePack>;
    const current = mockStylePacks.find(pack => pack.id === id);
    const reset = builtinDefaults[id];
    if (!current || !reset) {
      throw new Error(`style pack not found: ${id}`);
    }
    mockStylePacks = mockStylePacks.map(pack =>
      pack.id === id
        ? {
            ...reset,
            enabled: current.enabled,
            active: current.active,
          }
        : pack,
    );
    syncMockSettingsFromStylePacks();
    return cloneStylePack(mockStylePacks.find(pack => pack.id === id)!);
  });
}

export function deleteStylePack(id: string): Promise<void> {
  return invokeOrMock('delete_style_pack', { id }, () => {
    if (mockStylePacks.length <= 1) {
      throw new Error('cannot delete the last style pack');
    }
    const pack = mockStylePacks.find(item => item.id === id);
    if (!pack) {
      throw new Error(`style pack not found: ${id}`);
    }
    if (pack.kind === 'builtin' && !mockSettings.removedBuiltinStylePackIds.includes(id)) {
      mockSettings = {
        ...mockSettings,
        removedBuiltinStylePackIds: [...mockSettings.removedBuiltinStylePackIds, id],
      };
    }
    mockStylePacks = mockStylePacks.filter(pack => pack.id !== id);
    syncMockSettingsFromStylePacks();
    return undefined;
  });
}

export function restoreDefaultBuiltinStylePacks(): Promise<number> {
  return invokeOrMock('restore_default_builtin_style_packs', undefined, () => {
    const defaults = makeMockDefaultBuiltinStylePacks();
    const defaultIds = new Set(defaults.map(pack => pack.id));
    const currentById = new Map(mockStylePacks.map(pack => [pack.id, pack]));
    const resetBuiltins = defaults.map(pack => ({
      ...pack,
      enabled: currentById.get(pack.id)?.enabled ?? pack.enabled,
      active: currentById.get(pack.id)?.active ?? false,
    }));
    const nonBuiltin = mockStylePacks.filter(pack => pack.kind !== 'builtin' || !defaultIds.has(pack.id));
    mockStylePacks = [...nonBuiltin, ...resetBuiltins];
    mockSettings = {
      ...mockSettings,
      removedBuiltinStylePackIds: [],
    };
    syncMockSettingsFromStylePacks();
    return resetBuiltins.length;
  });
}

export function importStylePackFromZip(zipPath: string): Promise<StylePack> {
  return invokeOrMock('import_style_pack_from_zip', { zipPath }, () => {
    const seed = Date.now();
    const pack = {
      ...makeMockStylePack(
        `imported.mock-${seed}`,
        'imported',
        'light',
        '导入风格包',
        `从 ${zipPath.split(/[\\\\/]/).pop() || 'ZIP'} 导入的风格包`,
        '你是一个负责把口述整理成清晰、利落、适合社区分享文本的编辑，请完整保留事实，不要补充原文没有的信息。',
        ['导入', 'ZIP'],
      ),
      author: 'Imported ZIP',
    };
    mockStylePacks = [pack, ...mockStylePacks];
    syncMockSettingsFromStylePacks();
    return cloneStylePack(pack);
  });
}

export function exportStylePackToZip(id: string, targetPath: string): Promise<string> {
  return invokeOrMock('export_style_pack_to_zip', { id, targetPath }, () => targetPath);
}

// ── Permissions ────────────────────────────────────────────────────────
export function checkAccessibilityPermission(): Promise<PermissionStatus> {
  return invokeOrMock('check_accessibility_permission', undefined, () => mockPermissionFromQuery('accessibility') ?? 'granted');
}

export function requestAccessibilityPermission(): Promise<PermissionStatus> {
  return invokeOrMock('request_accessibility_permission', undefined, () => 'granted' as const);
}

export function checkMicrophonePermission(): Promise<PermissionStatus> {
  return invokeOrMock('check_microphone_permission', undefined, () => mockPermissionFromQuery('microphone') ?? 'granted');
}

export function requestMicrophonePermission(): Promise<PermissionStatus> {
  return invokeOrMock('request_microphone_permission', undefined, () => 'granted' as const);
}

export function openSystemSettings(pane: 'accessibility' | 'microphone'): Promise<void> {
  return invokeOrMock('open_system_settings', { pane }, () => undefined);
}

export function revealStypeAppInFinder(): Promise<void> {
  return invokeOrMock('reveal_stype_app_in_finder', undefined, () => undefined);
}

export function triggerMicrophonePrompt(): Promise<void> {
  return invokeOrMock('trigger_microphone_prompt', undefined, () => undefined);
}

export function restartApp(): Promise<void> {
  return invokeOrMock('restart_app', undefined, () => undefined);
}

// ── QA (划词语音问答) ───────────────────────────────────────────────────
// 详见 issue #118。后端会发 `qa:state` / `qa:dismiss` 事件；前端通过下面这些
// 命令查询与控制 QA 浮窗；改写预览确认替换走独立命令，避免自动写回。
export function getQaHotkeyLabel(): Promise<string> {
  return invokeOrMock('get_qa_hotkey_label', undefined, () => formatComboLabel(defaultQaShortcut()));
}

export function setQaHotkey(binding: QaHotkeyBinding | null): Promise<UserPreferences> {
  return invokeOrMock('set_qa_hotkey', { binding }, () => {
    mockSettings = { ...mockSettings, qaHotkey: binding };
    return { ...mockSettings };
  });
}

/** 文字指令直接提问(快捷动作/追问/关联词下钻)。浏览器 mock 是 no-op,
 *  QaPanel 在 !isTauri 下自行做本地模拟以便联调。 */
export function qaSubmitTextQuestion(question: string): Promise<void> {
  return invokeOrMock('qa_submit_text_question', { question }, () => undefined);
}

let mockReadingUntil = 0;

/** 语音朗读页:整段朗读(与 ⌘3 同引擎)。浏览器 mock 用 Web Speech 兜底。 */
export function readAloudText(text: string): Promise<void> {
  return invokeOrMock('read_aloud_text', { text }, () => {
    try {
      window.speechSynthesis.cancel();
      window.speechSynthesis.speak(new SpeechSynthesisUtterance(text));
      mockReadingUntil = Date.now() + Math.min(20000, text.length * 120);
    } catch {
      // 浏览器不支持:静默
    }
  });
}

export function readAloudStop(): Promise<void> {
  return invokeOrMock('read_aloud_stop', undefined, () => {
    try {
      window.speechSynthesis.cancel();
    } catch {
      // 静默
    }
    mockReadingUntil = 0;
  });
}

/** 标注窗:读截图文件为 base64。 */
export function screenshotReadPng(path: string): Promise<string> {
  return invokeOrMock('screenshot_read_png', { path }, () => '');
}

/** 标注窗:PNG(base64)写系统剪贴板。 */
export function screenshotCopyAnnotated(pngBase64: string): Promise<void> {
  return invokeOrMock('screenshot_copy_annotated', { pngBase64 }, () => undefined);
}

/** 标注窗:冻屏图已经画好,可以显示窗口。 */
export function screenshotAnnotateReady(): Promise<void> {
  return invokeOrMock('screenshot_annotate_ready', undefined, () => undefined);
}

export function setScreenshotAreaHotkey(binding: ShortcutBinding): Promise<UserPreferences> {
  return invokeOrMock('set_screenshot_area_hotkey', { binding }, () => {
    mockSettings = { ...mockSettings, screenshotAreaHotkey: binding };
    return { ...mockSettings };
  });
}

export function setScreenshotSaveDir(dir: string): Promise<UserPreferences> {
  return invokeOrMock('set_screenshot_save_dir', { dir }, () => {
    mockSettings = { ...mockSettings, screenshotSaveDir: dir };
    return { ...mockSettings };
  });
}

export function setScreenshotFullHotkey(binding: ShortcutBinding): Promise<UserPreferences> {
  return invokeOrMock('set_screenshot_full_hotkey', { binding }, () => {
    mockSettings = { ...mockSettings, screenshotFullHotkey: binding };
    return { ...mockSettings };
  });
}

export interface ReadAloudStatus {
  reading: boolean;
  /** idle | synthesizing(第一声未出) | playing */
  phase: string;
  /** cold | warming | ready | failed | missing */
  engine: string;
  localModelReady: boolean;
}

export function readAloudStatus(): Promise<ReadAloudStatus> {
  return invokeOrMock('read_aloud_status', undefined, () => ({
    reading: Date.now() < mockReadingUntil,
    phase: Date.now() < mockReadingUntil ? 'playing' : 'idle',
    engine: 'ready',
    localModelReady: true,
  }));
}

/** 朗读文本(发音按钮):本地 say,浏览器 mock 用 Web Speech API 兜底联调。 */
export function qaSpeakText(text: string): Promise<void> {
  return invokeOrMock('qa_speak_text', { text }, () => {
    try {
      const u = new SpeechSynthesisUtterance(text);
      window.speechSynthesis.cancel();
      window.speechSynthesis.speak(u);
    } catch {
      // 浏览器不支持:静默
    }
  });
}

export function qaStopSpeaking(): Promise<void> {
  return invokeOrMock('qa_stop_speaking', undefined, () => {
    try {
      window.speechSynthesis.cancel();
    } catch {
      // 静默
    }
  });
}

export function qaWindowDismiss(): Promise<void> {
  return invokeOrMock('qa_window_dismiss', undefined, () => undefined);
}

export function qaWindowPin(pinned: boolean): Promise<void> {
  return invokeOrMock('qa_window_pin', { pinned }, () => undefined);
}

export function qaReplaceRewritePreview(): Promise<InsertStatus> {
  return invokeOrMock('qa_replace_rewrite_preview', undefined, () => 'copiedFallback');
}

// ── Assistant (语音助手浮窗) ───────────────────────────────────────────
export function assistantSubmitTextQuestion(
  message: string,
  forceNew = false,
): Promise<void> {
  return invokeOrMock(
    'assistant_submit_text_question',
    { message, forceNew },
    () => undefined,
  );
}

export function assistantWindowDismiss(): Promise<void> {
  return invokeOrMock('assistant_window_dismiss', undefined, () => undefined);
}

export function assistantCancelCurrent(): Promise<void> {
  return invokeOrMock('assistant_cancel_current', undefined, () => undefined);
}

export function assistantNewPanelSession(): Promise<void> {
  return invokeOrMock('assistant_new_panel_session', undefined, () => undefined);
}

export function assistantPanelSnapshot(): Promise<AssistantPanelSnapshot> {
  return invokeOrMock('assistant_panel_snapshot', undefined, () => ({
    sessionId: null,
    lastAnswer: '',
  }));
}

export function assistantInsertCurrentAnswer(): Promise<InsertStatus> {
  return invokeOrMock('assistant_insert_current_answer', undefined, () => 'copiedFallback');
}

export function assistantConfirmReply(id: string, allow: boolean): Promise<boolean> {
  return invokeOrMock('assistant_confirm_reply', { id, allow }, () => true);
}

export function assistantSend(sessionId: string | null, message: string, images: string[] = []): Promise<AssistantSession> {
  return invokeOrMock('assistant_send', { sessionId, message, images }, () => ({
    id: sessionId ?? 'mock-assistant-session',
    title: '浏览器模拟会话',
    createdAt: new Date().toISOString(),
    updatedAt: new Date().toISOString(),
    pinned: false,
    summary: '',
    systemPromptSnapshot: '',
    messages: [
      {
        role: 'user',
        content: message,
        images,
        createdAt: new Date().toISOString(),
      },
      {
        role: 'assistant',
        content: '这是浏览器模式的助手模拟回答。',
        usage: { promptTokens: 120, completionTokens: 38, totalTokens: 158 },
        createdAt: new Date().toISOString(),
      },
    ],
  }));
}

export function setAssistantHotkey(binding: ShortcutBinding | null): Promise<UserPreferences> {
  return invokeOrMock('set_assistant_hotkey', { binding }, () => {
    mockSettings = { ...mockSettings, assistantHotkey: binding };
    return { ...mockSettings };
  });
}

export function setAssistantHotkeyMode(mode: 'hold' | 'toggle'): Promise<UserPreferences> {
  return invokeOrMock('set_assistant_hotkey_mode', { mode }, () => {
    mockSettings = { ...mockSettings, assistantHotkeyMode: mode };
    return { ...mockSettings };
  });
}

// ── 助手主窗口管理页（会话/记忆/skill/模型/行为设置） ───────────────────
const MOCK_ASSISTANT_SESSIONS: AssistantSessionIndexEntry[] = [
  { id: 'mock-s1', title: '帮我打开项目文档', createdAt: new Date().toISOString(), updatedAt: new Date().toISOString(), pinned: true, summary: '打开文档并总结下一步' },
  { id: 'mock-s2', title: '介绍一下你自己', createdAt: new Date().toISOString(), updatedAt: new Date().toISOString(), pinned: false, summary: '' },
];

export function assistantListSessions(): Promise<AssistantSessionIndexEntry[]> {
  return invokeOrMock('assistant_list_sessions', undefined, () => [...MOCK_ASSISTANT_SESSIONS].sort(compareAssistantSessionIndex));
}

export function assistantGetSession(id: string): Promise<AssistantSession | null> {
  return invokeOrMock('assistant_get_session', { id }, () => ({
    id,
    title: '浏览器模拟会话',
    createdAt: new Date().toISOString(),
    updatedAt: new Date().toISOString(),
    pinned: MOCK_ASSISTANT_SESSIONS.find(item => item.id === id)?.pinned ?? false,
    summary: '',
    systemPromptSnapshot: '',
    messages: [
      { role: 'user', content: '介绍一下你自己', createdAt: new Date().toISOString() },
      { role: 'assistant', content: '我是 Stype 内置语音助手，随时为你服务。', usage: { promptTokens: 86, completionTokens: 24, totalTokens: 110 }, createdAt: new Date().toISOString() },
    ],
  }));
}

export function assistantDeleteSession(id: string): Promise<boolean> {
  return invokeOrMock('assistant_delete_session', { id }, () => true);
}

export function assistantDeleteSessions(ids: string[]): Promise<number> {
  return invokeOrMock('assistant_delete_sessions', { ids }, () => ids.length);
}

export function assistantRenameSession(id: string, title: string): Promise<AssistantSession | null> {
  return invokeOrMock('assistant_rename_session', { id, title }, () => ({
    id,
    title,
    createdAt: new Date().toISOString(),
    updatedAt: new Date().toISOString(),
    pinned: MOCK_ASSISTANT_SESSIONS.find(item => item.id === id)?.pinned ?? false,
    summary: '',
    systemPromptSnapshot: '',
    messages: [
      { role: 'user', content: '介绍一下你自己', createdAt: new Date().toISOString() },
      { role: 'assistant', content: '我是 Stype 内置语音助手，随时为你服务。', usage: { promptTokens: 86, completionTokens: 24, totalTokens: 110 }, createdAt: new Date().toISOString() },
    ],
  }));
}

export function assistantSetSessionPinned(id: string, pinned: boolean): Promise<AssistantSession | null> {
  return invokeOrMock('assistant_set_session_pinned', { id, pinned }, () => {
    const index = MOCK_ASSISTANT_SESSIONS.find(item => item.id === id);
    if (!index) return null;
    index.pinned = pinned;
    return {
      id,
      title: index.title,
      createdAt: index.createdAt,
      updatedAt: index.updatedAt,
      pinned,
      summary: index.summary,
      systemPromptSnapshot: '',
      messages: [
        { role: 'user', content: '介绍一下你自己', createdAt: new Date().toISOString() },
        { role: 'assistant', content: '我是 Stype 内置语音助手，随时为你服务。', usage: { promptTokens: 86, completionTokens: 24, totalTokens: 110 }, createdAt: new Date().toISOString() },
      ],
    };
  });
}

function compareAssistantSessionIndex(a: AssistantSessionIndexEntry, b: AssistantSessionIndexEntry): number {
  if (Boolean(a.pinned) !== Boolean(b.pinned)) return a.pinned ? -1 : 1;
  const updated = b.updatedAt.localeCompare(a.updatedAt);
  return updated === 0 ? a.id.localeCompare(b.id) : updated;
}

export function assistantSessionMarkdown(id: string): Promise<string | null> {
  return invokeOrMock('assistant_session_markdown', { id }, () => (
    `# 浏览器模拟会话\n\n- Session: \`${id}\`\n\n## 用户\n\n介绍一下你自己\n\n## 助手\n\n我是 Stype 内置语音助手，随时为你服务。\n`
  ));
}

export async function assistantExportSessionMarkdown(
  id: string,
  suggestedFileName: string,
): Promise<string | null> {
  if (!isTauri) return `~/Downloads/${suggestedFileName}`;
  const { save } = await import('@tauri-apps/plugin-dialog');
  const target = await save({
    defaultPath: suggestedFileName,
    filters: [{ name: 'Markdown', extensions: ['md'] }],
  });
  if (!target) return null;
  return invokeOrMock('assistant_export_session_markdown', { id, targetPath: target }, () => target);
}

export function assistantReadMemoryFiles(): Promise<AssistantMemoryFiles> {
  return invokeOrMock('assistant_read_memory_files', undefined, () => ({
    persona: '你是 Stype 内置语音助手。回答要简洁、可执行，必要时使用工具。',
    memory: '',
    user: '我叫 Dalan，是 Stype 项目的开发者，喜欢简洁直接的回答风格',
  }));
}

export function assistantWritePersona(content: string): Promise<string> {
  return invokeOrMock('assistant_write_persona', { content }, () => content);
}

export function assistantWriteMemoryFile(target: MemoryTarget, content: string): Promise<string> {
  return invokeOrMock('assistant_write_memory_file', { target, content }, () => content);
}

export function assistantListSkills(): Promise<AssistantSkillSummary[]> {
  return invokeOrMock('assistant_list_skills', undefined, () => [
    { name: 'mchat', description: '通过 mchat 给联系人发消息、查未读', enabled: true },
  ]);
}

export function assistantViewSkill(name: string): Promise<AssistantSkill> {
  return invokeOrMock('assistant_view_skill', { name }, () => ({
    name,
    description: '通过 mchat 给联系人发消息、查未读',
    allowedCommands: ['mchat send', 'mchat unread'],
    enabled: true,
    body: '# 给某人发消息\nmchat send <联系人名> "<内容>"',
    path: `~/Library/Application Support/OpenLess/assistant/skills/${name}/SKILL.md`,
  }));
}

export function assistantWriteSkill(name: string, content: string): Promise<AssistantSkill> {
  return invokeOrMock('assistant_write_skill', { name, content }, () => ({
    name,
    description: '',
    allowedCommands: [],
    enabled: true,
    body: content,
    path: `~/Library/Application Support/OpenLess/assistant/skills/${name}/SKILL.md`,
  }));
}

export function setAssistantModelId(modelId: string): Promise<UserPreferences> {
  return invokeOrMock('set_assistant_model_id', { modelId }, () => {
    mockSettings = { ...mockSettings, assistantModelId: modelId };
    return { ...mockSettings };
  });
}

export function setAssistantCustomBaseUrl(baseUrl: string): Promise<UserPreferences> {
  return invokeOrMock('set_assistant_custom_base_url', { baseUrl }, () => {
    mockSettings = { ...mockSettings, assistantCustomBaseUrl: baseUrl };
    return { ...mockSettings };
  });
}

export function setAssistantApiKey(apiKey: string): Promise<void> {
  return invokeOrMock('set_assistant_api_key', { apiKey }, () => undefined);
}

export function setAssistantExpertModelId(modelId: string): Promise<UserPreferences> {
  return invokeOrMock('set_assistant_expert_model_id', { modelId }, () => {
    mockSettings = { ...mockSettings, assistantExpertModelId: modelId };
    return { ...mockSettings };
  });
}

export function setAssistantExpertMode(enabled: boolean): Promise<UserPreferences> {
  return invokeOrMock('set_assistant_expert_mode', { enabled }, () => {
    mockSettings = { ...mockSettings, assistantExpertMode: enabled };
    return { ...mockSettings };
  });
}

export function setAssistantAuxModelId(modelId: string): Promise<UserPreferences> {
  return invokeOrMock('set_assistant_aux_model_id', { modelId }, () => {
    mockSettings = { ...mockSettings, assistantAuxModelId: modelId };
    return { ...mockSettings };
  });
}

export function setAssistantAutoSpeak(enabled: boolean): Promise<UserPreferences> {
  return invokeOrMock('set_assistant_auto_speak', { enabled }, () => {
    mockSettings = { ...mockSettings, assistantAutoSpeak: enabled };
    return { ...mockSettings };
  });
}

export function setAssistantResetMinutes(minutes: number): Promise<UserPreferences> {
  return invokeOrMock('set_assistant_reset_minutes', { minutes }, () => {
    mockSettings = { ...mockSettings, assistantResetMinutes: minutes };
    return { ...mockSettings };
  });
}

export function setAssistantCloudTts(enabled: boolean): Promise<UserPreferences> {
  return invokeOrMock('set_assistant_cloud_tts', { enabled }, () => {
    mockSettings = { ...mockSettings, assistantCloudTts: enabled };
    return { ...mockSettings };
  });
}

export function revealAssistantSkillsDir(): Promise<void> {
  return invokeOrMock('assistant_reveal_skills_dir', undefined, () => undefined);
}

// ── Combo Hotkey (自定义录音组合键) ───────────────────────────────────
export function validateComboHotkey(binding: ComboBinding): Promise<void> {
  return invokeOrMock('validate_combo_hotkey', { binding }, () => undefined);
}

export function setComboHotkey(binding: ComboBinding): Promise<void> {
  return invokeOrMock('set_combo_hotkey', { binding }, () => undefined);
}

export function validateShortcutBinding(binding: ShortcutBinding): Promise<void> {
  return invokeOrMock('validate_shortcut_binding', { binding }, () => undefined);
}

export function setDictationHotkey(binding: ShortcutBinding): Promise<void> {
  return invokeOrMock('set_dictation_hotkey', { binding }, () => undefined);
}

export function setTranslationHotkey(binding: ShortcutBinding): Promise<void> {
  return invokeOrMock('set_translation_hotkey', { binding }, () => undefined);
}

export function setSwitchStyleHotkey(binding: ShortcutBinding): Promise<void> {
  return invokeOrMock('set_switch_style_hotkey', { binding }, () => undefined);
}

export function setOpenAppHotkey(binding: ShortcutBinding): Promise<void> {
  return invokeOrMock('set_open_app_hotkey', { binding }, () => undefined);
}

export function setSceneRecognitionHotkey(binding: ShortcutBinding): Promise<UserPreferences> {
  return invokeOrMock('set_scene_recognition_hotkey', { binding }, () => {
    mockSettings = { ...mockSettings, sceneRecognitionHotkey: binding };
    return { ...mockSettings };
  });
}

export function setOutputLengthLevelHotkey(level: number, binding: ShortcutBinding): Promise<UserPreferences> {
  return invokeOrMock('set_output_length_level_hotkey', { level, binding }, () => {
    const outputLengthLevelHotkeys = [...mockSettings.outputLengthLevelHotkeys];
    outputLengthLevelHotkeys[Math.max(1, Math.min(7, level)) - 1] = binding;
    mockSettings = { ...mockSettings, outputLengthLevelHotkeys };
    return { ...mockSettings };
  });
}

export function setPasteLastResultHotkey(binding: ShortcutBinding): Promise<UserPreferences> {
  return invokeOrMock('set_paste_last_result_hotkey', { binding }, () => {
    mockSettings = { ...mockSettings, pasteLastResultHotkey: binding };
    return { ...mockSettings };
  });
}

export function setAcceptSceneSuggestionHotkey(binding: ShortcutBinding): Promise<UserPreferences> {
  return invokeOrMock('set_accept_scene_suggestion_hotkey', { binding }, () => {
    mockSettings = { ...mockSettings, acceptSceneSuggestionHotkey: binding };
    return { ...mockSettings };
  });
}

export function setRawModeHotkey(binding: ShortcutBinding): Promise<UserPreferences> {
  return invokeOrMock('set_raw_mode_hotkey', { binding }, () => {
    mockSettings = { ...mockSettings, rawModeHotkey: binding };
    return { ...mockSettings };
  });
}

export function setAiCommandHotkey(binding: ShortcutBinding): Promise<UserPreferences> {
  return invokeOrMock('set_ai_command_hotkey', { binding }, () => {
    mockSettings = { ...mockSettings, aiCommandHotkey: binding };
    return { ...mockSettings };
  });
}

export function setReadAloudHotkey(binding: ShortcutBinding): Promise<UserPreferences> {
  return invokeOrMock('set_read_aloud_hotkey', { binding }, () => {
    mockSettings = { ...mockSettings, readAloudHotkey: binding };
    return { ...mockSettings };
  });
}

export function setShortcutRecordingActive(active: boolean): Promise<void> {
  return invokeOrMock('set_shortcut_recording_active', { active }, () => undefined);
}

export async function openExternal(url: string): Promise<void> {
  if (!isTauri) {
    window.open(url, '_blank', 'noopener,noreferrer');
    return;
  }
  const { open } = await import('@tauri-apps/plugin-shell');
  await open(url);
}

/**
 * 让用户选 save 路径并把当前会话日志（openless.log）复制过去。
 * 浏览器开发模式下走 mock 不实际写盘。返回最终 save 的绝对路径，取消选择则返回 null。
 */
export async function exportErrorLog(suggestedFileName: string): Promise<string | null> {
  if (!isTauri) {
    return `~/Downloads/${suggestedFileName}`;
  }
  const { save } = await import('@tauri-apps/plugin-dialog');
  const target = await save({
    defaultPath: suggestedFileName,
    filters: [{ name: 'Log', extensions: ['log', 'txt'] }],
  });
  if (!target) return null;
  await invokeOrMock<void>('export_error_log', { targetPath: target }, () => undefined);
  return target;
}

// ── Stype 2.0 (Liquid Mind) IPC Bridge ─────────────────────────────────

export function searchHistoryEntries(query: string, limit = 200): Promise<DictationSession[]> {
  return invokeOrMock('search_history_entries', { query, limit }, () => {
    const q = query.trim().toLowerCase();
    if (!q) return [...mockHistory].slice(0, limit);
    return mockHistory
      .filter(s => s.finalText.toLowerCase().includes(q) || s.rawTranscript.toLowerCase().includes(q) || (s.appName || '').toLowerCase().includes(q))
      .slice(0, limit);
  });
}

export function getSessionTrace(sessionId: string): Promise<SessionTraceDag | null> {
  return invokeOrMock('get_session_trace', { sessionId }, () => ({
    sessionId,
    trackMode: 'express',
    warmStreamHit: true,
    preRollMs: 320,
    audioArchived: true,
    airGapEnforced: false,
    airGapMatchedApp: null,
    metaCommandsApplied: [],
    lexiconHits: [],
    workspaceSymbolsInjected: 8,
    sceneMatchReason: 'frontmost_app',
    skillBadge: 'builtin.structured',
    truthLockStatus: 'verified',
    stages: [
      { stage: 'captureAndAirGap', status: 'applied', durationMs: 2, summary: 'Focus captured · Air-Gap clear', details: [] },
      { stage: 'audioAndVault', status: 'applied', durationMs: 310, summary: 'Warm stream hit (320ms pre-roll) · 24h WAV archived', details: [] },
      { stage: 'spokenMetaCommand', status: 'bypassed', durationMs: 1, summary: 'No spoken directive triggered', details: [] },
      { stage: 'phoneticAndWorkspaceLexicon', status: 'applied', durationMs: 3, summary: '8 workspace symbols injected', details: [] },
      { stage: 'dualTrackTransform', status: 'applied', durationMs: 340, summary: 'Express polish completed', details: [] },
      { stage: 'semanticTruthLock', status: 'applied', durationMs: 1, summary: 'Numeric & polarity anchors verified', details: [] },
      { stage: 'targetInsertion', status: 'applied', durationMs: 8, summary: 'Inserted into focused control', details: [] },
    ],
  }));
}

export function getV2StorageHealth(): Promise<StorageHealthStats | null> {
  return invokeOrMock('get_v2_storage_health', undefined, () => ({
    dbPath: '~/Library/Application Support/OpenLess/stype_v2.db',
    schemaVersion: 1,
    historyCount: mockHistory.length,
    lexiconCount: mockVocab.length,
    traceCount: mockHistory.length,
    audioVaultCount: 3,
  }));
}

export function hasAudioRecording(sessionId: string): Promise<boolean> {
  return invokeOrMock('has_audio_recording', { sessionId }, () => Boolean(sessionId));
}

export function retranscribeHistoryEntry(sessionId: string): Promise<DictationSession> {
  return invokeOrMock('retranscribe_history_entry', { sessionId }, () => {
    const found = mockHistory.find(h => h.id === sessionId) ?? mockHistory[0];
    return { ...found };
  });
}

export async function importVocabFromFile(): Promise<VocabBatchImportResult | null> {
  if (!isTauri) {
    return {
      detectedFormat: 'rime_yaml',
      parsedCount: 42,
      addedCount: 38,
      skippedDuplicates: 4,
    };
  }
  const { open } = await import('@tauri-apps/plugin-dialog');
  const selected = await open({
    multiple: false,
    filters: [
      {
        name: 'Lexicon (.scel / .yaml / .csv / .txt)',
        extensions: ['scel', 'yaml', 'yml', 'csv', 'tsv', 'txt'],
      },
    ],
  });
  if (!selected || Array.isArray(selected)) return null;
  return invokeOrMock('import_vocab_from_file', { path: selected }, () => ({
    detectedFormat: 'rime_yaml',
    parsedCount: 0,
    addedCount: 0,
    skippedDuplicates: 0,
  }));
}

export async function exportVocabToFile(
  format: 'rime' | 'csv' = 'rime',
): Promise<{ path: string; count: number } | null> {
  const defaultName = format === 'csv' ? 'stype_vocab.csv' : 'stype_custom.dict.yaml';
  if (!isTauri) {
    return { path: `~/Downloads/${defaultName}`, count: mockVocab.length };
  }
  const { save } = await import('@tauri-apps/plugin-dialog');
  const target = await save({
    defaultPath: defaultName,
    filters: format === 'csv'
      ? [{ name: 'CSV', extensions: ['csv'] }]
      : [{ name: 'Rime Dict YAML', extensions: ['yaml', 'yml'] }],
  });
  if (!target) return null;
  const count = await invokeOrMock<number>('export_vocab_to_file', { path: target, format }, () => 0);
  return { path: target, count };
}

export function computeTruthLockDiff(
  rawText: string,
  finalText: string,
  lockedTerms: string[] = [],
  isTranslation = false,
): Promise<TruthLockAuditResult> {
  return invokeOrMock(
    'compute_truth_lock_diff',
    { rawText, finalText, lockedTerms, isTranslation },
    () => ({
      status: rawText.trim() && finalText.trim() ? 'verified' : 'skipped',
      lockedAnchors: [],
      missingNumbers: [],
      missingLockedTerms: [],
      negationDropped: false,
      diffSegments: rawText === finalText
        ? [{ op: 'equal', text: finalText }]
        : [
            ...(rawText ? [{ op: 'delete' as const, text: rawText }] : []),
            ...(finalText ? [{ op: 'insert' as const, text: finalText }] : []),
          ],
    }),
  );
}

export function executeInlineVoiceCommand(
  instruction: string,
  selectedText?: string | null,
): Promise<InlineCommandExecutionResult> {
  return invokeOrMock(
    'execute_inline_voice_command',
    { instruction, selectedText: selectedText ?? null },
    () => ({
      mode: selectedText && selectedText.trim() ? 'selectionRewrite' : 'cursorGenerate',
      outputText: selectedText && selectedText.trim()
        ? `${selectedText.trim()}\n\n[${instruction.trim()}]`
        : `[AI] ${instruction.trim()}`,
      diffSegments: [{ op: 'insert', text: instruction.trim() }],
    }),
  );
}

export function toggleDictationCommandMode(): Promise<boolean> {
  return invokeOrMock('toggle_dictation_command_mode', undefined, () => true);
}

export function inspectHotkeyConflicts(): Promise<HotkeyConflictReport> {
  return invokeOrMock('inspect_hotkey_conflicts', undefined, () => ({
    activeTrigger: mockSettings.hotkey.trigger,
    activeMode: mockSettings.hotkey.mode,
    exclusiveTakeoverEnabled: Boolean(mockSettings.exclusiveHotkeyTakeover),
    hasActiveConflict: !mockSettings.exclusiveHotkeyTakeover,
    conflicts: [
      {
        id: 'claude_double_option',
        appName: 'Claude Desktop',
        shortcutLabel: 'Double-Tap Option (⌥⌥)',
        gesture: 'doubleTap',
        severity: mockSettings.exclusiveHotkeyTakeover ? 'resolved' : 'high',
        detail: 'Claude Desktop listens for Double-Tap Option.',
        canTakeover: true,
        takenOver: Boolean(mockSettings.exclusiveHotkeyTakeover),
        settingsPane: null,
      },
    ],
    recommendedCleanTriggers: ['rightCommand', 'rightControl'],
  }));
}

export function resolveHotkeyConflict(
  action: 'takeover' | 'restoreTakeover' | 'rebind' | 'enableOmni4In1',
  opts?: {
    conflictId?: string;
    targetTrigger?: HotkeyTrigger;
    enableOmniMode?: boolean;
  },
): Promise<HotkeyConflictReport> {
  return invokeOrMock(
    'resolve_hotkey_conflict',
    {
      action,
      conflictId: opts?.conflictId ?? null,
      targetTrigger: opts?.targetTrigger ?? null,
      enableOmniMode: opts?.enableOmniMode ?? true,
    },
    () => {
      if (action === 'takeover') {
        mockSettings = {
          ...mockSettings,
          exclusiveHotkeyTakeover: true,
          hotkey: { ...mockSettings.hotkey, mode: 'tapOrHold' },
        };
      } else if (action === 'restoreTakeover') {
        mockSettings = { ...mockSettings, exclusiveHotkeyTakeover: false };
      } else if (action === 'rebind' && opts?.targetTrigger) {
        mockSettings = {
          ...mockSettings,
          hotkey: { ...mockSettings.hotkey, trigger: opts.targetTrigger, mode: 'tapOrHold' },
        };
      } else if (action === 'enableOmni4In1') {
        mockSettings = {
          ...mockSettings,
          hotkey: { ...mockSettings.hotkey, mode: 'tapOrHold' },
        };
      }
      return {
        activeTrigger: mockSettings.hotkey.trigger,
        activeMode: mockSettings.hotkey.mode,
        exclusiveTakeoverEnabled: Boolean(mockSettings.exclusiveHotkeyTakeover),
        hasActiveConflict: false,
        conflicts: [],
        recommendedCleanTriggers: ['rightCommand', 'rightControl'],
      };
    },
  );
}

import type {
  AudioVaultSummary,
  CapsuleMorphPayload,
  DiscoveredLexiconSource,
  McpServerSelfTestResult,
  PhoneticLexiconTestResult,
  RunningHostApp,
  WorkspaceRadarInspection,
} from './types';

export function scanLocalLexiconSources(): Promise<DiscoveredLexiconSource[]> {
  return invokeOrMock('scan_local_lexicon_sources', undefined, () => [
    {
      id: 'macos_text_replacements',
      kind: 'macosSystem',
      title: 'macOS / iPhone 系统文本替换',
      pathLabel: '~/Library/Preferences/.GlobalPreferences.plist',
      estimatedCount: 18,
      samplePhrases: ['Stype', 'SOPC', 'FinalizeOrderGuard'],
    },
  ]);
}

export function importDiscoveredLexiconSource(sourceId: string): Promise<VocabBatchImportResult> {
  return invokeOrMock('import_discovered_lexicon_source', { sourceId }, () => ({
    detectedFormat: 'macos_text_replacements',
    parsedCount: 18,
    addedCount: 16,
    skippedDuplicates: 2,
  }));
}

export function capsuleApplySurgicalEdit(): Promise<string> {
  return invokeOrMock('capsule_apply_surgical_edit', undefined, () => '');
}

export function capsuleDiscardSurgicalEdit(): Promise<void> {
  return invokeOrMock('capsule_discard_surgical_edit', undefined, () => undefined);
}

export function capsuleRefineSurgicalEdit(): Promise<void> {
  return invokeOrMock('capsule_refine_surgical_edit', undefined, () => undefined);
}

export function capsuleOfflineRescueRetry(): Promise<string> {
  return invokeOrMock('capsule_offline_rescue_retry', undefined, () => '');
}

export function capsuleRevertXrayToRaw(): Promise<string> {
  return invokeOrMock('capsule_revert_xray_to_raw', undefined, () => '');
}

export function capsuleAcceptLearnedEdit(editId: string): Promise<string> {
  return invokeOrMock('capsule_accept_learned_edit', { editId }, () => '');
}

export async function openMainWindowToLocalAsr(): Promise<void> {
  if (!isTauri) return;
  try {
    const { WebviewWindow } = await import('@tauri-apps/api/webviewWindow');
    const main = await WebviewWindow.getByLabel('main');
    if (main) {
      await main.show();
      await main.setFocus();
    }
    const { emit } = await import('@tauri-apps/api/event');
    await emit('main:open-local-asr');
  } catch (error) {
    console.warn('[ipc] openMainWindowToLocalAsr failed', error);
  }
}

export function syncV2StorageNow(): Promise<StorageHealthStats | null> {
  return invokeOrMock('sync_v2_storage_now', undefined, () => ({
    dbPath: '~/Library/Application Support/OpenLess/stype_v2.db',
    schemaVersion: 1,
    historyCount: mockHistory.length,
    lexiconCount: mockVocab.length,
    traceCount: mockHistory.length,
    audioVaultCount: 2,
  }));
}

export function getAudioVaultSummary(): Promise<AudioVaultSummary> {
  return invokeOrMock('get_audio_vault_summary', undefined, () => ({
    recordingCount: 2,
    totalBytes: 384_000,
    retentionHours: 24,
  }));
}

export function clearAudioVault(): Promise<number> {
  return invokeOrMock('clear_audio_vault', undefined, () => 2);
}

export function inspectWorkspaceSymbolRadar(): Promise<WorkspaceRadarInspection> {
  return invokeOrMock('inspect_workspace_symbol_radar', undefined, () => ({
    enabled: Boolean(mockSettings.workspaceSymbolRadarEnabled ?? true),
    detectedApp: 'Antigravity',
    activeRoot: '~/Desktop/myappcode/Stype-1.3.22',
    activeFile: 'OmniCommandHub.tsx',
    symbols: ['FinalizeOrderGuard', 'OmniCommandHub', 'TruthLockAuditResult', 'CapsulePayload'],
    configuredRoots: mockSettings.workspaceSymbolRoots ?? [],
  }));
}

export function testPhoneticLexicon(sampleText: string): Promise<PhoneticLexiconTestResult> {
  return invokeOrMock('test_phonetic_lexicon', { sampleText }, () => ({
    inputText: sampleText,
    outputText: sampleText.replace(/cloud/gi, 'Claude').replace(/supabaze/gi, 'Supabase'),
    hits: sampleText.toLowerCase().includes('cloud')
      ? [{ from: 'cloud', to: 'Claude', matchKind: 'builtinHomophone' }]
      : [],
    dictionaryCount: mockVocab.length,
  }));
}

export function probeMcpServerStatus(): Promise<McpServerSelfTestResult> {
  return invokeOrMock('probe_mcp_server_status', undefined, () => ({
    ok: true,
    protocolVersion: '2024-11-05',
    executablePath: '/Applications/Stype.app/Contents/MacOS/openless',
    toolNames: [
      'stype_status',
      'stype_get_recent_dictations',
      'stype_search_dictations',
      'stype_get_personal_lexicon',
      'stype_speak_prompt',
      'stype_voice_ask_developer',
    ],
    historyCount: mockHistory.length,
    lexiconCount: mockVocab.length,
    latencyMs: 2,
  }));
}

export function listRunningHostApps(): Promise<RunningHostApp[]> {
  return invokeOrMock('list_running_host_apps', undefined, () => [
    { name: '微信', bundleId: 'com.tencent.xinwechat', matcher: 'com.tencent.xinwechat', isPreset: false },
    { name: '1Password', bundleId: 'com.1password', matcher: 'com.1password', isPreset: true },
    { name: 'Cursor', bundleId: 'com.todesktop.230313mzl4w4u92', matcher: 'com.todesktop.230313mzl4w4u92', isPreset: true },
    { name: 'Claude', bundleId: 'com.anthropic.claudefordesktop', matcher: 'com.anthropic.claudefordesktop', isPreset: false },
  ]);
}

export { isTauri };
