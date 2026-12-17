<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { CheckCircle2, Files, FolderOpen, LoaderCircle, RefreshCw, SlidersHorizontal, Trash2, X } from 'lucide-vue-next';
import ConversationPicker from './ConversationPicker.vue';
import ConversationSource from './ConversationSource.vue';
import PublishingHistory from './PublishingHistory.vue';
import PublishingPreview from './PublishingPreview.vue';
import PublishingRecycleBin from './PublishingRecycleBin.vue';
import PublishingGenerationPrompt from './PublishingGenerationPrompt.vue';
import {
  generateBatch, listBatches, listSessions, readBatch, openHistory, clearFailure, cancelModelTask, publishTabLabels,
  type BatchSummary, type ConversationSession, type PublishBatch, type PublishTab,
} from '../weknora';

const props = defineProps<{ active: boolean; modelReady: boolean; modelName: string }>();
const tab = defineModel<PublishTab>('tab', { required: true });
const emit = defineEmits<{ settings: [tab: 'models' | 'weknora'] }>();
const sessions = ref<ConversationSession[]>([]);
const selected = ref<string[]>([]);
const batch = ref<PublishBatch>();
const records = ref<BatchSummary[]>([]);
const sourceDialog = ref<InstanceType<typeof ConversationSource>>();
const generationPrompt = ref<InstanceType<typeof PublishingGenerationPrompt>>();
const preview = ref<InstanceType<typeof PublishingPreview>>();
const recycleBin = ref<InstanceType<typeof PublishingRecycleBin>>();
const loading = ref(false);
const progress = ref('');
const error = ref('');
const historyNotice = ref('');
const elapsed = ref(0);
let ticker: ReturnType<typeof setInterval>;
onBeforeUnmount(() => clearInterval(ticker));

async function showDirectory() {
  try { await openHistory(); } catch (cause) { error.value = String(cause); }
}

async function clearRecord(id: string) {
  if (busy.value) return;
  try {
    await clearFailure(id);
    records.value = records.value.filter(r => r.id !== id);
  } catch (cause) { error.value = String(cause); }
}

function removedBatch(count: number) {
  batch.value = undefined;
  historyNotice.value = `已将 ${count} 份知识移入回收站，7 天内可还原。`;
  tab.value = 'history';
}

function applyRestored(updated: PublishBatch[]) {
  const current = updated.find(entry => entry.id === batch.value?.id);
  if (current) batch.value = current;
  else if (!batch.value && tab.value === 'preview') batch.value = updated[0];
  historyNotice.value = '';
  if (tab.value === 'history') void refresh();
}

const working = computed(() => Boolean(progress.value || preview.value?.working || recycleBin.value?.busy));
const busy = computed(() => working.value || loading.value);
const descriptions = {
  select: '每批最多选择 20 条会话。所选会话会发送给已配置的聊天模型，按已保存的提示词模板生成知识。',
  preview: '知识保存在本机，核对后可手动推送。',
  history: '查看生成的知识、来源会话和推送回执。',
};
let listed = false;
let request = 0;

// 切换页面后，过期的读取结果不覆盖下一页。
async function refresh() {
  const version = ++request;
  const page = tab.value;
  error.value = '';
  loading.value = true;
  try {
    if (page === 'select') {
      const result = await listSessions();
      if (request !== version) return;
      sessions.value = result;
      selected.value = selected.value.filter(id => result.some(s => s.id === id));
      listed = true;
    } else {
      const result = await listBatches();
      if (request !== version) return;
      records.value = result;
      if (page === 'preview' && !batch.value) {
        const recent = result.find(item => item.items.length > 0);
        if (recent) {
          const restored = await readBatch(recent.id);
          if (request === version) batch.value = restored;
        }
      }
    }
  } catch (cause) {
    if (request === version) error.value = String(cause);
  } finally {
    if (request === version) loading.value = false;
  }
}

watch([tab, () => props.active], () => {
  request++;
  loading.value = false;
  if (!props.active || working.value) return;
  error.value = '';
  if (tab.value === 'history' || (tab.value === 'select' && !listed) || (tab.value === 'preview' && !batch.value)) {
    void refresh();
  }
}, { immediate: true, flush: 'sync' });

async function generate(single: boolean) {
  if (busy.value || !selected.value.length) return;
  progress.value = '正在读取所选会话';
  elapsed.value = 0;
  const start = Date.now();
  ticker = setInterval(() => { elapsed.value = Math.floor((Date.now() - start) / 1000); }, 1000);
  error.value = '';
  tab.value = 'preview';
  try {
    const generated = await generateBatch([...selected.value], single, text => { progress.value = text; });
    if (generated.error) {
      tab.value = 'select';
      error.value = generated.error;
    } else {
      batch.value = generated;
    }
  } catch (cause) {
    tab.value = 'select';
    error.value = String(cause);
  } finally {
    clearInterval(ticker);
    progress.value = '';
  }
}

async function reopen(id: string) {
  if (busy.value) return;
  error.value = '';
  const version = ++request;
  loading.value = true;
  try {
    const record = await readBatch(id);
    if (version !== request) return;
    if (record.error) {
      selected.value = record.sessions.map(s => s.id);
      tab.value = 'select';
    } else if (record.items.length) {
      batch.value = record;
      tab.value = 'preview';
    } else {
      error.value = '这批知识已移入回收站。';
      void refresh();
    }
  } catch (cause) {
    if (version === request) error.value = String(cause);
  } finally {
    if (version === request) loading.value = false;
  }
}

function showCloseNotice() {
  error.value = '知识正在处理中，完成后可关闭窗口。';
}

watch(working, value => {
  if (!value && tab.value === 'history') void refresh();
});

defineExpose({ working, showCloseNotice });
</script>

<template>
  <main class="wk-shell">
    <header class="banner">
      <div>
        <h1>{{ publishTabLabels[tab] }}</h1>
        <p>{{ descriptions[tab] }}</p>
      </div>
      <button v-if="tab === 'select'" class="wk-button" :disabled="busy" @click="generationPrompt?.open()">
        <SlidersHorizontal :size="15" />提示词模板
      </button>
      <button v-if="tab !== 'select'" class="wk-button" :disabled="working" @click="recycleBin?.open()"><Trash2 :size="15" />知识回收站</button>
      <button v-if="tab !== 'select'" class="wk-button folder" @click="showDirectory"><FolderOpen :size="15" />打开目录</button>
      <button v-if="tab !== 'preview'" class="wk-button" :disabled="busy" @click="refresh">
        <RefreshCw :size="15" />{{ tab === 'select' ? '刷新会话' : '刷新记录' }}
      </button>
      <button v-else class="wk-button" :disabled="busy" @click="tab = 'select'">返回选择会话</button>
    </header>
    <div class="content">
      <div v-if="error" class="wk-alert" role="alert">{{ error }}<button aria-label="关闭提示" @click="error = ''"><X :size="16" /></button></div>
      <div v-if="tab === 'history' && historyNotice" class="history-notice" role="status">
        <CheckCircle2 :size="16" />{{ historyNotice }}
        <button class="wk-button" :disabled="working" @click="recycleBin?.open()">查看回收站</button>
      </div>
      <p v-if="progress || loading" class="progress" role="status">
        <LoaderCircle :size="16"/>{{ progress ? progress + ' · 已用 ' + elapsed + ' 秒' : (tab === 'select' ? '正在读取本机会话…' : '正在读取转换记录…') }}
        <button v-if="progress" class="wk-button stop" @click="cancelModelTask().catch(cause => error = String(cause))">停止生成</button>
      </p>
      <div class="stage">
        <ConversationPicker v-show="tab === 'select'" v-model="selected" :sessions="sessions" :busy="busy"
          :model-ready="modelReady" @inspect="session => sourceDialog?.open([session])" @generate="generate" @models="emit('settings', 'models')" />
        <PublishingHistory v-if="tab === 'history'" :records="records" :busy="busy" @open="reopen" @clear="clearRecord"
          @select="tab = 'select'" @inspect="items => sourceDialog?.open(items)" />
        <PublishingPreview v-if="batch" v-show="tab === 'preview' && !progress" :key="batch.id" ref="preview"
          v-model:batch="batch" @removed="removedBatch" :active="active && tab === 'preview' && !progress" @history="tab = 'history'"
          :model-ready="modelReady" :model-name="modelName" @recycle="recycleBin?.open()" @inspect="items => sourceDialog?.open(items)" @settings="emit('settings', 'weknora')" />
        <div v-if="tab === 'preview' && !loading && (!batch || progress)" class="wk-panel wk-empty">
          <Files :size="38" />
          <h2>{{ progress ? '正在生成知识' : '还没有生成知识' }}</h2>
          <p v-if="progress">已选择 {{ selected.length }} 条会话，生成后可在转换记录中查看。</p>
          <button v-else class="wk-button primary" @click="tab = 'select'">选择会话</button>
        </div>
      </div>
    </div>
    <ConversationSource ref="sourceDialog" />
    <PublishingGenerationPrompt ref="generationPrompt" :model-ready="modelReady" />
    <PublishingRecycleBin ref="recycleBin" @restored="applyRestored" />
  </main>
</template>

<style scoped>
.wk-shell { display: grid; grid-template-rows: auto minmax(0, 1fr); min-height: 0; flex: 1; color: var(--wk-ink); background: var(--wk-bg); }
.banner { display: flex; justify-content: space-between; align-items: center; gap: 12px; padding: 16px var(--wk-inset); background: var(--wk-blue); border-bottom: 1px solid var(--wk-line); }
.banner > div { flex: 1; }
.banner h1 { font-size: 21px; font-weight: 650; letter-spacing: .2px; line-height: 1.45; }
.banner p { margin-top: 4px; color: var(--wk-muted); line-height: 1.6; }
.content { display: flex; flex-direction: column; gap: 12px; min-height: 0; min-width: 0; padding: 16px var(--wk-inset) 20px; }
.stage { display: grid; grid-template-columns: minmax(0, 1fr); grid-template-rows: minmax(0,1fr); flex: 1; min-height: 0; }
.progress { display: flex; gap: 8px; align-items: center; color: var(--wk-muted); }
.history-notice { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding: 8px 12px; border-radius: 8px; background: var(--wk-tint); color: var(--wk-green); }
.progress .stop { margin-left: auto; min-height: 28px; }
.progress svg { animation: rotate 1s linear infinite; }
@keyframes rotate { to { transform: rotate(360deg); } }
@media (prefers-reduced-motion: reduce) { .progress svg { animation: none; } }
@media (max-height: 700px), (max-width: 850px) {
  .banner { padding-block: 10px; }
  .banner h1 { font-size: 18px; }
  .banner p { font-size: 12px; margin-top: 1px; }
  .banner { gap: 7px; }
  .content { padding-block: 11px; }
}
@media (max-width: 700px) {
  .banner { flex-wrap: wrap; justify-content: flex-start; }
  .banner > div { flex: 1 0 100%; }
}
</style>
