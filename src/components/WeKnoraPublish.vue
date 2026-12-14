<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import MarkdownView from './MarkdownView.vue';
import {
  generateWeKnoraDraft, getWeKnoraDocument, listCodexSessions, loadWeKnoraSettings, pushWeKnoraDraft,
  type CodexSession, type WeKnoraDocument, type WeKnoraDraft,
} from '../weknora';

const emit = defineEmits<{ settings: [] }>();

const sessions = ref<CodexSession[]>([]);
const selected = ref<string[]>([]);
const query = ref('');
const draft = ref<WeKnoraDraft | null>(null);
const document = ref<WeKnoraDocument | null>(null);
const confirmed = ref(false);
const configured = ref(false);
const busy = ref(false);
const polling = ref(false);
const error = ref('');
const status = ref('');
let active = true;

const filtered = computed(() => {
  const text = query.value.trim().toLocaleLowerCase();
  return sessions.value.filter(session =>
    session.title.toLocaleLowerCase().includes(text) || session.completedAt.includes(text));
});

function displayTime(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.valueOf()) ? value : date.toLocaleString('zh-CN');
}

onMounted(refresh);
onBeforeUnmount(() => { active = false; });

async function refresh() {
  busy.value = true;
  error.value = '';
  try {
    const settings = await loadWeKnoraSettings();
    configured.value = settings.hasApiKey && Boolean(settings.knowledgeBaseId);
    sessions.value = await listCodexSessions();
    selected.value = selected.value.filter(id => sessions.value.some(session => session.id === id));
  } catch (cause) {
    error.value = String(cause);
  } finally {
    busy.value = false;
  }
}

// 提交模型前只读取当前勾选的会话。新草稿必须重新确认。
async function generate() {
  draft.value = null;
  document.value = null;
  confirmed.value = false;
  error.value = '';
  status.value = '正在生成资料…';
  busy.value = true;
  try {
    draft.value = await generateWeKnoraDraft([...selected.value]);
    status.value = '资料已生成，请核对标题和正文';
  } catch (cause) {
    error.value = String(cause);
    status.value = '';
  } finally {
    busy.value = false;
  }
}

// 解析由 WeKnora 异步处理，可以在页面上再次查询。
async function checkDocument() {
  if (!document.value || polling.value) return;
  polling.value = true;
  error.value = '';
  try {
    for (let attempt = 0; attempt < 36 && active; attempt++) {
      const id = document.value.id;
      const result = await getWeKnoraDocument(id);
      if (!active) return;
      document.value = result;
      if (result.parse_status === 'completed') {
        status.value = '解析完成，资料可在目标知识库检索';
        return;
      }
      if (result.parse_status === 'failed') {
        status.value = '解析失败，请在 WeKnora 文档列表查看处理详情';
        return;
      }
      status.value = '已上传，等待 WeKnora 解析';
      await new Promise<void>(resolve => setTimeout(resolve, 2500));
    }
    if (active) status.value = '已上传，解析仍在进行，可以稍后刷新解析状态';
  } catch (cause) {
    error.value = String(cause);
    status.value = '已上传，暂时无法查询解析状态';
  } finally {
    polling.value = false;
  }
}

async function push() {
  if (!draft.value) return;
  busy.value = true;
  error.value = '';
  status.value = '正在上传…';
  confirmed.value = false;
  try {
    document.value = await pushWeKnoraDraft({ ...draft.value });
    status.value = 'WeKnora 已接收资料';
  } catch (cause) {
    error.value = String(cause);
    status.value = '';
  } finally {
    busy.value = false;
  }
  if (document.value) await checkDocument();
}
</script>

<template>
  <section class="publish-view" aria-labelledby="weknora-publish-heading">
    <header class="publish-toolbar">
      <div>
        <h1 id="weknora-publish-heading">会话入库</h1>
        <p>选择最近完成的 Codex 会话，用已配置的聊天 API 生成 Markdown。</p>
      </div>
      <button type="button" class="button" :disabled="busy || polling" @click="emit('settings')">WeKnora 配置</button>
    </header>

    <section class="settings-main-panel" aria-label="选择 Codex 会话">
      <div class="publish-toolbar">
        <label>搜索会话<input v-model="query" placeholder="会话标题或日期"></label>
        <button type="button" class="button" :disabled="busy || polling" @click="refresh">刷新列表</button>
      </div>
      <p v-if="!filtered.length" class="settings-empty">当前范围内没有符合条件的已完成会话。</p>
      <ul v-else class="session-list">
        <li v-for="session in filtered" :key="session.id">
          <label>
            <input v-model="selected" type="checkbox" :value="session.id"
              :disabled="busy || polling || (selected.length >= 5 && !selected.includes(session.id))">
            <span><strong>{{ session.title }}</strong>
              <small>{{ displayTime(session.completedAt) }} · {{ session.turnCount }} 轮</small></span>
          </label>
        </li>
      </ul>
      <button type="button" class="button primary" :disabled="busy || polling || !selected.length" @click="generate">
        生成资料（{{ selected.length }}/5）
      </button>
    </section>

    <section v-if="draft" class="settings-main-panel draft-panel" aria-label="预览整理后的资料">
      <label>资料标题<input v-model="draft.title" :disabled="busy || polling" @input="confirmed = false"></label>
      <label>编辑 Markdown<textarea v-model="draft.markdown" rows="10" :disabled="busy || polling" @input="confirmed = false"></textarea></label>
      <details><summary>查看 Markdown 预览</summary><MarkdownView :markdown="draft.markdown" /></details>
      <label class="consent"><input v-model="confirmed" type="checkbox" :disabled="busy || polling">
        已核对内容，确认上传到所配置的知识库</label>
      <p v-if="!configured">请先保存 WeKnora 连接和目标文档知识库。</p>
      <div class="publish-actions">
        <button type="button" class="button primary" :disabled="busy || polling || !configured || !confirmed || !draft.title.trim() || !draft.markdown.trim()" @click="push">
          推送到 WeKnora
        </button>
        <button v-if="document" type="button" class="button" :disabled="busy || polling" @click="checkDocument">刷新解析状态</button>
      </div>
    </section>

    <p v-if="error" class="inline-error" role="alert">{{ error }}</p>
    <p v-if="status" class="publish-status" role="status">{{ status }}<span v-if="document">（文档 ID：{{ document.id }}）</span></p>
  </section>
</template>

<style scoped>
.publish-view { display: grid; align-content: start; gap: 16px; min-height: 0; overflow: auto; padding: 20px clamp(16px, 4vw, 48px); }
.publish-toolbar, .publish-actions { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 12px; }
.publish-toolbar h1, .publish-toolbar p { margin: 0 0 6px; }
.session-list { list-style: none; margin: 12px 0; padding: 0; max-height: 300px; overflow: auto; }
.session-list li { border-bottom: 1px solid var(--border, #cad2da); }
.session-list label, .draft-panel .consent { display: flex; align-items: center; gap: 10px; padding: 8px 0; }
.session-list small { display: block; }
.draft-panel { display: grid; gap: 12px; }
.draft-panel label, .publish-toolbar label { display: grid; gap: 6px; }
.draft-panel textarea { width: 100%; resize: vertical; }
.publish-status { overflow-wrap: anywhere; }
</style>
