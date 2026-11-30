import type { CredentialsStatus } from './types';

export const PROVIDER_SETUP_PROMPT_DEFERRED_KEY = 'ol.providerSetupPromptDeferredThisSession';

export type ProviderBasicFields = {
  apiKey: boolean;
  endpoint: 'editable' | 'managed' | 'hidden';
};

/**
 * 普通设置页只暴露真正需要日常配置的字段。模型、兼容凭据和诊断属于高级项。
 */
export function getProviderBasicFields(
  kind: 'asr' | 'llm',
  provider: string,
  asrAuthMode: CredentialsStatus['asrAuthMode'] = 'missing',
): ProviderBasicFields {
  if (kind === 'llm') {
    return provider === 'codex_oauth'
      ? { apiKey: false, endpoint: 'hidden' }
      : { apiKey: true, endpoint: 'editable' };
  }

  if (provider === 'volcengine') {
    return { apiKey: asrAuthMode !== 'legacy', endpoint: 'managed' };
  }
  if (provider === 'local-qwen3' || provider === 'foundry-local-whisper') {
    return { apiKey: false, endpoint: 'hidden' };
  }
  return { apiKey: true, endpoint: 'editable' };
}

export function shouldShowVolcengineLegacyAuthCredentials(
  asrAuthMode: CredentialsStatus['asrAuthMode'],
): boolean {
  return asrAuthMode === 'legacy';
}

export function areProvidersConfigured(credentials: CredentialsStatus): boolean {
  const asrConfigured = credentials.asrConfigured ?? credentials.volcengineConfigured;
  const llmConfigured = credentials.llmConfigured ?? credentials.arkConfigured;
  return asrConfigured && llmConfigured;
}

export function shouldShowProviderSetupPrompt(
  credentials: CredentialsStatus,
  promptDeferredValue: string | null,
): boolean {
  return !areProvidersConfigured(credentials) && promptDeferredValue !== '1';
}
