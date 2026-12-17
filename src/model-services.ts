import type { ReasoningEffort, ServiceConfig, ServiceInput, ServiceProvider } from './types';

export type ServiceKind = 'chat' | 'embedding';
export interface ServiceDraft {
  provider: ServiceProvider;
  baseUrl: string;
  model: string;
  apiKey: string;
  clearKey: boolean;
  reasoningEffort?: ReasoningEffort;
}

export const reasoningEffortOptions: Array<{ value: ReasoningEffort; label: string }> = [
  { value: 'auto', label: '自动（服务默认）' },
  { value: 'low', label: '低' },
  { value: 'medium', label: '中' },
  { value: 'high', label: '高' },
  { value: 'xhigh', label: '极高' },
];

export function supportsReasoningEffort(provider: ServiceProvider): boolean {
  return provider === 'openai' || provider === 'custom' || provider === 'aihubmix';
}

export const miniMaxEndpoints = [
  { value: 'https://api.minimax.cn/v1', label: '中国站' },
  { value: 'https://api.minimax.io/v1', label: '国际站' },
];

export const providers = [
  { value: 'openai' as const, label: 'OpenAI', description: '官方模型服务', baseUrl: 'https://api.openai.com/v1' },
  { value: 'deepseek' as const, label: 'DeepSeek', description: '官方模型服务', baseUrl: 'https://api.deepseek.com' },
  { value: 'minimax' as const, label: 'MiniMax', description: '官方聊天模型服务', baseUrl: miniMaxEndpoints[0].value },
  { value: 'aihubmix' as const, label: 'AiHubMix', description: '聚合模型服务', baseUrl: 'https://aihubmix.com/v1' },
  { value: 'custom' as const, label: '自定义', description: 'OpenAI 兼容服务', baseUrl: '' },
];

export const chatModels = {
  openai: [
    { value: 'gpt-6.2-astra', label: 'GPT-6.2 Astra' },
    { value: 'gpt-6.2-sol', label: 'GPT-6.2 Sol' },
    { value: 'gpt-6.1-sol', label: 'GPT-6.1 Sol' },
    { value: 'gpt-6.1-terra', label: 'GPT-6.1 Terra' },
  ],
  deepseek: [
    { value: 'deepseek-flash', label: 'DeepSeek V4.1 Flash' },
    { value: 'deepseek-v4-pro', label: 'DeepSeek V4 Pro' },
  ],
  minimax: [
    { value: 'MiniMax-M3.1-Flash', label: 'MiniMax M3.1 Flash' },
    { value: 'MiniMax-M4', label: 'MiniMax M4' },
    { value: 'MiniMax-M3', label: 'MiniMax M3' },
  ],
  aihubmix: [
    { value: 'gpt-4o-mini', label: 'gpt-4o-mini' },
    { value: 'gpt-6.1-sol', label: 'gpt-6.1-sol' },
    { value: 'deepseek-v4.1-flash', label: 'deepseek-v4.1-flash' },
  ],
  custom: [],
};
export const embeddingModels = [
  { value: 'text-embedding-3-large', label: 'text-embedding-3-large' },
  { value: 'text-embedding-3-small', label: 'text-embedding-3-small' },
];
export const aihubmixEmbeddingModels = [
  { value: 'text-embedding-3-small', label: 'text-embedding-3-small' },
  { value: 'text-embedding-3-large', label: 'text-embedding-3-large' },
];

export const modelPresets = {
  chat: chatModels,
  embedding: { openai: embeddingModels, deepseek: [], minimax: [], aihubmix: aihubmixEmbeddingModels, custom: [] },
};

export interface ProviderKeyGuide {
  provider: ServiceProvider;
  label: string;
  steps: { title: string; detail: string }[];
  consoleLabel: string | null;
  consoleUrl: string | null;
  docsTitle: string | null;
  docsUrl: string | null;
}

export const providerKeyGuides: Record<ServiceProvider, ProviderKeyGuide> = {
  openai: {
    provider: 'openai',
    label: 'OpenAI',
    steps: [
      { title: '登录控制台', detail: '打开 OpenAI API 控制台，确认所属组织与项目。' },
      { title: '创建 API Key', detail: '进入 API Keys 页面，新建密钥并命名为 KnowTrace。' },
      { title: '检查项目额度', detail: '确认账单与模型权限已启用所需的聊天或向量模型。' },
      { title: '回到知迹填写', detail: '复制 Key 粘贴到模型服务后，点击测试验证。' },
    ],
    consoleLabel: '打开 OpenAI 控制台',
    consoleUrl: 'https://platform.openai.com/api-keys',
    docsTitle: 'API 快速入门 · OpenAI 文档',
    docsUrl: 'https://platform.openai.com/docs/quickstart',
  },
  deepseek: {
    provider: 'deepseek',
    label: 'DeepSeek',
    steps: [
      { title: '登录开放平台', detail: '打开 DeepSeek 开放平台控制台并登录账户。' },
      { title: '创建 API Key', detail: '进入 API keys 管理，创建密钥并妥善保存。' },
      { title: '确认余额可用', detail: '确认账户余额充足，避免归档与测试请求被拒绝。' },
      { title: '回到知迹填写', detail: '复制 Key 粘贴到模型服务后，点击测试验证。' },
    ],
    consoleLabel: '打开 DeepSeek 控制台',
    consoleUrl: 'https://platform.deepseek.com/api_keys',
    docsTitle: '接口文档 · DeepSeek 开放平台',
    docsUrl: 'https://api-docs.deepseek.com/',
  },
  minimax: {
    provider: 'minimax',
    label: 'MiniMax',
    steps: [
      { title: '选择站点', detail: '在知迹选择与你的 MiniMax API Key 对应的中国站或国际站。' },
      { title: '获取 API Key', detail: '在对应站点的 MiniMax 开放平台创建密钥，或使用支持聊天 API 的订阅密钥。' },
      { title: '测试并保存', detail: '将密钥填入知迹，选择有权限的聊天模型，测试后保存。' },
    ],
    consoleLabel: '打开 MiniMax 中国站',
    consoleUrl: 'https://platform.minimax.cn/user-center/basic-information/interface-key',
    docsTitle: 'OpenAI 兼容接口 · MiniMax 文档',
    docsUrl: 'https://platform.minimax.cn/docs/api-reference/text-openai-api',
  },
  aihubmix: {
    provider: 'aihubmix',
    label: 'AiHubMix',
    steps: [
      { title: '登录控制台', detail: '打开 AiHubMix 控制台，选择当前账户。' },
      { title: '创建 API Key', detail: '进入 API 密钥管理，创建并命名为 KnowTrace。' },
      { title: '选择使用范围', detail: '按需设置模型范围、额度上限与有效期。' },
      { title: '回到知迹填写', detail: '复制 Key 粘贴到模型服务后，点击测试验证。' },
    ],
    consoleLabel: '打开 AiHubMix 控制台',
    consoleUrl: 'https://aihubmix.com/developers',
    docsTitle: 'API Key 管理 · AiHubMix 文档',
    docsUrl: 'https://docs.aihubmix.com/cn/console/api-keys',
  },
  custom: {
    provider: 'custom',
    label: '自定义服务',
    steps: [
      { title: '打开服务控制台', detail: '登录你使用的 OpenAI 兼容模型网关或本地服务管理界面。' },
      { title: '确认服务地址', detail: '复制包含 /v1 的完整基础地址并填入服务地址输入框。' },
      { title: '生成访问密钥', detail: '在网关中创建 API Key；本地免鉴权服务可留空或按服务要求填写。' },
      { title: '刷新并测试模型', detail: '回到知迹点击“刷新模型”或手填模型 ID，随后点击测试验证。' },
    ],
    consoleLabel: null,
    consoleUrl: null,
    docsTitle: null,
    docsUrl: null,
  },
};

export function normalizedEndpoint(value: string): string {
  return value.trim().replace(/\/+$/, '');
}

export function createServiceDraft(kind: ServiceKind, saved?: ServiceConfig, provider?: ServiceProvider): ServiceDraft {
  const baseUrl = normalizedEndpoint(saved?.baseUrl ?? '');
  const inferred = providers.find(item => {
    if (item.value === 'minimax') return kind === 'chat' && miniMaxEndpoints.some(endpoint => endpoint.value === baseUrl);
    return item.value !== 'custom' && (baseUrl === item.baseUrl || item.value === 'deepseek' && baseUrl === `${item.baseUrl}/v1`);
  })?.value ?? 'custom';
  const selected = provider ?? saved?.provider ?? (saved ? inferred : 'openai');
  return {
    provider: selected,
    baseUrl: saved?.baseUrl ?? providers.find(item => item.value === selected)!.baseUrl,
    model: saved?.model ?? modelPresets[kind][selected][0]?.value ?? '',
    apiKey: '',
    clearKey: false,
    ...(kind === 'chat' && supportsReasoningEffort(selected) ? { reasoningEffort: saved?.reasoningEffort ?? 'auto' } : {}),
  };
}

export function serviceInput(draft: ServiceDraft, saved: ServiceConfig): ServiceInput {
  const sameEndpoint = normalizedEndpoint(draft.baseUrl) === normalizedEndpoint(saved.baseUrl);
  const key = draft.clearKey ? '' : draft.apiKey.trim();
  return {
    provider: draft.provider,
    baseUrl: draft.baseUrl.trim(),
    model: draft.model.trim(),
    ...(draft.clearKey || key || (!sameEndpoint && saved.hasApiKey) ? { apiKey: key } : {}),
    ...(draft.reasoningEffort ? { reasoningEffort: draft.reasoningEffort } : {}),
  };
}
