import assert from 'node:assert/strict';
import { chatModels, createServiceDraft, providerKeyGuides, providers, serviceInput } from '../src/model-services.ts';

const saved = { baseUrl: 'https://api.openai.com/v1', model: 'gpt-4.1-mini', hasApiKey: true };
const existing = createServiceDraft('chat', saved);
assert.equal(existing.provider, 'openai');
assert.equal(existing.model, saved.model);
assert.equal(existing.reasoningEffort, 'auto');
assert.equal(serviceInput(existing, saved).apiKey, undefined);
assert.equal(serviceInput(existing, saved).reasoningEffort, 'auto');
existing.model = 'gpt-6.2-sol';
assert.equal(serviceInput(existing, saved).apiKey, undefined);
existing.reasoningEffort = 'high';
assert.equal(serviceInput(existing, saved).reasoningEffort, 'high');
existing.clearKey = true;
assert.equal(serviceInput(existing, saved).apiKey, '');

const deepseek = createServiceDraft('chat', undefined, 'deepseek');
assert.equal(deepseek.model, 'deepseek-flash');
assert.equal(serviceInput(deepseek, saved).apiKey, '');
deepseek.apiKey = 'new-provider-key';
assert.equal(serviceInput(deepseek, saved).apiKey, 'new-provider-key');
assert.equal(createServiceDraft('chat', { ...saved, baseUrl: 'https://api.deepseek.com/v1' }).provider, 'deepseek');
assert.equal(createServiceDraft('chat', { ...saved, baseUrl: 'https://aihubmix.com/v1' }).provider, 'aihubmix');
assert.equal(createServiceDraft('chat', { ...saved, provider: 'custom' }).provider, 'custom');
assert.ok(providers.some(item => item.value === 'aihubmix' && item.baseUrl === 'https://aihubmix.com/v1'));
assert.ok(providerKeyGuides.aihubmix.consoleUrl && providerKeyGuides.aihubmix.docsUrl);
assert.equal(providerKeyGuides.custom.consoleUrl, null);
assert.equal(providerKeyGuides.custom.docsUrl, null);

const miniMax = createServiceDraft('chat', undefined, 'minimax');
assert.equal(miniMax.baseUrl, 'https://api.minimax.cn/v1');
assert.equal(miniMax.model, 'MiniMax-M3.1-Flash');
const international = { baseUrl: 'https://api.minimax.io/v1/', model: miniMax.model, hasApiKey: true };
assert.equal(createServiceDraft('chat', international).provider, 'minimax');
assert.equal(serviceInput(miniMax, international).apiKey, '');

const custom = createServiceDraft('embedding', { ...saved, baseUrl: 'http://localhost:1234/v1', model: 'local-embed' });
assert.equal(custom.provider, 'custom');
assert.equal(custom.model, 'local-embed');
assert.equal(custom.reasoningEffort, undefined);
assert.equal(serviceInput(custom, saved).reasoningEffort, undefined);
assert.equal(createServiceDraft('chat').model, 'gpt-6.2-astra');
assert.equal(createServiceDraft('chat').reasoningEffort, 'auto');
assert.equal(createServiceDraft('embedding').model, 'text-embedding-3-large');
assert.deepEqual(chatModels.openai.map(model => model.value), ['gpt-6.2-astra', 'gpt-6.2-sol', 'gpt-6.1-sol', 'gpt-6.1-terra']);
console.log('模型预设、AiHubMix、Key 指南、旧配置保留与跨服务密钥隔离检查通过');
