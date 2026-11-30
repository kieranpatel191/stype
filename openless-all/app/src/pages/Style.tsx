import { type CSSProperties, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  createStylePackFromTemplate,
  deleteStylePack,
  exportStylePackToZip,
  getSettings,
  importStylePackFromZip,
  isTauri,
  listAppCatalog,
  listStylePacks,
  previewStylePackRuntime,
  resetBuiltinStylePack,
  restoreDefaultBuiltinStylePacks,
  saveStylePack,
  setActiveStylePack,
  setSceneRecognitionMode,
  upsertSceneRecognitionRule,
} from '../lib/ipc';
import type {
  AppCatalogCategory,
  ExpertProfile,
  ExpertProfileKind,
  PolishMode,
  SceneRecognitionMode,
  SceneRecognitionPrefs,
  SceneRecognitionRule,
  SceneRecognitionRuleMode,
  StylePack,
  StylePackExample,
  StylePackRuntimeDiagnostics,
} from '../lib/types';
import { Btn, Card, PageHeader, Pill } from './_atoms';
import { Icon } from '../components/Icon';
import { SavedToast, type SaveToastState } from '../components/SavedToast';

type BusyAction =
  | 'loading'
  | 'saving'
  | 'importing'
  | 'exporting'
  | 'activating'
  | 'resetting'
  | 'restoring'
  | 'deleting'
  | 'creating'
  | null;

const BUILTIN_RAW_ID = 'builtin.raw';
const BUILTIN_BODY_ORDER = [
  'builtin.light',
  'builtin.structured',
  'builtin.formal',
  'builtin.expert.coding_agent',
  'builtin.expert.web_design',
  'builtin.expert.visual_prompt',
  'builtin.expert.fashion_art',
  'builtin.expert.product_prd',
  'builtin.expert.brand_ops',
  'builtin.expert.project_producer',
  'builtin.expert.social_reply',
];

const NEW_PACK_TEMPLATE_BASE: Omit<StylePack, 'id' | 'createdAt' | 'updatedAt'> = {
  name: '',
  description: '',
  author: null,
  version: '1.0.0',
  kind: 'imported',
  baseMode: 'structured',
  prompt: '',
  appProfileIds: [],
  toneInstruction: '',
  formatInstruction: '',
  expertProfile: defaultExpertProfile('hybrid'),
  examples: [],
  tags: ['Agent Brief'],
  iconPath: null,
  enabled: true,
  active: false,
  recommendedModel: null,
  compatibleAppVersion: null,
};

function defaultExpertProfile(kind: ExpertProfileKind = 'hybrid'): ExpertProfile {
  return {
    kind,
    roleIdentity: '',
    useCases: [],
    userPhrases: [],
    outputGoal: '',
    outputLengthLevel: 4,
    voicePersonality: '',
    outputStructure: [],
    guardrails: [],
    examples: [],
    triggerSuggestions: [],
  };
}

function cloneExpertProfile(profile: ExpertProfile | null | undefined): ExpertProfile | null {
  if (!profile) return null;
  return {
    ...profile,
    outputLengthLevel: clampExpertOutputLength(profile.outputLengthLevel),
    useCases: [...profile.useCases],
    userPhrases: [...profile.userPhrases],
    outputStructure: [...profile.outputStructure],
    guardrails: [...profile.guardrails],
    triggerSuggestions: [...profile.triggerSuggestions],
    examples: profile.examples.map(example => ({ ...example })),
  };
}

function clonePack(pack: StylePack): StylePack {
  return {
    ...pack,
    tags: [...pack.tags],
    appProfileIds: [...(pack.appProfileIds ?? [])],
    expertProfile: cloneExpertProfile(pack.expertProfile),
    examples: pack.examples.map(example => ({ ...example })),
  };
}

function editableFingerprint(pack: StylePack | null): string {
  if (!pack) return '';
  return JSON.stringify({
    name: pack.name,
    description: pack.description,
    author: pack.author ?? '',
    version: pack.version,
    prompt: pack.prompt,
    appProfileIds: pack.appProfileIds ?? [],
    toneInstruction: pack.toneInstruction ?? '',
    formatInstruction: pack.formatInstruction ?? '',
    expertProfile: pack.expertProfile ?? null,
    examples: pack.examples,
    tags: pack.tags,
    recommendedModel: pack.recommendedModel ?? '',
    compatibleAppVersion: pack.compatibleAppVersion ?? '',
  });
}

function blankExample(): StylePackExample {
  return {
    title: '',
    input: '',
    output: '',
  };
}

function modeTone(mode: PolishMode): 'default' | 'blue' | 'ok' | 'outline' | 'dark' {
  if (mode === 'raw') return 'outline';
  if (mode === 'light') return 'blue';
  if (mode === 'structured') return 'ok';
  return 'dark';
}

function isExpertPack(pack: StylePack): boolean {
  return Boolean(pack.expertProfile) || pack.id.startsWith('builtin.expert.') || pack.tags.includes('Agent Brief');
}

function sanitizeZipFileName(name: string) {
  const trimmed = name.trim() || 'style-pack';
  return trimmed.replace(/[<>:"/\\|?*]+/g, '-').replace(/\s+/g, '-').toLowerCase();
}

function sceneRuleIdForPack(packId: string): string {
  return `scene-${packId.replace(/[^a-z0-9_.-]/gi, '-')}`;
}

function defaultSceneRuleForPack(pack: StylePack, excludePhrases: string[] = ['raw input', 'no polish', 'do not rewrite']): SceneRecognitionRule {
  const profile = pack.expertProfile ?? null;
  const humanExpression = profile?.kind === 'humanExpression';
  return {
    id: sceneRuleIdForPack(pack.id),
    label: pack.name,
    enabled: true,
    mode: 'followGlobal',
    stylePackId: pack.id,
    appMatchers: pack.appProfileIds ?? [],
    triggerPhrases: profile?.triggerSuggestions ?? [],
    excludePhrases,
    minConfidence: humanExpression ? 76 : 68,
  };
}

function clampSceneConfidence(value: number): number {
  if (!Number.isFinite(value)) return 70;
  return Math.max(1, Math.min(100, Math.round(value)));
}

function clampExpertOutputLength(value: number | undefined): number {
  if (!Number.isFinite(value)) return 4;
  return Math.max(1, Math.min(7, Math.round(value as number)));
}

function splitSceneList(value: string): string[] {
  return value
    .split(/[,，\n]/)
    .map(item => item.trim())
    .filter(Boolean);
}

function joinSceneList(value: string[] | undefined): string {
  return (value ?? []).join(', ');
}

export function Style() {
  const { t } = useTranslation();
  const expertOutputLengthLabels = [
    t('style.packs.expertOutputLengthLabels.1'),
    t('style.packs.expertOutputLengthLabels.2'),
    t('style.packs.expertOutputLengthLabels.3'),
    t('style.packs.expertOutputLengthLabels.4'),
    t('style.packs.expertOutputLengthLabels.5'),
    t('style.packs.expertOutputLengthLabels.6'),
    t('style.packs.expertOutputLengthLabels.7'),
  ];
  const defaultSceneExcludePhrases = [
    t('style.packs.defaultSceneExcludePhrases.1'),
    t('style.packs.defaultSceneExcludePhrases.2'),
    t('style.packs.defaultSceneExcludePhrases.3'),
  ];
  const copy = {
    kicker: t('style.packs.kicker'),
    title: t('style.packs.title'),
    desc: t('style.packs.desc'),
    loadFailed: (message: string) => t('style.packs.loadFailed', { message }),
    importZip: t('style.packs.importZip'),
    exportZip: t('style.packs.exportZip'),
    exportShort: t('style.packs.exportShort'),
    builtin: t('style.packs.builtin'),
    expertPack: t('style.packs.expertPack'),
    expertPackHint: t('style.packs.expertPackHint'),
    recentPack: t('style.packs.recentPack'),
    imported: t('style.packs.imported'),
    active: t('style.packs.active'),
    activate: t('style.packs.activate'),
    edit: t('style.packs.edit'),
    closeEditor: t('style.packs.closeEditor'),
    unsaved: t('style.packs.unsaved'),
    listTitle: t('style.packs.listTitle'),
    listDesc: t('style.packs.listDesc'),
    searchPlaceholder: t('style.packs.searchPlaceholder'),
    listCount: (count: number) => t('style.packs.listCount', { count }),
    addPackTileTitle: t('style.packs.addPackTileTitle'),
    addPackTileHint: t('style.packs.addPackTileHint'),
    createSuccess: t('style.packs.createSuccess'),
    createFailed: (message: string) => t('style.packs.createFailed', { message }),
    builtinPackEditLabel: (name: string) => t('style.packs.builtinPackEditLabel', { name }),
    save: t('style.packs.save'),
    revert: t('style.packs.revert'),
    saveSuccess: t('style.packs.saveSuccess'),
    saveFailed: (message: string) => t('style.packs.saveFailed', { message }),
    activateSuccess: (name: string) => t('style.packs.activateSuccess', { name }),
    activateFailed: (message: string) => t('style.packs.activateFailed', { message }),
    importSuccess: (name: string) => t('style.packs.importSuccess', { name }),
    importFailed: (message: string) => t('style.packs.importFailed', { message }),
    exportSuccess: (path: string) => t('style.packs.exportSuccess', { path }),
    exportFailed: (message: string) => t('style.packs.exportFailed', { message }),
    exportDirtyFirst: t('style.packs.exportDirtyFirst'),
    resetBuiltin: t('style.packs.resetBuiltin'),
    resetSuccess: (name: string) => t('style.packs.resetSuccess', { name }),
    resetFailed: (message: string) => t('style.packs.resetFailed', { message }),
    restoreBuiltins: t('style.packs.restoreBuiltins'),
    restoreConfirm: t('style.packs.restoreConfirm'),
    restoreSuccess: (count: number) => t('style.packs.restoreSuccess', { count }),
    restoreFailed: (message: string) => t('style.packs.restoreFailed', { message }),
    deletePack: t('style.packs.deletePack'),
    deleteConfirm: (name: string) => t('style.packs.deleteConfirm', { name }),
    deleteSuccess: (name: string) => t('style.packs.deleteSuccess', { name }),
    deleteFailed: (message: string) => t('style.packs.deleteFailed', { message }),
    summaryCurrentEmpty: t('style.packs.summaryCurrentEmpty'),
    editorTitle: t('style.packs.editorTitle'),
    editorDesc: t('style.packs.editorDesc'),
    metaTitle: t('style.packs.metaTitle'),
    metaSource: t('style.packs.metaSource'),
    metaBaseMode: t('style.packs.metaBaseMode'),
    metaUpdatedAt: t('style.packs.metaUpdatedAt'),
    fieldName: t('style.packs.fieldName'),
    fieldAuthor: t('style.packs.fieldAuthor'),
    fieldAuthorPlaceholder: t('style.packs.fieldAuthorPlaceholder'),
    fieldVersion: t('style.packs.fieldVersion'),
    fieldTags: t('style.packs.fieldTags'),
    fieldTagsPlaceholder: t('style.packs.fieldTagsPlaceholder'),
    fieldDescription: t('style.packs.fieldDescription'),
    expertProfileTitle: t('style.packs.expertProfileTitle'),
    expertProfileDesc: t('style.packs.expertProfileDesc'),
    expertProfileEnabled: t('style.packs.expertProfileEnabled'),
    expertProfileDisabledHint: t('style.packs.expertProfileDisabledHint'),
    expertProfileKind: t('style.packs.expertProfileKind'),
    expertKindTaskGenerator: t('style.packs.expertKindTaskGenerator'),
    expertKindHumanExpression: t('style.packs.expertKindHumanExpression'),
    expertKindHybrid: t('style.packs.expertKindHybrid'),
    expertRoleIdentity: t('style.packs.expertRoleIdentity'),
    expertRoleIdentityPlaceholder: t('style.packs.expertRoleIdentityPlaceholder'),
    expertUseCases: t('style.packs.expertUseCases'),
    expertUseCasesPlaceholder: t('style.packs.expertUseCasesPlaceholder'),
    expertUserPhrases: t('style.packs.expertUserPhrases'),
    expertOutputGoal: t('style.packs.expertOutputGoal'),
    expertOutputLength: t('style.packs.expertOutputLength'),
    expertOutputLengthHint: t('style.packs.expertOutputLengthHint'),
    expertOutputLengthLabels,
    expertVoicePersonality: t('style.packs.expertVoicePersonality'),
    expertVoicePersonalityPlaceholder: t('style.packs.expertVoicePersonalityPlaceholder'),
    expertOutputStructure: t('style.packs.expertOutputStructure'),
    expertGuardrails: t('style.packs.expertGuardrails'),
    expertTriggerSuggestions: t('style.packs.expertTriggerSuggestions'),
    fieldAppProfiles: t('style.packs.fieldAppProfiles'),
    fieldAppProfilesPlaceholder: t('style.packs.fieldAppProfilesPlaceholder'),
    fieldTone: t('style.packs.fieldTone'),
    fieldTonePlaceholder: t('style.packs.fieldTonePlaceholder'),
    fieldFormat: t('style.packs.fieldFormat'),
    fieldFormatPlaceholder: t('style.packs.fieldFormatPlaceholder'),
    fieldModel: t('style.packs.fieldModel'),
    fieldModelPlaceholder: t('style.packs.fieldModelPlaceholder'),
    fieldModelHint: t('style.packs.fieldModelHint'),
    fieldCompatibility: t('style.packs.fieldCompatibility'),
    fieldCompatibilityPlaceholder: t('style.packs.fieldCompatibilityPlaceholder'),
    fullPromptTitle: t('style.packs.fullPromptTitle'),
    fullPromptHint: t('style.packs.fullPromptHint'),
    promptChars: (count: number) => t('style.packs.promptChars', { count }),
    runtimeTitle: t('style.packs.runtimeTitle'),
    runtimeDesc: t('style.packs.runtimeDesc'),
    runtimeDirectiveContextTitle: t('style.packs.runtimeDirectiveContextTitle'),
    runtimeDirectiveContextDesc: t('style.packs.runtimeDirectiveContextDesc'),
    runtimeDirectiveContextEmpty: t('style.packs.runtimeDirectiveContextEmpty'),
    runtimeDirectiveHotwordTitle: t('style.packs.runtimeDirectiveHotwordTitle'),
    runtimeDirectiveHotwordDesc: t('style.packs.runtimeDirectiveHotwordDesc'),
    runtimeDirectiveHotwordEmpty: t('style.packs.runtimeDirectiveHotwordEmpty'),
    runtimeDirectiveHistoryTitle: t('style.packs.runtimeDirectiveHistoryTitle'),
    runtimeDirectiveHistoryDesc: t('style.packs.runtimeDirectiveHistoryDesc'),
    runtimeDirectiveHistoryEmpty: t('style.packs.runtimeDirectiveHistoryEmpty'),
    runtimeDirectiveActive: t('style.packs.runtimeDirectiveActive'),
    runtimeDirectiveInactive: t('style.packs.runtimeDirectiveInactive'),
    runtimePreviewFailed: (message: string) => t('style.packs.runtimePreviewFailed', { message }),
    runtimePreviewOmittedFrontApp: t('style.packs.runtimePreviewOmittedFrontApp'),
    sceneTitle: t('style.packs.sceneTitle'),
    sceneDesc: t('style.packs.sceneDesc'),
    sceneGlobalTitle: t('style.packs.sceneGlobalTitle'),
    sceneGlobalDesc: t('style.packs.sceneGlobalDesc'),
    sceneGlobalFallback: (name: string) => t('style.packs.sceneGlobalFallback', { name }),
    sceneGlobalOffHint: t('style.packs.sceneGlobalOffHint'),
    sceneGlobalSuggestHint: t('style.packs.sceneGlobalSuggestHint'),
    sceneGlobalAutoHint: t('style.packs.sceneGlobalAutoHint'),
    sceneGlobalSaved: t('style.packs.sceneGlobalSaved'),
    sceneGlobalSaveFailed: (message: string) => t('style.packs.sceneGlobalSaveFailed', { message }),
    sceneEnabled: t('style.packs.sceneEnabled'),
    sceneMode: t('style.packs.sceneMode'),
    sceneModeFollow: t('style.packs.sceneModeFollow'),
    sceneModeOff: t('style.packs.sceneModeOff'),
    sceneModeSuggest: t('style.packs.sceneModeSuggest'),
    sceneModeAuto: t('style.packs.sceneModeAuto'),
    sceneApps: t('style.packs.sceneApps'),
    sceneAppsHint: t('style.packs.sceneAppsHint'),
    sceneTriggers: t('style.packs.sceneTriggers'),
    sceneTriggersHint: t('style.packs.sceneTriggersHint'),
    sceneExcludes: t('style.packs.sceneExcludes'),
    sceneConfidence: t('style.packs.sceneConfidence'),
    sceneSaved: t('style.packs.sceneSaved'),
    sceneSaveFailed: (message: string) => t('style.packs.sceneSaveFailed', { message }),
    examplesTitle: t('style.packs.examplesTitle'),
    examplesDesc: t('style.packs.examplesDesc'),
    addExample: t('style.packs.addExample'),
    examplesEmpty: t('style.packs.examplesEmpty'),
    exampleTitlePlaceholder: (index: number) => t('style.packs.exampleTitlePlaceholder', { index }),
    exampleInput: t('style.packs.exampleInput'),
    exampleOutput: t('style.packs.exampleOutput'),
    examplesCount: (count: number) => t('style.packs.examplesCount', { count }),
    discardCloseConfirm: t('style.packs.discardCloseConfirm'),
    discardSwitchConfirm: (name: string) => t('style.packs.discardSwitchConfirm', { name }),
  };

  const [packs, setPacks] = useState<StylePack[]>([]);

  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [draft, setDraft] = useState<StylePack | null>(null);
  const [busy, setBusy] = useState<BusyAction>('loading');
  const [saveState, setSaveState] = useState<SaveToastState>('idle');
  const [saveMessage, setSaveMessage] = useState('');
  const statusTimer = useRef<number | null>(null);
  const outputLengthSaveTimer = useRef<number | null>(null);
  const [editorOpen, setEditorOpen] = useState(false);
  const [editorClosing, setEditorClosing] = useState(false);
  const editorCloseTimer = useRef<number | null>(null);
  const [runtimePreview, setRuntimePreview] = useState<StylePackRuntimeDiagnostics | null>(null);
  const [runtimePreviewError, setRuntimePreviewError] = useState<string | null>(null);
  const [searchQuery, setSearchQuery] = useState('');
  const [recentStylePackIds, setRecentStylePackIds] = useState<string[]>([]);
  const [sceneRecognition, setSceneRecognition] = useState<SceneRecognitionPrefs | null>(null);

  useEffect(() => () => {
    if (statusTimer.current !== null) window.clearTimeout(statusTimer.current);
    if (outputLengthSaveTimer.current !== null) window.clearTimeout(outputLengthSaveTimer.current);
    if (editorCloseTimer.current !== null) window.clearTimeout(editorCloseTimer.current);
  }, []);

  const showSaveStatus = (state: SaveToastState, message: string, temporary = false) => {
    if (statusTimer.current !== null) {
      window.clearTimeout(statusTimer.current);
      statusTimer.current = null;
    }
    setSaveState(state);
    setSaveMessage(message);
    if (temporary) {
      statusTimer.current = window.setTimeout(() => {
        setSaveState('idle');
        setSaveMessage('');
        statusTimer.current = null;
      }, 1600);
    }
  };

  const loadPacks = async (preferredId?: string | null) => {
    setBusy('loading');
    try {
      const [next, prefs] = await Promise.all([listStylePacks(), getSettings()]);
      setPacks(next);
      setRecentStylePackIds(prefs.recentStylePackIds ?? []);
      setSceneRecognition(prefs.sceneRecognition);
      const nextSelectedId =
        (preferredId && next.some(pack => pack.id === preferredId) && preferredId) ||
        next.find(pack => pack.active)?.id ||
        next[0]?.id ||
        null;
      setSelectedId(nextSelectedId);
    } catch (loadError) {
      showSaveStatus('failed', copy.loadFailed(String(loadError)));
    } finally {
      setBusy(null);
    }
  };

  const [appCatalog, setAppCatalog] = useState<AppCatalogCategory[]>([]);

  useEffect(() => {
    void loadPacks();
    void listAppCatalog().then(setAppCatalog).catch(() => setAppCatalog([]));
  }, []);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    (async () => {
      try {
        const { listen } = await import('@tauri-apps/api/event');
        unlisten = await listen('prefs:changed', () => {
          void loadPacks(selectedId);
        });
        if (cancelled && unlisten) unlisten();
      } catch {
        // Browser dev mock does not have the event bridge.
      }
    })();
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [selectedId]);

  const selectedPack = packs.find(pack => pack.id === selectedId) ?? null;
  const activePack = packs.find(pack => pack.active) ?? null;
  const rawPack = packs.find(pack => pack.id === BUILTIN_RAW_ID) ?? null;
  const normalizedSearchQuery = searchQuery.trim().toLowerCase();
  const matchesSearch = (pack: StylePack) => {
    if (!normalizedSearchQuery) return true;
    return [pack.name, pack.description, pack.baseMode, pack.kind, ...pack.tags]
      .some(value => value.toLowerCase().includes(normalizedSearchQuery));
  };
  const otherBuiltinPacks = packs
    .filter(pack => pack.kind === 'builtin' && pack.id !== BUILTIN_RAW_ID)
    .sort((a, b) => BUILTIN_BODY_ORDER.indexOf(a.id) - BUILTIN_BODY_ORDER.indexOf(b.id));
  const importedPacks = packs.filter(pack => pack.kind === 'imported');
  const stylePackRank = (pack: StylePack): number => {
    if (pack.active) return 0;
    const recentIndex = recentStylePackIds.indexOf(pack.id);
    if (recentIndex >= 0) return 1 + recentIndex / 100;
    if (pack.kind === 'imported') return 20;
    if (isExpertPack(pack)) return 30;
    return 40;
  };
  const bodyPacks = [...importedPacks, ...otherBuiltinPacks]
    .filter(matchesSearch)
    .sort((a, b) => stylePackRank(a) - stylePackRank(b) || a.name.localeCompare(b.name));
  const builtinCount = packs.filter(pack => pack.kind === 'builtin').length;
  const importedCount = packs.filter(pack => pack.kind === 'imported').length;
  const enabledCount = packs.filter(pack => pack.enabled).length;

  useEffect(() => {
    if (!selectedPack) {
      setDraft(null);
      return;
    }
    setDraft(clonePack(selectedPack));
  }, [selectedPack?.id, selectedPack?.updatedAt, selectedPack?.active, selectedPack?.enabled]);

  useEffect(() => {
    if (!editorOpen || !draft) {
      setRuntimePreview(null);
      setRuntimePreviewError(null);
      return;
    }
    const timer = window.setTimeout(() => {
      void previewStylePackRuntime(draft)
        .then(preview => {
          setRuntimePreview(preview);
          setRuntimePreviewError(null);
        })
        .catch(previewError => {
          setRuntimePreview(null);
          setRuntimePreviewError(String(previewError));
        });
    }, 140);
    return () => window.clearTimeout(timer);
  }, [editorOpen, draft]);

  const dirty = editableFingerprint(selectedPack) !== editableFingerprint(draft);
  const sceneRule = draft && sceneRecognition
    ? sceneRecognition.rules.find(rule => rule.stylePackId === draft.id) ?? defaultSceneRuleForPack(draft, defaultSceneExcludePhrases)
    : null;
  const sceneModeLabels: Record<SceneRecognitionRuleMode, string> = {
    followGlobal: copy.sceneModeFollow,
    off: copy.sceneModeOff,
    suggest: copy.sceneModeSuggest,
    auto: copy.sceneModeAuto,
  };
  const sceneRecognitionMode = sceneRecognition?.globalMode ?? 'off';
  const sceneGlobalModeLabels: Record<SceneRecognitionMode, string> = {
    off: copy.sceneModeOff,
    suggest: copy.sceneModeSuggest,
    auto: copy.sceneModeAuto,
  };
  const sceneGlobalModeHint: Record<SceneRecognitionMode, string> = {
    off: copy.sceneGlobalOffHint,
    suggest: copy.sceneGlobalSuggestHint,
    auto: copy.sceneGlobalAutoHint,
  };
  const sceneFallbackName = activePack?.name ?? copy.summaryCurrentEmpty;
  const expertKindLabels: Record<ExpertProfileKind, string> = {
    taskGenerator: copy.expertKindTaskGenerator,
    humanExpression: copy.expertKindHumanExpression,
    hybrid: copy.expertKindHybrid,
  };
  const expertOutputLengthLabel = (value: number | undefined) =>
    copy.expertOutputLengthLabels[clampExpertOutputLength(value) - 1] ?? copy.expertOutputLengthLabels[3];

  const focusPack = (packId: string) => {
    setSelectedId(packId);
  };

  const updateGlobalSceneRecognitionMode = async (mode: SceneRecognitionMode) => {
    const currentScene: SceneRecognitionPrefs = sceneRecognition ?? {
      globalMode: 'off',
      rules: [],
      useWindowTitle: false,
    };
    if (currentScene.globalMode === mode) return;
    setSceneRecognition({ ...currentScene, globalMode: mode });
    try {
      const prefs = await setSceneRecognitionMode(mode);
      setSceneRecognition(prefs.sceneRecognition);
      showSaveStatus('saved', copy.sceneGlobalSaved, true);
    } catch (sceneError) {
      setSceneRecognition(currentScene);
      showSaveStatus('failed', copy.sceneGlobalSaveFailed(String(sceneError)));
    }
  };

  const updateSceneRuleForDraft = async (patch: Partial<SceneRecognitionRule>) => {
    if (!draft) return;
    try {
      const fallbackScene: SceneRecognitionPrefs = {
        globalMode: 'off',
        rules: [],
        useWindowTitle: false,
      };
      const currentScene = sceneRecognition ?? fallbackScene;
      const baseRule =
        currentScene.rules.find(rule => rule.stylePackId === draft.id) ??
        defaultSceneRuleForPack(draft, defaultSceneExcludePhrases);
      const nextRule: SceneRecognitionRule = {
        ...baseRule,
        ...patch,
        stylePackId: draft.id,
        label: patch.label ?? (baseRule.label || draft.name),
        minConfidence: patch.minConfidence == null
          ? baseRule.minConfidence
          : clampSceneConfidence(patch.minConfidence),
      };
      const hasExisting = currentScene.rules.some(rule => rule.stylePackId === draft.id);
      const nextScene: SceneRecognitionPrefs = {
        ...currentScene,
        rules: hasExisting
          ? currentScene.rules.map(rule => (rule.stylePackId === draft.id ? nextRule : rule))
          : [...currentScene.rules, nextRule],
      };
      setSceneRecognition(nextScene);
      setSceneRecognition(await upsertSceneRecognitionRule(nextRule));
      showSaveStatus('saved', copy.sceneSaved, true);
    } catch (sceneError) {
      showSaveStatus('failed', copy.sceneSaveFailed(String(sceneError)));
    }
  };

  const discardDraftChanges = () => {
    if (selectedPack) {
      setDraft(clonePack(selectedPack));
    }
  };

  const startEditorClose = () => {
    if (editorClosing) return;
    setEditorClosing(true);
    if (editorCloseTimer.current !== null) window.clearTimeout(editorCloseTimer.current);
    editorCloseTimer.current = window.setTimeout(() => {
      setEditorOpen(false);
      setEditorClosing(false);
      editorCloseTimer.current = null;
    }, 200);
  };

  const closeEditor = () => {
    if (editorClosing) return;
    if (dirty) {
      if (!window.confirm(copy.discardCloseConfirm)) {
        return;
      }
      discardDraftChanges();
    }
    startEditorClose();
  };

  const openEditorForPack = (pack: StylePack) => {
    if (editorOpen && dirty && selectedPack && selectedPack.id !== pack.id) {
      if (!window.confirm(copy.discardSwitchConfirm(pack.name))) {
        return;
      }
    }
    if (editorCloseTimer.current !== null) {
      window.clearTimeout(editorCloseTimer.current);
      editorCloseTimer.current = null;
    }
    setEditorClosing(false);
    focusPack(pack.id);
    setEditorOpen(true);
  };

  useEffect(() => {
    if (!editorOpen) return;
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        closeEditor();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => {
      window.removeEventListener('keydown', handleKeyDown);
    };
  }, [editorOpen, dirty, selectedPack, draft]);

  const patchDraft = (patch: Partial<StylePack>) => {
    setDraft(current => (current ? { ...current, ...patch } : current));
  };

  const patchExpertProfile = (patch: Partial<ExpertProfile>) => {
    setDraft(current => {
      if (!current) return current;
      const currentProfile = current.expertProfile ?? defaultExpertProfile('hybrid');
      const nextProfile: ExpertProfile = {
        ...currentProfile,
        ...patch,
      };
      const nextTags = current.tags.includes('Agent Brief') ? current.tags : [...current.tags, 'Agent Brief'];
      return { ...current, expertProfile: nextProfile, tags: nextTags };
    });
  };

  const patchExpertTriggerSuggestions = (value: string) => {
    patchExpertProfile({ triggerSuggestions: splitSceneList(value) });
  };

  const saveExpertTriggerSuggestions = async (value: string) => {
    const triggerSuggestions = splitSceneList(value);
    patchExpertProfile({ triggerSuggestions });
    await updateSceneRuleForDraft({ triggerPhrases: triggerSuggestions });
  };

  const saveSceneTriggerPhrases = async (value: string) => {
    const triggerPhrases = splitSceneList(value);
    if (draft?.expertProfile) {
      patchExpertProfile({ triggerSuggestions: triggerPhrases });
    }
    await updateSceneRuleForDraft({ triggerPhrases });
  };

  const setExpertProfileEnabled = (enabled: boolean) => {
    setDraft(current => {
      if (!current) return current;
      if (!enabled) return { ...current, expertProfile: null };
      const nextTags = current.tags.includes('Agent Brief') ? current.tags : [...current.tags, 'Agent Brief'];
      return {
        ...current,
        expertProfile: current.expertProfile ?? defaultExpertProfile('hybrid'),
        tags: nextTags,
      };
    });
  };

  const patchExample = (index: number, patch: Partial<StylePackExample>) => {
    setDraft(current => {
      if (!current) return current;
      const nextExamples = current.examples.map((example, currentIndex) =>
        currentIndex === index ? { ...example, ...patch } : example,
      );
      return { ...current, examples: nextExamples };
    });
  };

  const appendExample = () => {
    setDraft(current => (current ? { ...current, examples: [...current.examples, blankExample()] } : current));
  };

  const removeExample = (index: number) => {
    setDraft(current => {
      if (!current) return current;
      return {
        ...current,
        examples: current.examples.filter((_, currentIndex) => currentIndex !== index),
      };
    });
  };

  const handleSave = async () => {
    if (!draft) return;
    setBusy('saving');
    showSaveStatus('saving', t('common.saving'));
    try {
      const nextTags = draft.expertProfile && !draft.tags.includes('Agent Brief')
        ? [...draft.tags, 'Agent Brief']
        : draft.tags;
      const saved = await saveStylePack({
        ...draft,
        expertProfile: draft.expertProfile
          ? {
              ...draft.expertProfile,
              examples: draft.examples.map(example => ({ ...example })),
            }
          : null,
        tags: nextTags.filter(Boolean),
      });
      showSaveStatus('saved', copy.saveSuccess, true);
      await loadPacks(saved.id);
    } catch (saveError) {
      showSaveStatus('failed', copy.saveFailed(String(saveError)));
    } finally {
      setBusy(null);
    }
  };

  const saveOutputLengthLevel = async (level: number) => {
    if (!draft?.expertProfile) return;
    const nextLevel = clampExpertOutputLength(level);
    const nextTags = draft.tags.includes('Agent Brief') ? draft.tags : [...draft.tags, 'Agent Brief'];
    const nextPack: StylePack = {
      ...draft,
      expertProfile: {
        ...draft.expertProfile,
        outputLengthLevel: nextLevel,
        examples: draft.examples.map(example => ({ ...example })),
      },
      tags: nextTags.filter(Boolean),
    };
    setDraft(nextPack);
    setBusy('saving');
    showSaveStatus('saving', t('common.saving'));
    try {
      const saved = await saveStylePack(nextPack);
      showSaveStatus('saved', copy.saveSuccess, true);
      await loadPacks(saved.id);
    } catch (saveError) {
      showSaveStatus('failed', copy.saveFailed(String(saveError)));
    } finally {
      setBusy(null);
    }
  };

  const scheduleOutputLengthLevelSave = (level: number) => {
    if (outputLengthSaveTimer.current !== null) {
      window.clearTimeout(outputLengthSaveTimer.current);
      outputLengthSaveTimer.current = null;
    }
    outputLengthSaveTimer.current = window.setTimeout(() => {
      outputLengthSaveTimer.current = null;
      void saveOutputLengthLevel(level);
    }, 180);
  };

  const commitOutputLengthLevelSave = (level: number) => {
    if (outputLengthSaveTimer.current !== null) {
      window.clearTimeout(outputLengthSaveTimer.current);
      outputLengthSaveTimer.current = null;
    }
    void saveOutputLengthLevel(level);
  };

  const handleActivate = async (pack: StylePack) => {
    setBusy('activating');
    try {
      await setActiveStylePack(pack.id);
      showSaveStatus('saved', copy.activateSuccess(pack.name), true);
      await loadPacks(pack.id);
    } catch (activateError) {
      showSaveStatus('failed', copy.activateFailed(String(activateError)));
    } finally {
      setBusy(null);
    }
  };

  const handleResetBuiltin = async () => {
    if (!selectedPack || selectedPack.kind !== 'builtin') return;
    setBusy('resetting');
    try {
      await resetBuiltinStylePack(selectedPack.id);
      showSaveStatus('saved', copy.resetSuccess(selectedPack.name), true);
      await loadPacks(selectedPack.id);
    } catch (resetError) {
      showSaveStatus('failed', copy.resetFailed(String(resetError)));
    } finally {
      setBusy(null);
    }
  };

  const handleDeletePack = async (pack: StylePack) => {
    if (!window.confirm(copy.deleteConfirm(pack.name))) {
      return;
    }
    setBusy('deleting');
    try {
      await deleteStylePack(pack.id);
      showSaveStatus('saved', copy.deleteSuccess(pack.name), true);
      if (editorOpen && selectedId === pack.id) {
        startEditorClose();
      }
      await loadPacks();
    } catch (deleteError) {
      showSaveStatus('failed', copy.deleteFailed(String(deleteError)));
    } finally {
      setBusy(null);
    }
  };

  const handleDeleteSelectedPack = async () => {
    if (!selectedPack) return;
    await handleDeletePack(selectedPack);
  };

  const handleRestoreBuiltins = async () => {
    if (!window.confirm(copy.restoreConfirm)) {
      return;
    }
    setBusy('restoring');
    try {
      const restoredCount = await restoreDefaultBuiltinStylePacks();
      showSaveStatus('saved', copy.restoreSuccess(restoredCount), true);
      await loadPacks(selectedId);
    } catch (restoreError) {
      showSaveStatus('failed', copy.restoreFailed(String(restoreError)));
    } finally {
      setBusy(null);
    }
  };

  const handleCreateFromTemplate = async () => {
    setBusy('creating');
    try {
      const template: StylePack = {
        ...NEW_PACK_TEMPLATE_BASE,
        id: '',
        name: t('style.packs.newPackDefaultName'),
        description: t('style.packs.newPackDefaultDescription'),
        prompt: t('style.packs.newPackDefaultPrompt'),
      };
      const created = await createStylePackFromTemplate(template);
      showSaveStatus('saved', copy.createSuccess, true);
      await loadPacks(created.id);
      // Re-fetch list, then open the editor on the new pack
      if (editorCloseTimer.current !== null) {
        window.clearTimeout(editorCloseTimer.current);
        editorCloseTimer.current = null;
      }
      setEditorClosing(false);
      setSelectedId(created.id);
      setEditorOpen(true);
    } catch (createError) {
      showSaveStatus('failed', copy.createFailed(String(createError)));
    } finally {
      setBusy(null);
    }
  };

  const handleImportZip = async () => {
    setBusy('importing');
    try {
      let zipPath: string | null = null;
      if (isTauri) {
        const { open } = await import('@tauri-apps/plugin-dialog');
        const picked = await open({
          filters: [{ name: 'Style Pack ZIP', extensions: ['zip'] }],
          multiple: false,
        });
        zipPath = typeof picked === 'string' ? picked : null;
      } else {
        zipPath = 'mock-style-pack.zip';
      }
      if (!zipPath) {
        setBusy(null);
        return;
      }
      const imported = await importStylePackFromZip(zipPath);
      showSaveStatus('saved', copy.importSuccess(imported.name), true);
      await loadPacks(imported.id);
    } catch (importError) {
      showSaveStatus('failed', copy.importFailed(String(importError)));
    } finally {
      setBusy(null);
    }
  };

  const handleExportZip = async (pack = selectedPack) => {
    if (!pack) return;
    if (editorOpen && dirty && selectedPack && pack.id === selectedPack.id) {
      showSaveStatus('failed', copy.exportDirtyFirst);
      return;
    }
    setBusy('exporting');
    try {
      const defaultName = `${sanitizeZipFileName(pack.name)}.zip`;
      let targetPath: string | null = null;
      if (isTauri) {
        const { save } = await import('@tauri-apps/plugin-dialog');
        targetPath = await save({
          defaultPath: defaultName,
          filters: [{ name: 'Style Pack ZIP', extensions: ['zip'] }],
        });
      } else {
        targetPath = `~/Downloads/${defaultName}`;
      }
      if (!targetPath) {
        setBusy(null);
        return;
      }
      const savedPath = await exportStylePackToZip(pack.id, targetPath);
      showSaveStatus('saved', copy.exportSuccess(savedPath), true);
    } catch (exportError) {
      showSaveStatus('failed', copy.exportFailed(String(exportError)));
    } finally {
      setBusy(null);
    }
  };

  return (
    <>
      <PageHeader
        kicker={copy.kicker}
        title={copy.title}
        desc={copy.desc}
        right={(
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap', justifyContent: 'flex-end', marginTop: 40 }}>
            <Btn variant="ghost" icon="refresh" onClick={() => void loadPacks(selectedId)} disabled={busy === 'loading'}>
              {t('common.refresh')}
            </Btn>
            <Btn variant="ghost" icon="refresh" onClick={() => void handleRestoreBuiltins()} disabled={busy === 'restoring'}>
              {busy === 'restoring' ? t('common.loading') : copy.restoreBuiltins}
            </Btn>
            <Btn variant="blue" icon="archive" onClick={() => void handleImportZip()} disabled={busy === 'importing'}>
              {busy === 'importing' ? t('common.loading') : copy.importZip}
            </Btn>
          </div>
        )}
      />

      <SavedToast saveState={saveState} message={saveMessage} />

      <Card padding={16} style={{ marginBottom: 12, flexShrink: 0 }}>
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 14, flexWrap: 'wrap' }}>
          <div style={{ minWidth: 0 }}>
            <div style={{ fontSize: 14, fontWeight: 650, color: 'var(--ol-ink)' }}>{copy.sceneGlobalTitle}</div>
            <div style={{ fontSize: 12, color: 'var(--ol-ink-3)', marginTop: 4, lineHeight: 1.55, maxWidth: 720 }}>
              {copy.sceneGlobalDesc}
            </div>
          </div>
          <div style={{ display: 'grid', gap: 8, justifyItems: 'end' }}>
            <div
              role="group"
              aria-label={copy.sceneGlobalTitle}
              style={{
                display: 'inline-flex',
                padding: 3,
                borderRadius: 'var(--ol-r-md)',
                border: '0.5px solid var(--ol-line)',
                background: 'var(--ol-surface-2)',
              }}
            >
              {(['off', 'suggest', 'auto'] as SceneRecognitionMode[]).map(mode => {
                const selected = sceneRecognitionMode === mode;
                return (
                  <button
                    key={mode}
                    type="button"
                    aria-pressed={selected}
                    onClick={() => void updateGlobalSceneRecognitionMode(mode)}
                    style={{
                      minWidth: 64,
                      height: 30,
                      border: 0,
                      borderRadius: 'var(--ol-r-md)',
                      padding: '0 11px',
                      background: selected ? 'var(--ol-blue)' : 'transparent',
                      color: selected ? 'var(--ol-white)' : 'var(--ol-ink-3)',
                      font: 'inherit',
                      fontSize: 12,
                      fontWeight: selected ? 650 : 500,
                      cursor: selected ? 'default' : 'pointer',
                    }}
                  >
                    {sceneGlobalModeLabels[mode]}
                  </button>
                );
              })}
            </div>
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap', justifyContent: 'flex-end', fontSize: 11.5, color: 'var(--ol-ink-4)' }}>
              <span>{sceneGlobalModeHint[sceneRecognitionMode]}</span>
              <span>·</span>
              <span>{copy.sceneGlobalFallback(sceneFallbackName)}</span>
            </div>
          </div>
        </div>
      </Card>

      <Card padding={0} style={{ overflow: 'hidden', flex: '1 1 0', minHeight: 0, display: 'flex', flexDirection: 'column' }}>
          <div style={{ padding: 18, borderBottom: '0.5px solid var(--ol-line)', flexShrink: 0 }}>
            <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 12, flexWrap: 'wrap' }}>
              <div style={{ display: 'flex', alignItems: 'center', gap: 12, flexWrap: 'wrap', minWidth: 0 }}>
                <div>
                  <div style={{ fontSize: 15, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.listTitle}</div>
                  <div style={{ fontSize: 12, color: 'var(--ol-ink-3)', marginTop: 4, maxWidth: 760 }}>{copy.listDesc}</div>
                </div>
                {rawPack && (
                  <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                    <button
                      type="button"
                      onClick={() => void handleActivate(rawPack)}
                      disabled={rawPack.active || busy === 'activating'}
                      title={rawPack.name}
                      style={{
                        display: 'inline-flex',
                        alignItems: 'center',
                        gap: 6,
                        padding: '6px 12px',
                        borderRadius: 999,
                        border: '0.5px solid',
                        borderColor: rawPack.active ? 'var(--ol-blue)' : 'var(--ol-line-strong)',
                        background: rawPack.active ? 'var(--ol-blue-soft)' : 'transparent',
                        color: rawPack.active ? 'var(--ol-accent-text)' : 'var(--ol-ink-2)',
                        fontSize: 12.5,
                        fontWeight: rawPack.active ? 600 : 500,
                        whiteSpace: 'nowrap',
                        cursor: rawPack.active ? 'default' : 'pointer',
                        transition: 'border-color 0.16s var(--ol-motion-quick), background 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick)',
                      }}
                    >
                      <span>{rawPack.name}</span>
                      {rawPack.active && <span style={{ fontSize: 11, opacity: 0.85 }}>·{copy.active}</span>}
                    </button>
                    <Btn size="sm" variant="ghost" icon="expand" onClick={() => openEditorForPack(rawPack)}>
                      {copy.edit}
                    </Btn>
                  </div>
                )}
              </div>
              <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap', justifyContent: 'flex-end' }}>
                <div style={{ position: 'relative' }}>
                  <Icon name="search" size={13} style={{ position: 'absolute', left: 10, top: '50%', transform: 'translateY(-50%)', color: 'var(--ol-ink-4)' }} />
                  <input
                    value={searchQuery}
                    onChange={event => setSearchQuery(event.target.value)}
                    placeholder={copy.searchPlaceholder}
                    style={{
                      width: 190,
                      height: 32,
                      border: '0.5px solid var(--ol-line)',
                      borderRadius: 'var(--ol-r-md)',
                      background: 'var(--ol-surface)',
                      padding: '0 10px 0 30px',
                      font: 'inherit',
                      fontSize: 12,
                      color: 'var(--ol-ink)',
                      outline: 'none',
                    }}
                  />
                </div>
                <Pill tone="outline">{copy.listCount(packs.length)}</Pill>
              </div>
            </div>
          </div>
          <div className="ol-thinscroll" style={{ padding: 18, overflow: 'auto', flex: '1 1 0', minHeight: 0 }}>
            <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(260px, 1fr))', gap: 12 }}>
            {bodyPacks.map(pack => {
              const isBuiltin = pack.kind === 'builtin';
              const expert = isExpertPack(pack);
              const recent = recentStylePackIds.includes(pack.id);
              return (
                <div
                  key={pack.id}
                  style={{
                    display: 'flex',
                    flexDirection: 'column',
                    textAlign: 'left',
                    position: 'relative',
                    // 选中态走软纸语言:accent-soft 底 + 无彩色描边(Soft Current 视觉契约)
                    border: '0.5px solid',
                    borderColor: pack.active ? 'transparent' : 'var(--ol-line)',
                    background: pack.active
                      ? 'var(--ol-blue-soft)'
                      : isBuiltin
                        ? 'var(--ol-surface-2)'
                        : 'var(--ol-surface)',
                    borderRadius: 18,
                    padding: 16,
                    boxShadow: pack.active ? 'var(--ol-shadow-sm)' : 'none',
                    cursor: 'default',
                    minHeight: 204,
                  }}
                >
                  <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 10, marginBottom: 10 }}>
                    <div style={{ minWidth: 0 }}>
                      <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                        <div style={{ fontSize: 14, fontWeight: 600, color: isBuiltin && !pack.active ? 'var(--ol-ink-2)' : 'var(--ol-ink)' }}>
                          {pack.name}
                        </div>
                        <Pill tone={isBuiltin ? 'outline' : 'blue'} size="sm">
                          {isBuiltin ? copy.builtin : copy.imported}
                        </Pill>
                        {expert && <Pill tone="dark" size="sm">{copy.expertPack}</Pill>}
                        {recent && !pack.active && <Pill tone="blue" size="sm">{copy.recentPack}</Pill>}
                        {pack.active && <Pill tone="dark" size="sm">{copy.active}</Pill>}
                      </div>
                      <div
                        style={{
                          fontSize: 12.5,
                          color: 'var(--ol-ink-3)',
                          lineHeight: 1.6,
                          display: '-webkit-box',
                          WebkitBoxOrient: 'vertical',
                          WebkitLineClamp: 3,
                          overflow: 'hidden',
                          marginTop: 8,
                          minHeight: 60,
                        }}
                      >
                        {pack.description}
                      </div>
                    </div>
                    {!isBuiltin && (
                      <button
                        type="button"
                        onClick={() => void handleDeletePack(pack)}
                        disabled={busy === 'deleting'}
                        aria-label={copy.deletePack}
                        title={copy.deletePack}
                        style={{
                          width: 36, height: 36, borderRadius: 'var(--ol-r-lg)',
                          display: 'inline-flex', alignItems: 'center', justifyContent: 'center',
                          flexShrink: 0,
                          border: '0.5px solid rgba(239,68,68,0.32)',
                          background: 'rgba(254,242,242,0.6)',
                          color: 'var(--ol-err)',
                          cursor: busy === 'deleting' ? 'wait' : 'pointer',
                          opacity: busy === 'deleting' ? 0.55 : 1,
                          transition: 'background 0.16s var(--ol-motion-quick), border-color 0.16s var(--ol-motion-quick)',
                        }}
                      >
                        <Icon name="trash" size={15} />
                      </button>
                    )}
                  </div>

                  <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap', minHeight: 24, marginBottom: 12 }}>
                    <Pill tone={modeTone(pack.baseMode)} size="sm">{t(`style.modes.${pack.baseMode}.name`)}</Pill>
                    {expert && <Pill tone="blue" size="sm">{copy.expertPackHint}</Pill>}
                    {pack.tags.filter(tag => tag !== 'Agent Brief').slice(0, 1).map(tag => (
                      <Pill key={`${pack.id}-${tag}`} tone="default" size="sm">{tag}</Pill>
                    ))}
                  </div>

                  <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap', marginTop: 'auto' }}>
                    <Btn
                      size="sm"
                      variant={pack.active ? 'soft' : 'ghost'}
                      disabled={pack.active || busy === 'activating'}
                      onClick={() => void handleActivate(pack)}
                    >
                      {pack.active ? copy.active : copy.activate}
                    </Btn>
                    <Btn
                      size="sm"
                      variant="ghost"
                      icon="archive"
                      disabled={busy === 'exporting'}
                      onClick={() => void handleExportZip(pack)}
                    >
                      {copy.exportShort}
                    </Btn>
                    <Btn
                      size="sm"
                      variant="ghost"
                      icon="expand"
                      onClick={() => openEditorForPack(pack)}
                    >
                      {copy.edit}
                    </Btn>
                  </div>
                </div>
              );
            })}
            <button
              type="button"
              onClick={() => void handleCreateFromTemplate()}
              disabled={busy === 'creating'}
              aria-label={copy.addPackTileTitle}
              style={{
                display: 'flex',
                flexDirection: 'column',
                alignItems: 'center',
                justifyContent: 'center',
                gap: 8,
                textAlign: 'center',
                border: '0.5px dashed var(--ol-line-strong)',
                borderRadius: 18,
                padding: 16,
                background: 'transparent',
                color: 'var(--ol-ink-3)',
                cursor: busy === 'creating' ? 'wait' : 'pointer',
                opacity: busy === 'creating' ? 0.55 : 1,
                minHeight: 204,
                transition: 'border-color 0.16s var(--ol-motion-quick), background 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick)',
              }}
            >
              <div
                style={{
                  width: 44, height: 44, borderRadius: 999,
                  display: 'inline-flex', alignItems: 'center', justifyContent: 'center',
                  background: 'var(--ol-line-soft)',
                  color: 'var(--ol-ink-2)',
                }}
              >
                <Icon name="plus" size={22} />
              </div>
              <div style={{ fontSize: 14, fontWeight: 600, color: 'var(--ol-ink-2)' }}>{copy.addPackTileTitle}</div>
              <div style={{ fontSize: 12, color: 'var(--ol-ink-4)', lineHeight: 1.55, maxWidth: 220 }}>{copy.addPackTileHint}</div>
            </button>
          </div>
        </div>
      </Card>

      {editorOpen && (
        <>
          <div
            aria-hidden="true"
            onClick={closeEditor}
            style={{
              position: 'fixed',
              inset: 0,
              background: 'rgba(15,17,22,0.32)',
              backdropFilter: 'blur(8px) saturate(140%)',
              WebkitBackdropFilter: 'blur(8px) saturate(140%)',
              zIndex: 40,
              animation: editorClosing
                ? 'ol-modal-backdrop-out 0.2s var(--ol-motion-soft) forwards'
                : 'ol-modal-backdrop-in 0.2s var(--ol-motion-soft) both',
            }}
          />
          <div
            role="dialog"
            aria-modal="true"
            aria-label={copy.editorTitle}
            style={{
              position: 'fixed',
              top: 16,
              right: 16,
              bottom: 16,
              width: 'min(760px, calc(100vw - 32px))',
              zIndex: 41,
              animation: editorClosing
                ? 'ol-modal-drawer-out 0.2s var(--ol-motion-soft) forwards'
                : 'ol-modal-drawer-in 0.28s var(--ol-motion-spring) both',
            }}
          >
            <Card
              padding={0}
              style={{
                height: '100%',
                display: 'grid',
                gridTemplateRows: 'auto minmax(0, 1fr)',
                overflow: 'hidden',
                boxShadow: 'var(--ol-shadow-xl)',
              }}
            >
              <div style={{ padding: 18, borderBottom: '0.5px solid var(--ol-line)' }}>
                <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 12 }}>
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontSize: 15, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.editorTitle}</div>
                    <div style={{ fontSize: 12, color: 'var(--ol-ink-3)', marginTop: 4, lineHeight: 1.6 }}>{copy.editorDesc}</div>
                  </div>
                  <button
                    type="button"
                    onClick={closeEditor}
                    aria-label={copy.closeEditor}
                    style={{
                      width: 28,
                      height: 28,
                      borderRadius: 999,
                      border: 0,
                      background: 'transparent',
                      color: 'var(--ol-ink-3)',
                      display: 'inline-flex',
                      alignItems: 'center',
                      justifyContent: 'center',
                      flexShrink: 0,
                    }}
                  >
                    <Icon name="close" size={14} />
                  </button>
                </div>
              </div>

              {!draft ? (
                <div style={{ padding: 28, color: 'var(--ol-ink-3)', fontSize: 13, lineHeight: 1.6 }}>
                  {busy === 'loading' ? t('common.loading') : copy.summaryCurrentEmpty}
                </div>
              ) : (
                <div className="ol-thinscroll" style={{ overflow: 'auto', padding: 18, display: 'flex', flexDirection: 'column', gap: 16 }}>
                  <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12, flexWrap: 'wrap' }}>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                      <Pill tone={draft.kind === 'builtin' ? 'outline' : 'blue'}>
                        {draft.kind === 'builtin' ? copy.builtin : copy.imported}
                      </Pill>
                      <Pill tone={modeTone(draft.baseMode)}>{t(`style.modes.${draft.baseMode}.name`)}</Pill>
                      {draft.active && <Pill tone="dark">{copy.active}</Pill>}
                      {dirty && <Pill tone="outline">{copy.unsaved}</Pill>}
                    </div>
                    <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                      <Btn variant="ghost" icon="archive" onClick={() => void handleExportZip()} disabled={busy === 'exporting'}>
                        {copy.exportZip}
                      </Btn>
                      <Btn
                        variant={draft.active ? 'soft' : 'blue'}
                        icon="check"
                        disabled={draft.active || busy === 'activating'}
                        onClick={() => void handleActivate(draft)}
                      >
                        {draft.active ? copy.active : copy.activate}
                      </Btn>
                    </div>
                  </div>

                  <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(180px, 1fr))', gap: 12 }}>
                    <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                      <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.fieldName}</span>
                      <input
                        value={draft.name}
                        onChange={event => patchDraft({ name: event.target.value })}
                        style={inputStyle}
                      />
                    </label>
                    <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                      <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.fieldAuthor}</span>
                      <input
                        value={draft.author ?? ''}
                        onChange={event => patchDraft({ author: event.target.value || null })}
                        style={inputStyle}
                        placeholder={copy.fieldAuthorPlaceholder}
                      />
                    </label>
                    <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                      <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.fieldVersion}</span>
                      <input
                        value={draft.version}
                        onChange={event => patchDraft({ version: event.target.value })}
                        style={inputStyle}
                      />
                    </label>
                    <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                      <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.fieldTags}</span>
                      <input
                        value={draft.tags.join(', ')}
                        onChange={event => patchDraft({ tags: event.target.value.split(',').map(value => value.trim()).filter(Boolean) })}
                        style={inputStyle}
                        placeholder={copy.fieldTagsPlaceholder}
                      />
                    </label>
                  </div>

                  <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                    <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.fieldDescription}</span>
                    <textarea
                      value={draft.description}
                      onChange={event => patchDraft({ description: event.target.value })}
                      style={{ ...textareaStyle, minHeight: 86 }}
                    />
                  </label>

                  <div
                    style={{
                      padding: 16,
                      borderRadius: 'var(--ol-r-lg)',
                      border: '0.5px solid var(--ol-line-strong)',
                      background: 'var(--ol-surface)',
                      display: 'grid',
                      gap: 14,
                    }}
                  >
                    <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 12, flexWrap: 'wrap' }}>
                      <div style={{ minWidth: 0 }}>
                        <div style={{ fontSize: 13, fontWeight: 650, color: 'var(--ol-ink)' }}>{copy.expertProfileTitle}</div>
                        <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginTop: 4, lineHeight: 1.6 }}>{copy.expertProfileDesc}</div>
                      </div>
                      <label style={{ display: 'inline-flex', alignItems: 'center', gap: 7, fontSize: 12, color: 'var(--ol-ink-3)' }}>
                        <input
                          type="checkbox"
                          checked={Boolean(draft.expertProfile)}
                          onChange={event => setExpertProfileEnabled(event.target.checked)}
                        />
                        {copy.expertProfileEnabled}
                      </label>
                    </div>

                    {!draft.expertProfile ? (
                      <div style={{ fontSize: 12, color: 'var(--ol-ink-3)', lineHeight: 1.6 }}>
                        {copy.expertProfileDisabledHint}
                      </div>
                    ) : (
                      <>
                        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
                          <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                            <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.expertProfileKind}</span>
                            <select
                              value={draft.expertProfile.kind}
                              onChange={event => patchExpertProfile({ kind: event.target.value as ExpertProfileKind })}
                              style={inputStyle}
                            >
                              {(['taskGenerator', 'humanExpression', 'hybrid'] as ExpertProfileKind[]).map(kind => (
                                <option key={kind} value={kind}>{expertKindLabels[kind]}</option>
                              ))}
                            </select>
                          </label>
                          <label style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                            <span style={{ display: 'flex', justifyContent: 'space-between', gap: 10, alignItems: 'center' }}>
                              <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.expertOutputLength}</span>
                              <span style={{ fontSize: 11.5, color: 'var(--ol-ink-3)', whiteSpace: 'nowrap' }}>
                                {expertOutputLengthLabel(draft.expertProfile.outputLengthLevel)} · {clampExpertOutputLength(draft.expertProfile.outputLengthLevel)}/7
                              </span>
                            </span>
                            <input
                              type="range"
                              min={1}
                              max={7}
                              step={1}
                              value={clampExpertOutputLength(draft.expertProfile.outputLengthLevel)}
                              onChange={event => {
                                const nextLevel = clampExpertOutputLength(Number(event.target.value));
                                patchExpertProfile({ outputLengthLevel: nextLevel });
                                scheduleOutputLengthLevelSave(nextLevel);
                              }}
                              onPointerUp={event => commitOutputLengthLevelSave(Number(event.currentTarget.value))}
                              onBlur={event => commitOutputLengthLevelSave(Number(event.currentTarget.value))}
                              onKeyUp={event => commitOutputLengthLevelSave(Number(event.currentTarget.value))}
                              style={{ width: '100%', accentColor: 'var(--ol-blue)' }}
                              aria-label={copy.expertOutputLength}
                            />
                            <span style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.5 }}>
                              {copy.expertOutputLengthHint}
                            </span>
                          </label>
                          <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                            <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.expertTriggerSuggestions}</span>
                            <textarea
                              value={joinSceneList(draft.expertProfile.triggerSuggestions)}
                              onChange={event => patchExpertTriggerSuggestions(event.target.value)}
                              onBlur={event => void saveExpertTriggerSuggestions(event.target.value)}
                              style={{ ...textareaStyle, minHeight: 78 }}
                              placeholder={copy.expertUseCasesPlaceholder}
                            />
                          </label>
                        </div>

                        <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                          <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.expertRoleIdentity}</span>
                          <textarea
                            value={draft.expertProfile.roleIdentity}
                            onChange={event => patchExpertProfile({ roleIdentity: event.target.value })}
                            style={{ ...textareaStyle, minHeight: 82 }}
                            placeholder={copy.expertRoleIdentityPlaceholder}
                          />
                        </label>

                        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
                          <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                            <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.expertUseCases}</span>
                            <textarea
                              value={joinSceneList(draft.expertProfile.useCases)}
                              onChange={event => patchExpertProfile({ useCases: splitSceneList(event.target.value) })}
                              style={{ ...textareaStyle, minHeight: 86 }}
                              placeholder={copy.expertUseCasesPlaceholder}
                            />
                          </label>
                          <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                            <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.expertUserPhrases}</span>
                            <textarea
                              value={joinSceneList(draft.expertProfile.userPhrases)}
                              onChange={event => patchExpertProfile({ userPhrases: splitSceneList(event.target.value) })}
                              style={{ ...textareaStyle, minHeight: 86 }}
                              placeholder={copy.expertUseCasesPlaceholder}
                            />
                          </label>
                        </div>

                        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
                          <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                            <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.expertOutputGoal}</span>
                            <textarea
                              value={draft.expertProfile.outputGoal}
                              onChange={event => patchExpertProfile({ outputGoal: event.target.value })}
                              style={{ ...textareaStyle, minHeight: 92 }}
                            />
                          </label>
                          <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                            <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.expertVoicePersonality}</span>
                            <textarea
                              value={draft.expertProfile.voicePersonality}
                              onChange={event => patchExpertProfile({ voicePersonality: event.target.value })}
                              style={{ ...textareaStyle, minHeight: 92 }}
                              placeholder={copy.expertVoicePersonalityPlaceholder}
                            />
                          </label>
                        </div>

                        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
                          <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                            <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.expertOutputStructure}</span>
                            <textarea
                              value={joinSceneList(draft.expertProfile.outputStructure)}
                              onChange={event => patchExpertProfile({ outputStructure: splitSceneList(event.target.value) })}
                              style={{ ...textareaStyle, minHeight: 92 }}
                              placeholder={copy.expertUseCasesPlaceholder}
                            />
                          </label>
                          <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                            <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.expertGuardrails}</span>
                            <textarea
                              value={joinSceneList(draft.expertProfile.guardrails)}
                              onChange={event => patchExpertProfile({ guardrails: splitSceneList(event.target.value) })}
                              style={{ ...textareaStyle, minHeight: 92 }}
                              placeholder={copy.expertUseCasesPlaceholder}
                            />
                          </label>
                        </div>
                      </>
                    )}
                  </div>

                  {!draft.expertProfile && (
                    <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
                      <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                        <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.fieldAppProfiles}</span>
                        <input
                          value={(draft.appProfileIds ?? []).join(', ')}
                          onChange={event => patchDraft({ appProfileIds: event.target.value.split(',').map(value => value.trim()).filter(Boolean) })}
                          style={inputStyle}
                          placeholder={copy.fieldAppProfilesPlaceholder}
                        />
                      </label>
                      <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                        <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.fieldTone}</span>
                        <textarea
                          value={draft.toneInstruction ?? ''}
                          onChange={event => patchDraft({ toneInstruction: event.target.value || null })}
                          style={{ ...textareaStyle, minHeight: 86 }}
                          placeholder={copy.fieldTonePlaceholder}
                        />
                      </label>
                      <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                        <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.fieldFormat}</span>
                        <textarea
                          value={draft.formatInstruction ?? ''}
                          onChange={event => patchDraft({ formatInstruction: event.target.value || null })}
                          style={{ ...textareaStyle, minHeight: 86 }}
                          placeholder={copy.fieldFormatPlaceholder}
                        />
                      </label>
                    </div>
                  )}

                  <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(180px, 1fr))', gap: 12 }}>
                    <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                      <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.fieldModel}</span>
                      <input
                        value={draft.recommendedModel ?? ''}
                        onChange={event => patchDraft({ recommendedModel: event.target.value || null })}
                        style={inputStyle}
                        placeholder={copy.fieldModelPlaceholder}
                      />
                      <span style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.55 }}>{copy.fieldModelHint}</span>
                    </label>
                    <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                      <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.fieldCompatibility}</span>
                      <input
                        value={draft.compatibleAppVersion ?? ''}
                        onChange={event => patchDraft({ compatibleAppVersion: event.target.value || null })}
                        style={inputStyle}
                        placeholder={copy.fieldCompatibilityPlaceholder}
                      />
                    </label>
                  </div>

                  <label style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                    <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12, flexWrap: 'wrap' }}>
                      <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.fullPromptTitle}</span>
                      <Pill tone="default" size="sm">{copy.promptChars(draft.prompt.length)}</Pill>
                    </div>
                    <span style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.55 }}>{copy.fullPromptHint}</span>
                    <textarea
                      value={draft.prompt}
                      onChange={event => patchDraft({ prompt: event.target.value })}
                      style={{ ...textareaStyle, minHeight: 210 }}
                    />
                  </label>

                  <Card
                    padding={16}
                    style={{
                      background: 'var(--ol-surface)',
                      border: '0.5px solid var(--ol-line)',
                    }}
                  >
                    <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 12, flexWrap: 'wrap', marginBottom: 12 }}>
                      <div>
                        <div style={{ fontSize: 13, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.runtimeTitle}</div>
                        <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginTop: 4, lineHeight: 1.6 }}>{copy.runtimeDesc}</div>
                      </div>
                    </div>

                    <div style={{ display: 'grid', gap: 8, marginBottom: 8 }}>
                      <DirectiveRow
                        title={copy.runtimeDirectiveContextTitle}
                        detail={copy.runtimeDirectiveContextDesc}
                        active={Boolean(runtimePreview?.contextPremise)}
                        activeLabel={copy.runtimeDirectiveActive}
                        inactiveLabel={copy.runtimeDirectiveInactive}
                        inactiveHint={copy.runtimeDirectiveContextEmpty}
                      />
                      <DirectiveRow
                        title={copy.runtimeDirectiveHotwordTitle}
                        detail={copy.runtimeDirectiveHotwordDesc}
                        active={Boolean(runtimePreview?.hotwordBlock)}
                        activeLabel={copy.runtimeDirectiveActive}
                        inactiveLabel={copy.runtimeDirectiveInactive}
                        inactiveHint={copy.runtimeDirectiveHotwordEmpty}
                      />
                      <DirectiveRow
                        title={copy.runtimeDirectiveHistoryTitle}
                        detail={copy.runtimeDirectiveHistoryDesc}
                        active={Boolean(runtimePreview?.historyInstruction)}
                        activeLabel={copy.runtimeDirectiveActive}
                        inactiveLabel={copy.runtimeDirectiveInactive}
                        inactiveHint={copy.runtimeDirectiveHistoryEmpty}
                      />
                    </div>
                    <div style={{ fontSize: 11.5, color: runtimePreviewError ? 'var(--ol-err)' : 'var(--ol-ink-4)', marginTop: 10, lineHeight: 1.55 }}>
                      {runtimePreviewError ? copy.runtimePreviewFailed(runtimePreviewError) : copy.runtimePreviewOmittedFrontApp}
                    </div>
                  </Card>

                  {sceneRule && (
                    <div
                      style={{
                        padding: 16,
                        borderRadius: 'var(--ol-r-lg)',
                        border: '0.5px solid var(--ol-blue-ring)',
                        background: 'var(--ol-blue-soft)',
                        display: 'grid',
                        gap: 14,
                      }}
                    >
                      <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 12, flexWrap: 'wrap' }}>
                        <div style={{ minWidth: 0 }}>
                          <div style={{ fontSize: 13, fontWeight: 650, color: 'var(--ol-ink)' }}>{copy.sceneTitle}</div>
                          <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginTop: 4, lineHeight: 1.6 }}>{copy.sceneDesc}</div>
                        </div>
                        <label style={{ display: 'inline-flex', alignItems: 'center', gap: 7, fontSize: 12, color: 'var(--ol-ink-3)' }}>
                          <input
                            type="checkbox"
                            checked={sceneRule.enabled}
                            onChange={event => void updateSceneRuleForDraft({ enabled: event.target.checked })}
                          />
                          {copy.sceneEnabled}
                        </label>
                      </div>

                      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(180px, 1fr))', gap: 10 }}>
                        <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                          <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.sceneMode}</span>
                          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
                            {(['followGlobal', 'off', 'suggest', 'auto'] as SceneRecognitionRuleMode[]).map(mode => (
                              <button
                                key={mode}
                                type="button"
                                onClick={() => void updateSceneRuleForDraft({ mode })}
                                style={{
                                  border: '0.5px solid var(--ol-line)',
                                  borderRadius: 'var(--ol-r-md)',
                                  padding: '6px 9px',
                                  background: sceneRule.mode === mode ? 'var(--ol-blue)' : 'var(--ol-surface)',
                                  color: sceneRule.mode === mode ? 'var(--ol-white)' : 'var(--ol-ink-3)',
                                  font: 'inherit',
                                  fontSize: 11.5,
                                  cursor: 'default',
                                }}
                              >
                                {sceneModeLabels[mode]}
                              </button>
                            ))}
                          </div>
                        </label>

                        <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                          <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.sceneConfidence}</span>
                          <input
                            key={`scene-confidence-${sceneRule.id}-${sceneRule.minConfidence}`}
                            type="number"
                            min={1}
                            max={100}
                            defaultValue={sceneRule.minConfidence}
                            onBlur={event => void updateSceneRuleForDraft({ minConfidence: clampSceneConfidence(Number(event.target.value || 70)) })}
                            style={inputStyle}
                          />
                        </label>
                      </div>

                      {appCatalog.length > 0 && (
                        <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                          <span style={{ fontSize: 11.5, color: 'var(--ol-ink-3)' }}>
                            {t('appCatalog.presetsLabel')}
                          </span>
                          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
                            {appCatalog.map(category => {
                              const currentSet = new Set(sceneRule.appMatchers.map(item => item.toLowerCase()));
                              const isBound = category.matchers.slice(0, 3).every(m => currentSet.has(m.toLowerCase()));
                              return (
                                <button
                                  key={category.id}
                                  type="button"
                                  onClick={() => {
                                    const next = isBound
                                      ? sceneRule.appMatchers.filter(
                                          item => !category.matchers.some(m => m.toLowerCase() === item.toLowerCase()),
                                        )
                                      : Array.from(new Set([...sceneRule.appMatchers, ...category.matchers]));
                                    void updateSceneRuleForDraft({ appMatchers: next });
                                  }}
                                  style={{
                                    padding: '4px 10px',
                                    borderRadius: 'var(--ol-r-pill)',
                                    border: `0.5px solid ${isBound ? 'var(--ol-blue)' : 'var(--ol-line-strong)'}`,
                                    background: isBound ? 'var(--ol-blue-soft)' : 'var(--ol-surface)',
                                    color: isBound ? 'var(--ol-blue)' : 'var(--ol-ink-2)',
                                    fontSize: 11.5,
                                    fontWeight: isBound ? 600 : 500,
                                    fontFamily: 'inherit',
                                    cursor: 'pointer',
                                  }}
                                >
                                  {isBound ? '✓ ' : '+ '}
                                  {t(`appCatalog.${category.id}`)}
                                </button>
                              );
                            })}
                          </div>
                        </div>
                      )}

                      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(210px, 1fr))', gap: 10 }}>
                        <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                          <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.sceneApps}</span>
                          <input
                            key={`scene-apps-${sceneRule.id}-${joinSceneList(sceneRule.appMatchers)}`}
                            defaultValue={joinSceneList(sceneRule.appMatchers)}
                            onBlur={event => void updateSceneRuleForDraft({ appMatchers: splitSceneList(event.target.value) })}
                            style={inputStyle}
                          />
                          <span style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.5 }}>{copy.sceneAppsHint}</span>
                        </label>

                        <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                          <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.sceneTriggers}</span>
                          <input
                            key={`scene-triggers-${sceneRule.id}-${joinSceneList(sceneRule.triggerPhrases)}`}
                            defaultValue={joinSceneList(sceneRule.triggerPhrases)}
                            onBlur={event => void saveSceneTriggerPhrases(event.target.value)}
                            style={inputStyle}
                          />
                          <span style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.5 }}>{copy.sceneTriggersHint}</span>
                        </label>

                        <label style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                          <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.sceneExcludes}</span>
                          <input
                            key={`scene-excludes-${sceneRule.id}-${joinSceneList(sceneRule.excludePhrases)}`}
                            defaultValue={joinSceneList(sceneRule.excludePhrases)}
                            onBlur={event => void updateSceneRuleForDraft({ excludePhrases: splitSceneList(event.target.value) })}
                            style={inputStyle}
                          />
                        </label>
                      </div>
                    </div>
                  )}

                  <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12, flexWrap: 'wrap' }}>
                    <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                      <Btn variant={dirty ? 'blue' : 'ghost'} icon="check" onClick={() => void handleSave()} disabled={!dirty || busy === 'saving'}>
                        {busy === 'saving' ? t('common.saving') : copy.save}
                      </Btn>
                      <Btn variant="ghost" icon="refresh" onClick={discardDraftChanges} disabled={!dirty}>
                        {copy.revert}
                      </Btn>
                    </div>
                    <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                      {draft.kind === 'builtin' && (
                        <Btn variant="soft" icon="refresh" onClick={() => void handleResetBuiltin()} disabled={busy === 'resetting'}>
                          {copy.resetBuiltin}
                        </Btn>
                      )}
                      <Btn variant="soft" icon="trash" onClick={() => void handleDeleteSelectedPack()} disabled={busy === 'deleting'}>
                        {copy.deletePack}
                      </Btn>
                    </div>
                  </div>

                  <div
                    style={{
                      padding: 14,
                      borderRadius: 'var(--ol-r-lg)',
                      background: 'var(--ol-surface-2)',
                      border: '0.5px solid var(--ol-line)',
                    }}
                  >
                    <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 10 }}>
                      <div style={{ fontSize: 13, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.metaTitle}</div>
                      <Pill tone="default" size="sm">{draft.id}</Pill>
                    </div>
                    <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(160px, 1fr))', gap: 10 }}>
                      <MetaItem label={copy.metaSource} value={draft.kind === 'builtin' ? copy.builtin : copy.imported} />
                      <MetaItem label={copy.metaBaseMode} value={t(`style.modes.${draft.baseMode}.name`)} />
                      <MetaItem label={copy.metaUpdatedAt} value={draft.updatedAt || '—'} />
                    </div>
                  </div>

                  <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12, flexWrap: 'wrap' }}>
                    <div>
                      <div style={{ fontSize: 13, fontWeight: 600, color: 'var(--ol-ink)' }}>{copy.examplesTitle}</div>
                      <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', marginTop: 4 }}>{copy.examplesDesc}</div>
                    </div>
                    <Btn variant="ghost" icon="plus" onClick={appendExample}>{copy.addExample}</Btn>
                  </div>

                  <div style={{ display: 'grid', gap: 12 }}>
                    {draft.examples.length === 0 && (
                      <Card padding={18} style={{ background: 'var(--ol-surface-2)' }}>
                        <div style={{ fontSize: 12.5, color: 'var(--ol-ink-3)', lineHeight: 1.6 }}>
                          {copy.examplesEmpty}
                        </div>
                      </Card>
                    )}

                    {draft.examples.map((example, index) => (
                      <Card
                        key={`${draft.id}-example-${index}`}
                        padding={16}
                        style={{
                          background: 'var(--ol-surface)',
                        }}
                      >
                        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12, marginBottom: 12 }}>
                          <input
                            value={example.title ?? ''}
                            onChange={event => patchExample(index, { title: event.target.value })}
                            style={{ ...inputStyle, fontWeight: 600 }}
                            placeholder={copy.exampleTitlePlaceholder(index + 1)}
                          />
                          <button
                            type="button"
                            onClick={() => removeExample(index)}
                            aria-label={t('common.delete')}
                            style={{
                              width: 32, height: 32,
                              flexShrink: 0,
                              border: '0.5px solid var(--ol-line-strong)',
                              borderRadius: 'var(--ol-r-md)',
                              background: 'transparent',
                              color: 'var(--ol-ink-2)',
                              display: 'inline-flex', alignItems: 'center', justifyContent: 'center',
                              cursor: 'pointer',
                              transition: 'background 0.16s var(--ol-motion-quick), color 0.16s var(--ol-motion-quick), border-color 0.16s var(--ol-motion-quick)',
                            }}
                          >
                            <Icon name="trash" size={15} />
                          </button>
                        </div>

                        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(240px, 1fr))', gap: 12 }}>
                          <div
                            style={{
                              borderRadius: 'var(--ol-r-lg)',
                              border: '0.5px solid var(--ol-line)',
                              background: 'var(--ol-surface-2)',
                              padding: 14,
                            }}
                          >
                            <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 10 }}>
                              <Pill tone="outline" size="sm">{copy.exampleInput}</Pill>
                            </div>
                            <textarea
                              value={example.input}
                              onChange={event => patchExample(index, { input: event.target.value })}
                              style={{ ...textareaStyle, minHeight: 120, background: 'var(--ol-surface)' }}
                            />
                          </div>

                          <div
                            style={{
                              borderRadius: 'var(--ol-r-lg)',
                              border: '0.5px solid var(--ol-blue-ring)',
                              background: 'var(--ol-blue-soft)',
                              padding: 14,
                            }}
                          >
                            <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 10 }}>
                              <Pill tone="blue" size="sm">{copy.exampleOutput}</Pill>
                            </div>
                            <textarea
                              value={example.output}
                              onChange={event => patchExample(index, { output: event.target.value })}
                              style={{ ...textareaStyle, minHeight: 120, background: 'var(--ol-surface)' }}
                            />
                          </div>
                        </div>
                      </Card>
                    ))}
                  </div>
                </div>
              )}
            </Card>
          </div>
        </>
      )}
    </>
  );
}

function MetaItem({ label, value }: { label: string; value: string }) {
  return (
    <div
      style={{
        borderRadius: 'var(--ol-r-lg)',
        border: '0.5px solid var(--ol-line)',
        background: 'var(--ol-surface)',
        padding: '10px 12px',
      }}
    >
      <div style={{ fontSize: 11, textTransform: 'uppercase', letterSpacing: '.08em', color: 'var(--ol-ink-4)', marginBottom: 6 }}>
        {label}
      </div>
      <div style={{ fontSize: 12.5, lineHeight: 1.5, color: 'var(--ol-ink-2)', wordBreak: 'break-word' }}>{value}</div>
    </div>
  );
}

function DirectiveRow({
  title,
  detail,
  active,
  activeLabel,
  inactiveLabel,
  inactiveHint,
}: {
  title: string;
  detail: string;
  active: boolean;
  activeLabel: string;
  inactiveLabel: string;
  inactiveHint: string;
}) {
  return (
    <div
      style={{
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'space-between',
        gap: 12,
        padding: '10px 12px',
        borderRadius: 'var(--ol-r-lg)',
        border: '0.5px solid var(--ol-line)',
        background: 'var(--ol-surface)',
      }}
    >
      <div style={{ minWidth: 0 }}>
        <div style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ol-ink)' }}>{title}</div>
        <div style={{ fontSize: 11.5, color: 'var(--ol-ink-4)', lineHeight: 1.5, marginTop: 2 }}>
          {active ? detail : inactiveHint}
        </div>
      </div>
      <Pill tone={active ? 'blue' : 'outline'} size="sm">{active ? activeLabel : inactiveLabel}</Pill>
    </div>
  );
}

const inputStyle: CSSProperties = {
  width: '100%',
  boxSizing: 'border-box',
  minHeight: 38,
  padding: '9px 11px',
  borderRadius: 'var(--ol-r-md)',
  border: '0.5px solid var(--ol-line-strong)',
  background: 'var(--ol-surface)',
  color: 'var(--ol-ink)',
  font: 'inherit',
  fontSize: 12.5,
};

const textareaStyle: CSSProperties = {
  width: '100%',
  boxSizing: 'border-box',
  padding: '11px 12px',
  borderRadius: 'var(--ol-r-lg)',
  border: '0.5px solid var(--ol-line-strong)',
  background: 'var(--ol-surface)',
  color: 'var(--ol-ink)',
  font: 'inherit',
  fontSize: 12.5,
  lineHeight: 1.65,
  resize: 'vertical',
};
