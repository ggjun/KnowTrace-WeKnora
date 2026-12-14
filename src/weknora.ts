import { invoke } from '@tauri-apps/api/core';

export interface WeKnoraSettings {
  baseUrl: string;
  knowledgeBaseId: string;
  hasApiKey: boolean;
}

export interface WeKnoraBase {
  id: string;
  name: string;
}

export interface CodexSession {
  id: string;
  title: string;
  completedAt: string;
  turnCount: number;
}

export interface WeKnoraDraft {
  title: string;
  markdown: string;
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
export const listCodexSessions = () => invoke<CodexSession[]>('weknora_sessions');
export const generateWeKnoraDraft = (ids: string[]) => invoke<WeKnoraDraft>('weknora_generate', { ids });
export const pushWeKnoraDraft = (draft: WeKnoraDraft) => invoke<WeKnoraDocument>('weknora_push', { draft });
export const getWeKnoraDocument = (id: string) => invoke<WeKnoraDocument>('weknora_status', { id });
