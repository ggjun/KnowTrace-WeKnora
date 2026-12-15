<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { Files, FolderOpen, LoaderCircle, RefreshCw, X } from 'lucide-vue-next';
import ConversationPicker from './ConversationPicker.vue';
import ConversationSource from './ConversationSource.vue';
import PublishingHistory from './PublishingHistory.vue';
import PublishingPreview from './PublishingPreview.vue';
import {
  generateBatch, listBatches, listSessions, readBatch, openHistory, clearFailure, cancelModelTask,
  type BatchSummary, type ConversationSession, type PublishBatch, type PublishTab,
} from '../weknora';

const props = defineProps<{ active: boolean; modelReady: boolean }>();
const tab = defineModel<PublishTab>('tab', { required: true });
const emit = defineEmits<{ settings: [tab: 'models' | 'weknora'] }>();
const sessions = ref<ConversationSession[]>([]);
const selected = ref<string[]>([]);
const batch = ref<PublishBatch>();
const records = ref<BatchSummary[]>([]);
const sourceDialog = ref<InstanceType<typeof ConversationSource>>();
const preview = ref<InstanceType<typeof PublishingPreview>>();
const loading = ref(false);
const progress = ref('');
const error = ref('');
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

function removedBatch() {
  batch.value = undefined;
  tab.value = 'history';
}
const working = computed(() => Boolean(progress.value || preview.value?.working));
const busy = computed(() => working.value || loading.value);
const headers = {
  select: ['今天，有什么值得留下？', '单批支持 20 条会话、16 万字符，自动分段阅读后综合整理。'],
  preview: ['生成与预览', '资料保存在本机 weknora-history 目录，默认长期保留。核对后手动推送。'],
  history: ['处理记录', '每批保存为一个本机 JSON 文件，默认不自动清理。删除本机资料不影响已入库文档。'],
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
  progress.value = '正在读取所选对话';
  elapsed.value = 0;
  const start = Date.now();
  ticker = setInterval(() => { elapsed.value = Math.floor((Date.now() - start) / 1000); }, 1000);
  error.value = '';
  tab.value = 'preview';
  try {
    const generated = await generateBatch([...selected.value], single, text => { progress.value = text; });
    if (generated.error) {
      error.value = generated.error;
      tab.value = 'select';
    } else {
      batch.value = generated;
    }
  } catch (cause) {
    error.value = String(cause);
    tab.value = 'select';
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
    } else {
      batch.value = record;
      tab.value = 'preview';
    }
  } catch (cause) {
    if (version === request) error.value = String(cause);
  } finally {
    if (version === request) loading.value = false;
  }
}

function showCloseNotice() {
  error.value = '资料正在处理中，完成后可关闭窗口。';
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
        <h1>{{ headers[tab][0] }}</h1>
        <p>{{ headers[tab][1] }}<span v-if="tab === 'select'">所选对话将发送给已配置的聊天模型。</span></p>
      </div>
      <button v-if="tab !== 'select'" class="wk-button folder" @click="showDirectory"><FolderOpen :size="15" />打开目录</button>
      <button v-if="tab !== 'preview'" class="wk-button" :disabled="busy" @click="refresh">
        <RefreshCw :size="15" />{{ tab === 'select' ? '刷新对话' : '刷新记录' }}
      </button>
      <button v-else class="wk-button" :disabled="busy" @click="tab = 'select'">返回选择对话</button>
    </header>
    <div class="content">
      <div v-if="error" class="wk-alert" role="alert">{{ error }}<button aria-label="关闭提示" @click="error = ''"><X :size="16" /></button></div>
      <p v-if="progress || loading" class="progress" role="status">
        <LoaderCircle :size="16"/>{{ progress ? progress + ' · 已用 ' + elapsed + ' 秒' : (tab === 'select' ? '正在读取本机对话…' : '正在读取处理记录…') }}
        <button v-if="progress" class="wk-button stop" @click="cancelModelTask().catch(cause => error = String(cause))">停止生成</button>
      </p>
      <div class="stage">
        <ConversationPicker v-show="tab === 'select'" v-model="selected" :sessions="sessions" :busy="busy"
          :model-ready="modelReady" @inspect="session => sourceDialog?.open([session])" @generate="generate" @models="emit('settings', 'models')" />
        <PublishingHistory v-if="tab === 'history'" :records="records" :busy="busy" @open="reopen" @clear="clearRecord"
          @select="tab = 'select'" @inspect="items => sourceDialog?.open(items)" />
        <PublishingPreview v-if="batch" v-show="tab === 'preview' && !progress" :key="batch.id" ref="preview"
          v-model:batch="batch" @removed="removedBatch" :active="active && tab === 'preview' && !progress" @history="tab = 'history'"
          @inspect="items => sourceDialog?.open(items)" @settings="emit('settings', 'weknora')" />
        <div v-if="tab === 'preview' && !loading && (!batch || progress)" class="wk-panel wk-empty">
          <Files :size="38" />
          <h2>{{ progress ? '正在生成资料' : '还没有生成资料' }}</h2>
          <p v-if="progress">已选择 {{ selected.length }} 条对话，生成后可在处理记录中继续查看。</p>
          <button v-else class="wk-button primary" @click="tab = 'select'">去选择对话</button>
        </div>
      </div>
    </div>
    <ConversationSource ref="sourceDialog" />
  </main>
</template>

<style scoped>
.wk-shell { display: grid; grid-template-rows: auto minmax(0, 1fr); min-height: 0; flex: 1; color: var(--wk-ink); background: var(--wk-bg); }
.banner { display: flex; justify-content: space-between; align-items: center; gap: 12px; padding: 16px var(--wk-inset); background: var(--wk-blue); border-bottom: 1px solid var(--wk-line); }
.banner > div { flex: 1; }
.banner p span { display: inline-block; }
.banner h1 { font-size: 21px; font-weight: 650; letter-spacing: .2px; line-height: 1.45; }
.banner p { margin-top: 4px; color: var(--wk-muted); line-height: 1.6; }
.content { display: flex; flex-direction: column; gap: 12px; min-height: 0; min-width: 0; padding: 16px var(--wk-inset) 20px; }
.stage { display: grid; grid-template-columns: minmax(0, 1fr); grid-template-rows: minmax(0,1fr); flex: 1; min-height: 0; }
.progress { display: flex; gap: 8px; align-items: center; color: var(--wk-muted); }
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
</style>
