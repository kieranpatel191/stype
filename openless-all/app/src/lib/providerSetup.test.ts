import {
  areProvidersConfigured,
  getProviderBasicFields,
  shouldShowVolcengineLegacyAuthCredentials,
  shouldShowProviderSetupPrompt,
} from './providerSetup';

function assertEqual(actual: boolean, expected: boolean, name: string) {
  if (actual !== expected) {
    throw new Error(`${name}: expected ${expected}, got ${actual}`);
  }
}

function assertJsonEqual(actual: unknown, expected: unknown, name: string) {
  const actualJson = JSON.stringify(actual);
  const expectedJson = JSON.stringify(expected);
  if (actualJson !== expectedJson) {
    throw new Error(`${name}: expected ${expectedJson}, got ${actualJson}`);
  }
}

assertJsonEqual(
  getProviderBasicFields('asr', 'morewater', 'apiKey'),
  { apiKey: true, endpoint: 'editable' },
  'morewater lets users replace both relay address and site token',
);

assertJsonEqual(
  getProviderBasicFields('asr', 'volcengine', 'apiKey'),
  { apiKey: true, endpoint: 'managed' },
  'Volcengine API key mode shows the active key and keeps its endpoint managed',
);

assertJsonEqual(
  getProviderBasicFields('asr', 'volcengine', 'legacy'),
  { apiKey: false, endpoint: 'managed' },
  'Volcengine legacy mode does not show an empty inactive API key field',
);

assertEqual(
  shouldShowVolcengineLegacyAuthCredentials('apiKey'),
  false,
  'Volcengine API key mode hides only inactive legacy authentication credentials',
);

assertEqual(
  shouldShowVolcengineLegacyAuthCredentials('legacy'),
  true,
  'Volcengine legacy mode keeps its active authentication credentials available',
);

assertEqual(
  shouldShowVolcengineLegacyAuthCredentials('missing'),
  false,
  'Volcengine first-time setup defaults to the new API key flow',
);

assertJsonEqual(
  getProviderBasicFields('asr', 'bailian'),
  { apiKey: true, endpoint: 'editable' },
  'compatible cloud ASR exposes only endpoint and API key by default',
);

assertJsonEqual(
  getProviderBasicFields('asr', 'local-qwen3'),
  { apiKey: false, endpoint: 'hidden' },
  'local ASR does not ask for cloud credentials',
);

assertJsonEqual(
  getProviderBasicFields('llm', 'ark'),
  { apiKey: true, endpoint: 'editable' },
  'regular LLM exposes endpoint and API key by default',
);

assertJsonEqual(
  getProviderBasicFields('llm', 'codex_oauth'),
  { apiKey: false, endpoint: 'hidden' },
  'OAuth LLM does not expose irrelevant key or endpoint fields',
);

assertEqual(
  areProvidersConfigured({
    activeAsrProvider: 'volcengine',
    activeLlmProvider: 'ark',
    asrConfigured: true,
    llmConfigured: true,
    asrAuthMode: 'apiKey',
    asrResourceId: 'volc.seedasr.sauc.duration',
    volcengineConfigured: true,
    arkConfigured: true,
  }),
  true,
  'configured when ASR and LLM are both ready',
);

assertEqual(
  areProvidersConfigured({
    activeAsrProvider: 'volcengine',
    activeLlmProvider: 'ark',
    asrConfigured: false,
    llmConfigured: true,
    asrAuthMode: 'missing',
    asrResourceId: null,
    volcengineConfigured: false,
    arkConfigured: true,
  }),
  false,
  'not configured when ASR provider is missing',
);

assertEqual(
  areProvidersConfigured({
    activeAsrProvider: 'volcengine',
    activeLlmProvider: 'ark',
    asrConfigured: true,
    llmConfigured: false,
    asrAuthMode: 'legacy',
    asrResourceId: 'volc.seedasr.sauc.duration',
    volcengineConfigured: true,
    arkConfigured: false,
  }),
  false,
  'not configured when LLM provider is missing',
);

assertEqual(
  areProvidersConfigured({
    activeAsrProvider: 'whisper',
    activeLlmProvider: 'ark',
    asrConfigured: true,
    llmConfigured: true,
    asrAuthMode: 'missing',
    asrResourceId: null,
    volcengineConfigured: false,
    arkConfigured: true,
  }),
  true,
  'configured when active ASR is non-volcengine but already ready',
);

assertEqual(
  shouldShowProviderSetupPrompt(
    {
      activeAsrProvider: 'whisper',
      activeLlmProvider: 'ark',
      asrConfigured: false,
      llmConfigured: false,
      asrAuthMode: 'missing',
      asrResourceId: null,
      volcengineConfigured: false,
      arkConfigured: false,
    },
    null,
  ),
  true,
  'show first-run prompt when providers are missing and no prompt was seen',
);

assertEqual(
  shouldShowProviderSetupPrompt(
    {
      activeAsrProvider: 'whisper',
      activeLlmProvider: 'ark',
      asrConfigured: false,
      llmConfigured: false,
      asrAuthMode: 'missing',
      asrResourceId: null,
      volcengineConfigured: false,
      arkConfigured: false,
    },
    '1',
  ),
  false,
  'do not repeat first-run prompt after the user has deferred it in this session',
);

assertEqual(
  shouldShowProviderSetupPrompt(
    {
      activeAsrProvider: 'whisper',
      activeLlmProvider: 'ark',
      asrConfigured: true,
      llmConfigured: true,
      asrAuthMode: 'missing',
      asrResourceId: null,
      volcengineConfigured: false,
      arkConfigured: true,
    },
    null,
  ),
  false,
  'do not show prompt when providers are already configured',
);
