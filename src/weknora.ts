import { Channel, invoke } from '@tauri-apps/api/core';
import { openUrl } from '@tauri-apps/plugin-opener';

export type PublishTab = 'select' | 'preview' | 'history';

export interface WeKnoraSettings {
  baseUrl: string;
  knowledgeBaseId: string;
  hasApiKey: boolean;
}

export interface WeKnoraBase {
  id: string;
  name: string;
}

export interface ConversationSession {
  id: string;
  title: string;
  completedAt: string;
  turnCount: number;
  charCount: number;
  source: string;
  project: string;
}

export interface WeKnoraDraft {
  title: string;
  markdown: string;
  kind: string;
  sourceIds: string[];
}

export interface WeKnoraDocument {
  id: string;
  parse_status: string;
}

export const loadWeKnoraSettings = () => invoke<WeKnoraSettings>('weknora_settings');
export const loadWeKnoraBases = (baseUrl: string, apiKey: string) =>
  invoke<WeKnoraBase[]>('weknora_bases', { baseUrl, apiKey: apiKey.trim() || null });
export const saveWeKnoraSettings = (baseUrl: string, apiKey: string, knowledgeBaseId: string) =>
  invoke<WeKnoraSettings>('weknora_save', { baseUrl, apiKey: apiKey.trim() || null, knowledgeBaseId });
export interface ConversationDetail {
  session: ConversationSession;
  turns: { user: string; assistant: string; completedAt: string }[];
}

export interface WeKnoraUpload {
  baseUrl: string;
  knowledgeBaseId: string;
  name: string;
  attemptedAt: string;
  document: WeKnoraDocument | null;
  error: string | null;
}

export interface PublishBatch {
  id: string;
  createdAt: string;
  sessions: ConversationSession[];
  items: { draft: WeKnoraDraft; upload: WeKnoraUpload | null }[];
  error: string | null;
}

export interface BatchSummary extends Omit<PublishBatch, 'items'> {
  items: { title: string; kind: string; upload: WeKnoraUpload | null }[];
}

// 网页和 API 在本机部署中使用不同端口，网页入口交给系统浏览器处理登录。
export function openKnowledgeBase(id?: string) {
  const path = id ? '/' + encodeURIComponent(id) : '';
  return openUrl('http://127.0.0.1:18080/platform/knowledge-bases' + path);
}

const parseStatuses: Record<string, string> = {
  pending: '等待解析', processing: '解析中', finalizing: '解析收尾中',
  completed: '解析完成', failed: '解析失败', cancelled: '已取消', deleting: '删除中',
};
export function parseLabel(status: string) {
  return parseStatuses[status] ?? '待查询';
}

export const listSessions = () => invoke<ConversationSession[]>('weknora_sessions');
export const readSession = (id: string) => invoke<ConversationDetail>('weknora_session', { id });
function channel(callback: (stage: string) => void) {
  const progress = new Channel<string>();
  progress.onmessage = callback;
  return progress;
}

export const generateBatch = (ids: string[], single: boolean, callback: (stage: string) => void) =>
  invoke<PublishBatch>('weknora_generate', { ids, single, progress: channel(callback) });
export type DraftAction = 'merge' | 'expand' | 'focus' | 'delete';
export function processDrafts(batch: PublishBatch, positions: number[], action: DraftAction, instruction: string, callback: (stage: string) => void) {
  const selected = positions.map(index => ({
    index, draft: batch.items[index].draft, documentId: batch.items[index].upload?.document?.id ?? null,
  }));
  return invoke<PublishBatch | null>('weknora_process', { id: batch.id, selected, action, instruction, progress: channel(callback) });
}
export const cancelModelTask = () => invoke<void>('weknora_cancel');
export const openHistory = () => invoke<void>('weknora_open_history');
export const clearFailure = (id: string) => invoke<void>('weknora_clear_failure', { id });

export interface KeyScope {
  ticket: string;
  name: string;
  workspace: string;
  bases: WeKnoraBase[];
  selected: string[];
  capabilities: string[];
}
export const inspectScope = (baseUrl: string, email: string, password: string) =>
  invoke<KeyScope>('weknora_scope', { baseUrl, email, password });
export const applyScope = (ticket: string, ids: string[]) => invoke<void>('weknora_apply_scope', { ticket, ids });
export const discardScope = (ticket: string) => invoke<void>('weknora_discard_scope', { ticket });
export const manageKeys = () => openUrl('http://127.0.0.1:18080/platform/settings?section=integration-api');
export const listBatches = () => invoke<BatchSummary[]>('weknora_history');
export const readBatch = (id: string) => invoke<PublishBatch>('weknora_batch', { id });
export const editDraft = (id: string, index: number, title: string, markdown: string) =>
  invoke<PublishBatch>('weknora_edit', { id, index, title, markdown });
export const exportDraft = (id: string, index: number) =>
  invoke<boolean>('weknora_export', { id, index });
export const pushDraft = (id: string, index: number, draft: WeKnoraDraft, baseUrl: string, knowledgeBaseId: string) =>
  invoke<PublishBatch>('weknora_push', { id, index, draft, baseUrl, knowledgeBaseId });
export const refreshDocument = (id: string, index: number) =>
  invoke<PublishBatch>('weknora_status', { id, index });
