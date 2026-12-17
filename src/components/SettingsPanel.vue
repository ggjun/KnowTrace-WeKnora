<script setup lang="ts">
import { projectEntries, projectName } from '../projects';
import { displayPath } from '../paths';
import { computed, reactive, ref, watch } from 'vue';
import { revealItemInDir } from '@tauri-apps/plugin-opener';
import {
  Check, Clock3, Folder, FolderOpen,
  GitBranch, Pencil, Plus, RefreshCw,
} from 'lucide-vue-next';
import { chooseCodexDirectory, chooseHarnessDirectory } from '../api';
import { createServiceDraft, serviceInput } from '../model-services';
import type {
  AppSettings, ArchiveStatus, ChatBackend, ArchiveSource, FolderRoot,
  Project, Repository, RepositoryMode, ServiceProvider, SettingsInput, Workspace,
} from '../types';
import AppUpdate from './AppUpdate.vue';
import WeKnoraSettings from './WeKnoraSettings.vue';
import ApiKeyGuideDrawer from './ApiKeyGuideDrawer.vue';
import ModelService from './ModelService.vue';
import McpConnection from './McpConnection.vue';
import GeneralSettings from './GeneralSettings.vue';

const props = defineProps<{
  settings: AppSettings | null;
  workspace: Workspace;
  saving: boolean;
  loading: boolean;
  archive?: ArchiveStatus | null;
  loadError?: string;
  refreshError?: string;
  transferring?: boolean;
}>();

const emit = defineEmits<{
  save: [input: SettingsInput, tab: 'models' | 'archive' | 'library'];
  chooseWorkspace: [];
  openWorkspace: [];
  refresh: [];
  addRepository: [];
  editProject: [project: Project];
  repositoryMenu: [event: MouseEvent, repository: Repository];
  repositoryLinked: [repository: Repository];
  openArchive: [];
  openUsage: [];
  weknoraSaved: [];
}>();

const tab = ref('models');
const fileCheckError = ref('');

const guideProvider = ref<ServiceProvider | null>(null);
const tabs = [
  { key: 'general', label: '通用' },
  { key: 'models', label: '模型服务' },
  { key: 'library', label: '记忆库与仓库' },
  { key: 'mcp', label: 'MCP 接入' },
  { key: 'theme', label: '主题与外观' },
  { key: 'transfer', label: '导入与导出' },
  { key: 'weknora', label: 'WeKnora' },
  { key: 'update', label: '应用更新' },
];

const draft = reactive({
  chat: createServiceDraft('chat'),
  embedding: createServiceDraft('embedding'),
  codexDirectory: '',
  harnessDirectory: '',
  archiveSources: ['codex'] as ArchiveSource[],
  archiveEnabled: false,
  runInBackground: false,
  generationTimeoutSeconds: 300,
  chatBackend: 'api' as ChatBackend,
  codexCliPath: '',
  codexCliModel: '',
  minimaxCli: { path: '', model: '' },
  geminiCli: { path: '', model: '' },
  antigravityCli: { path: '', model: '' },
  repositoryMode: 'git' as RepositoryMode,
  repositoryRoots: [] as FolderRoot[],
});

function chooseTab(key: string) {
  tab.value = key;
}

const directoryError = ref('');
const initial = ref('');
const dirty = computed(() => initial.value !== '' && JSON.stringify(draft) !== initial.value);
const generationTimeoutInvalid = computed(() =>
  !Number.isInteger(draft.generationTimeoutSeconds)
  || draft.generationTimeoutSeconds < 60
  || draft.generationTimeoutSeconds > 1800,
);
const showSave = computed(() => ['models', 'mcp'].includes(tab.value) || dirty.value);

function reset() {
  const settings = props.settings;
  if (!settings) return;
  draft.chat = createServiceDraft('chat', settings.chat);
  draft.embedding = createServiceDraft('embedding', settings.embedding);
  draft.codexDirectory = settings.codexDirectory;
  draft.harnessDirectory = settings.harnessDirectory ?? '';
  draft.archiveSources = [...(settings.archiveSources ?? ['codex'])];
  draft.archiveEnabled = settings.archiveEnabled;
  draft.runInBackground = settings.runInBackground;
  draft.generationTimeoutSeconds = settings.generationTimeoutSeconds ?? 300;
  draft.chatBackend = settings.chatBackend ?? 'api';
  draft.codexCliPath = settings.codexCliPath ?? '';
  draft.codexCliModel = settings.codexCliModel ?? '';
  draft.minimaxCli = settings.minimaxCli ? { ...settings.minimaxCli } : { path: '', model: '' };
  draft.geminiCli = settings.geminiCli ? { ...settings.geminiCli } : { path: '', model: '' };
  draft.antigravityCli = settings.antigravityCli ? { ...settings.antigravityCli } : { path: '', model: '' };
  draft.repositoryMode = settings.repositoryMode ?? 'git';
  draft.repositoryRoots = (settings.repositoryRoots ?? []).map(item => ({ id: item.id, path: item.path }));
  initial.value = JSON.stringify(draft);
}

watch(() => props.settings, reset, { immediate: true });

function submit() {
  if (props.saving || props.loading || props.transferring || !props.settings || generationTimeoutInvalid.value) return;
  emit('save', {
    chat: serviceInput(draft.chat, props.settings.chat),
    embedding: serviceInput(draft.embedding, props.settings.embedding),
    codexDirectory: draft.codexDirectory,
    harnessDirectory: draft.harnessDirectory,
    archiveSources: [...draft.archiveSources],
    archiveEnabled: draft.archiveEnabled,
    runInBackground: draft.runInBackground,
    generationTimeoutSeconds: draft.generationTimeoutSeconds,
    chatBackend: draft.chatBackend,
    codexCliPath: draft.codexCliPath,
    codexCliModel: draft.codexCliModel,
    minimaxCli: draft.minimaxCli,
    geminiCli: draft.geminiCli,
    antigravityCli: draft.antigravityCli,
    repositoryMode: draft.repositoryMode,
    repositoryRoots: draft.repositoryRoots.map(item => ({ id: item.id, path: item.path })),
  }, tab.value === 'mcp' ? 'archive' : tab.value === 'library' ? 'library' : 'models');
}

const projectRepositories = computed(() => projectEntries(props.workspace));
const unbound = computed(() => props.workspace.repositories.filter(repo =>
  !props.workspace.projects?.some(project => project.gitId === repo.id || project.folderId === repo.id)
));

async function pickCodexDirectory() {
  directoryError.value = '';
  try {
    const directory = await chooseCodexDirectory();
    if (directory) draft.codexDirectory = directory;
  } catch (error) {
    directoryError.value = String(error);
  }
}

async function pickHarnessDirectory() {
  directoryError.value = '';
  try {
    const directory = await chooseHarnessDirectory();
    if (directory) draft.harnessDirectory = directory;
  } catch (error) {
    directoryError.value = String(error);
  }
}

async function showWorkspaceDirectory() {
  fileCheckError.value = '';
  try {
    await revealItemInDir(props.workspace.root);
  } catch (error) {
    fileCheckError.value = String(error);
  }
}

function dateTime(value: string) {
  return new Date(value).toLocaleString('zh-CN', { hour12: false });
}

defineExpose({ dirty, submit, reset, chooseTab });
</script>

<template>
  <section class="settings-page integration-settings" data-testid="api-settings">
    <div class="page-heading">
      <div>
        <h1>设置与接入</h1>
      </div>
      <div class="settings-save">
        <span v-if="dirty" class="draft-state">有未保存的更改</span>
        <button
          type="button"
          class="button primary"
          :class="{ 'settings-save-placeholder': !showSave }"
          :aria-hidden="!showSave"
          :disabled="!showSave || saving || loading || transferring || !settings || generationTimeoutInvalid"
          data-testid="save-settings"
          @click="submit"
        >
          <Check :size="16" />{{ saving ? '正在保存…' : '保存设置' }}
        </button>
      </div>
    </div>

    <nav class="settings-tabs" aria-label="设置分类">
      <button
        v-for="item in tabs"
        :key="item.key"
        type="button"
        :class="{ active: tab === item.key }"
        :disabled="transferring"
        :aria-current="tab === item.key ? 'page' : undefined"
        :data-testid="`settings-tab-${item.key}`"
        @click="chooseTab(item.key)"
      >{{ item.label }}</button>
    </nav>

    <GeneralSettings v-if="tab === 'general'" v-model:run-in-background="draft.runInBackground"
      :disabled="saving || loading || !!transferring" :background-disabled="saving || loading || !!transferring || !settings" />

    <div v-if="settings" v-show="tab === 'models'" class="settings-content-grid">
      <ModelService
        v-model="draft.chat"
        v-model:chat-backend="draft.chatBackend"
        v-model:codex-cli-path="draft.codexCliPath"
        v-model:codex-cli-model="draft.codexCliModel"
        v-model:minimax-cli="draft.minimaxCli"
        v-model:gemini-cli="draft.geminiCli"
        v-model:antigravity-cli="draft.antigravityCli"
        kind="chat"
        :saved="settings.chat"
        :disabled="saving || loading"
        @open-guide="guideProvider = $event"
      />
      <ModelService
        v-model="draft.embedding"
        kind="embedding"
        :saved="settings.embedding"
        :disabled="saving || loading"
        @open-guide="guideProvider = $event"
      />
    </div>
    <p v-else-if="tab === 'models' && loadError" class="inline-error" role="alert">{{ loadError }}</p>
    <p v-else-if="tab === 'models'" class="settings-empty">正在读取模型配置…</p>
    <section v-show="tab === 'models' && settings" class="generation-timeout" aria-labelledby="generation-timeout-title">
      <div>
        <h2 id="generation-timeout-title">知识生成的单次模型时限</h2>
        <p>当前设置为 {{ draft.generationTimeoutSeconds }} 秒。此设置限制单次模型请求，跨项目生成或续写时，整批处理可以更久。</p>
        <p>请求超时后，可减少所选会话或调长时限，再重新生成。</p>
        <p v-if="generationTimeoutInvalid" class="inline-error" role="alert">请输入 60 至 1800 之间的整数秒数。</p>
      </div>
      <label for="generation-timeout-seconds">秒</label>
      <input id="generation-timeout-seconds" v-model.number="draft.generationTimeoutSeconds" type="number"
        min="60" max="1800" step="30" :disabled="saving || loading"
        :aria-invalid="draft.generationTimeoutSeconds < 60 || draft.generationTimeoutSeconds > 1800">
    </section>

    <section v-show="tab === 'library'" class="settings-content-grid" data-testid="library-settings">
      <div class="settings-main-panel">
        <header class="settings-section-title"><Folder :size="18" /><h2>记忆库与仓库</h2></header>
        <section class="project-section" aria-label="项目管理">
          <div class="repository-heading">
            <h3>项目</h3>
            <button type="button" class="text-button" data-testid="connect-project" :disabled="loading || saving" @click="emit('addRepository')">
              <Plus :size="15" />接入项目
            </button>
          </div>
          <div v-for="project in workspace.projects" :key="project.id" class="repository-setting" data-testid="registered-project">
            <Folder :size="16" />
            <div><h3>{{ projectName(project) }}</h3><p :title="project.root">{{ displayPath(project.root) }}</p>
              <p>{{ project.gitId && project.folderId ? 'Git · 文件夹' : project.gitId ? 'Git' : '文件夹' }} · {{ project.defaultId ? '默认归档至' + (project.defaultId === project.gitId ? ' Git' : '文件夹') : '请选择默认仓库' }}</p>
            </div>
            <button type="button" class="button" @click="emit('editProject', project)"><Pencil :size="14"/>编辑</button>
          </div>
        </section>
        <div class="workspace-dir-block">
          <h3 class="section-heading">记忆库目录</h3>
          <p class="settings-path" data-testid="workspace-path">{{ displayPath(workspace.root) }}</p>
          <div class="settings-actions">
            <button type="button" class="button" :disabled="loading || saving" data-testid="migrate-workspace" @click="emit('chooseWorkspace')">
              <FolderOpen :size="15" />{{ loading ? '正在处理…' : '更改目录并迁移' }}
            </button>
            <button type="button" class="text-button" :disabled="loading || saving" data-testid="open-workspace" @click="emit('openWorkspace')">
              打开已有记忆库
            </button>
          </div>
        </div>

        <div v-if="unbound.length" class="repository-heading"><h3>未关联项目的仓库</h3></div>
        <div v-for="repo in unbound" :key="repo.id" class="repository-setting" @contextmenu.prevent="emit('repositoryMenu', $event, repo)">
          <Folder v-if="!repo.remote" :size="16" />
          <GitBranch v-else :size="16" />
          <div><h3>{{ repo.name }}</h3><p>{{ repo.remote || '文件夹归属' }}</p></div>
          <span>{{ repo.memoryCount }} 条记忆</span>
        </div>
        <p v-if="!workspace.repositories.length" class="settings-empty">暂无接入的仓库</p>
      </div>

      <aside class="settings-side-panel glass-surface">
        <h2>本地文件检查</h2>
        <div class="settings-actions file-check-actions">
          <button type="button" class="button" :disabled="loading || saving" @click="emit('refresh')">
            <RefreshCw :size="15" :class="{ spinning: loading }" />刷新记忆库
          </button>
          <button type="button" class="text-button" @click="showWorkspaceDirectory">
            <FolderOpen :size="15" />定位记忆库目录
          </button>
        </div>
        <details class="file-check-details">
          <summary>查看检查详情</summary>
          <ul v-if="workspace.warnings.length" class="file-check-list">
            <li v-for="warning in workspace.warnings" :key="warning">{{ warning }}</li>
          </ul>
          <p v-else>未发现问题</p>
        </details>
        <p v-if="refreshError || fileCheckError" class="inline-error" role="alert">{{ refreshError || fileCheckError }}</p>
      </aside>
    </section>

    <WeKnoraSettings v-if="tab === 'weknora'" @saved="emit('weknoraSaved')" />
    <div v-show="tab === 'update'" class="settings-update"><AppUpdate /></div>
    <div v-if="tab === 'theme'" class="settings-embedded"><slot name="theme" :back="() => chooseTab('models')" /></div>
    <div v-if="tab === 'transfer'" class="settings-embedded"><slot name="transfer" :back="() => chooseTab('models')" /></div>

    <McpConnection
      v-show="tab === 'mcp'"
      v-model:archive-enabled="draft.archiveEnabled"
      v-model:archive-sources="draft.archiveSources"
      :archive-disabled="saving || loading || !settings"
      :active="tab === 'mcp'"
      :workspace-root="workspace.root"
      :archive="archive"
      :repositories="projectRepositories"
      @repository-linked="emit('repositoryLinked', $event)"
      @open-archive="emit('openArchive')"
      @open-usage="emit('openUsage')"
    >
      <template #client-directory="{ client }">
        <div v-if="client === 'codex' || client === 'harness'" class="settings-directory">
          <div class="settings-field-heading">
            <h3>{{ client === 'codex' ? 'Codex' : 'DeepSeek Harness' }} 数据目录</h3>
            <button type="button" class="text-button" :disabled="saving || loading || !settings"
              :data-testid="`choose-${client}-directory`" @click="client === 'codex' ? pickCodexDirectory() : pickHarnessDirectory()">
              <FolderOpen :size="15" />选择目录
            </button>
          </div>
          <p class="settings-path" :data-testid="`${client}-directory`">{{ displayPath(client === 'codex' ? draft.codexDirectory : draft.harnessDirectory) || '尚未配置' }}</p>
          <p v-if="directoryError" class="inline-error" role="alert">{{ directoryError }}</p>
        </div>
      </template>
      <template v-if="settings?.archiveStartedAt" #archive-status>
        <span class="mcp-archive-start"><Clock3 :size="14" />归档起点 {{ dateTime(settings.archiveStartedAt) }}</span>
      </template>
    </McpConnection>

    <ApiKeyGuideDrawer v-if="guideProvider" :provider="guideProvider" @close="guideProvider = null" />
  </section>
</template>

<style scoped>
.integration-settings { scrollbar-gutter: stable; }
.generation-timeout {
  display: grid; grid-template-columns: minmax(0, 1fr) auto 150px; align-items: center; gap: 12px;
  max-width: 1100px; margin-top: 22px; padding: 16px 18px; border: 1px solid var(--line);
  border-radius: var(--radius-shell); background: var(--panel, var(--bg));
}
.generation-timeout h2 { margin-bottom: 6px; font-size: 14px; }
.generation-timeout p { margin-top: 4px; color: var(--muted); font-size: var(--font-size-label); line-height: 1.55; }
.generation-timeout input { width: 100%; min-height: 38px; padding: 7px 10px; border: 1px solid var(--line); border-radius: var(--radius-control); }
.settings-save { position: relative; }
.settings-save .button { min-inline-size: 118px; }
.settings-save-placeholder { visibility: hidden; }
.settings-save .draft-state { position: absolute; top: calc(100% + 6px); right: 0; margin: 0; line-height: 1.4; white-space: nowrap; }
.section-heading { font-size: var(--font-size-section); font-weight: 600; margin-bottom: 14px; }
.project-section { margin: 18px 0 24px; padding-bottom: 20px; border-bottom: 1px solid var(--line); }
.project-section .repository-setting > div { flex: 1; }
.workspace-dir-block .settings-path { margin-top: 0; }
.file-check-actions { gap: 8px; }
.file-check-details { margin-top: 12px; color: var(--muted); font-size: var(--font-size-label); }
.file-check-details summary { cursor: pointer; padding: 6px 0; }
.file-check-list { margin: 12px 0 0; padding: 0; list-style: none; color: var(--warning); font-size: var(--font-size-label); line-height: 1.65; overflow-wrap: anywhere; }
.file-check-list li { padding: 8px 0; border-top: 1px solid var(--line); }
.mcp-archive-start { display: flex; align-items: center; gap: 6px; color: var(--muted); font-size: var(--font-size-label); }
@media (max-width: 540px) { .generation-timeout { grid-template-columns: auto minmax(0, 1fr); } .generation-timeout > div { grid-column: 1 / -1; } }
</style>
