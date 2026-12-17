<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue';
import { Combine, Sparkles, Trash2, ArrowUpRight, Check, CheckCircle2, Clock3, CodeXml, Download, Eye, FilePenLine, Files, LoaderCircle, RefreshCw, Send, X } from 'lucide-vue-next';
import MarkdownView from './MarkdownView.vue';
import {
  editDraft, exportDraft, knowledgeKindLabel, loadWeKnoraBases, loadWeKnoraSettings, openKnowledgeBase, parseLabel,
  cancelModelTask, processDrafts, type DraftAction, pushDraft, refreshDocument, type ConversationSession, type PublishBatch, type WeKnoraBase,
} from '../weknora';

const props = defineProps<{ active: boolean; modelReady: boolean; modelName: string }>();
const emit = defineEmits<{ inspect: [items: ConversationSession[]]; settings: []; history: []; removed: [count: number]; recycle: [] }>();
const batch = defineModel<PublishBatch>('batch', { required: true });
const index = ref(0);
const item = computed(() => batch.value.items[index.value]);
const sources = computed(() => batch.value.sessions.filter(s => item.value.draft.sourceIds.includes(s.id)));
const waiting = computed(() => batch.value.items.flatMap((entry, i) => entry.upload?.document ? [] : [i]));
const received = computed(() => batch.value.items.length - waiting.value.length);
const pending = computed(() => batch.value.items.flatMap((entry, i) => {
  const doc = entry.upload?.document;
  return doc && !['completed', 'failed', 'cancelled', 'deleting'].includes(doc.parse_status) ? [i] : [];
}));
const selected = ref<number[]>([...waiting.value]);
const positions = computed(() => [...selected.value].sort((a, b) => a - b));
const pushable = computed(() => positions.value.filter(i => waiting.value.includes(i)));
const actions = {
  merge: { label: '合并知识', running: '正在合并知识', icon: Combine, hint: '将所选知识合并为一份，保留全部来源。' },
  expand: { label: 'AI 优化', running: '正在 AI 优化', icon: Sparkles, hint: '按你填写的要求补充、聚焦或重组知识，生成新稿。' },
  delete: { label: '删除所选', running: '正在移入回收站', icon: Trash2, hint: '所选知识和回执会移入知识回收站，7 天内可还原。' },
};
const action = ref<DraftAction>('merge');
const instruction = ref('');
const useModel = ref(false);
const recycleOriginals = ref(true);
const operation = ref<HTMLDialogElement>();
const list = ref<HTMLElement>();
const processingTitle = ref<HTMLElement>();
const processing = ref<{ action: DraftAction; positions: number[]; step: number; model: boolean; stopping: boolean }>();
const rowStates = computed(() => {
  const job = processing.value;
  return new Map(job?.positions.map((position, step) => [position, rowProgress(job, step)]));
});
const operationUsesModel = computed(() => action.value === 'expand' || (action.value === 'merge' && useModel.value));
const noticeRecycled = ref(false);
const manual = ref(true);
let mutation = 0;
const raw = ref(false);
const working = ref(false);
const error = ref('');
const notice = ref('');
const editor = ref<HTMLDialogElement>();
const title = ref('');
const body = ref('');
const editError = ref('');
const confirm = ref<HTMLDialogElement>();
const bases = ref<WeKnoraBase[]>([]);
const target = ref('');
const baseUrl = ref('');
const loadingBases = ref(false);
const connectionError = ref('');
const selectedBase = computed(() => bases.value.find(base => base.id === target.value));
let revision = 0;
let timer: ReturnType<typeof setTimeout>;
let polling = false;

function startAction(key: DraftAction) {
  action.value = key;
  const first = batch.value.items[positions.value[0]].draft.title;
  instruction.value = key === 'merge' ? first.slice(0, 140) + ' · 合集' : '';
  useModel.value = false;
  recycleOriginals.value = true;
  operation.value?.showModal();
}

function rowProgress(job: NonNullable<typeof processing.value>, step: number) {
  if (job.stopping) return { icon: Clock3, text: '正在停止…' };
  if (job.action === 'merge' || job.action === 'delete' || step === job.step) {
    return { icon: LoaderCircle, text: actions[job.action].running };
  }
  if (step < job.step) return { icon: Check, text: '已处理 · 待保存' };
  return { icon: Clock3, text: '排队中' };
}

async function stopProcessing() {
  const job = processing.value;
  if (!job || job.stopping) return;
  job.stopping = true;
  try {
    await cancelModelTask();
  } catch (cause) {
    error.value = String(cause);
    job.stopping = false;
  }
}

// 关闭弹窗后在知识列表显示进度，完成时仅勾选新稿。
async function runAction() {
  if (working.value || !positions.value.length || (operationUsesModel.value && !props.modelReady)) return;
  const original = batch.value;
  const picked = [...positions.value];
  const key = action.value;
  const deletion = key === 'delete';
  const recycle = deletion || recycleOriginals.value;
  const recycledCount = recycle ? picked.length : 0;
  working.value = true;
  processing.value = { action: key, positions: picked, step: -1, model: operationUsesModel.value, stopping: false };
  mutation++;
  error.value = notice.value = '';
  noticeRecycled.value = false;
  operation.value?.close();
  const options = { action: key, instruction: instruction.value, useModel: useModel.value, recycleOriginals: recycle };
  void nextTick(() => processingTitle.value?.focus());
  try {
    const updated = await processDrafts(original, picked, options, step => {
      if (processing.value) processing.value.step = step;
    });
    if (!updated) {
      emit('removed', picked.length);
      return;
    }
    const newCount = deletion ? 0 : key === 'merge' ? 1 : picked.length;
    const firstNew = updated.items.length - newCount;
    const wasReadingOriginal = picked.includes(index.value);
    const remainingIndex = index.value - (recycle ? picked.filter(i => i < index.value).length : 0);
    const next = wasReadingOriginal && !deletion
      ? firstNew
      : Math.min(remainingIndex, updated.items.length - 1);
    selected.value = deletion ? [] : updated.items.slice(firstNew).map((_, i) => i + firstNew);
    if (wasReadingOriginal) raw.value = false;
    processing.value = undefined;
    batch.value = updated;
    index.value = next;
    noticeRecycled.value = recycle;
    notice.value = deletion ? `已将 ${recycledCount} 份知识移入回收站`
      : `已生成并勾选 ${selected.value.length} 份新稿${recycle ? `，${recycledCount} 份原稿已移入回收站` : ''}`;
    if (!deletion && !bases.value.length) void loadBases();
    await nextTick();
    if (props.active) list.value?.querySelector('.current')?.scrollIntoView({ block: 'nearest' });
  } catch (cause) {
    const message = String(cause);
    if (message.startsWith('已停止处理')) notice.value = '已停止处理，原稿已保留';
    else error.value = actions[key].label + '失败，' + message;
  } finally {
    working.value = false;
    processing.value = undefined;
    if (props.active && !document.activeElement?.closest('button, input, select, textarea')) {
      void nextTick(() => list.value?.querySelector<HTMLElement>('.current button')?.focus({ preventScroll: true }));
    }
    if (batch.value) schedulePoll(0);
  }
}

// 按当前服务重新读取可见的文档库。默认库失效时等待用户选择。
async function loadBases() {
  const version = ++revision;
  loadingBases.value = true;
  connectionError.value = '';
  try {
    const settings = await loadWeKnoraSettings();
    if (!settings.hasApiKey) throw new Error('请先配置 WeKnora 连接');
    const result = await loadWeKnoraBases(settings.baseUrl, '');
    if (version !== revision) return;
    bases.value = result;
    manual.value = !settings.knowledgeBaseId;
    const preferred = baseUrl.value === settings.baseUrl && target.value ? target.value : settings.knowledgeBaseId;
    target.value = result.some(base => base.id === preferred) ? preferred : '';
    baseUrl.value = settings.baseUrl;
    if (!result.length) connectionError.value = '当前密钥下没有可访问的文档知识库';
  } catch (cause) {
    if (version !== revision) return;
    connectionError.value = String(cause);
    bases.value = [];
    target.value = '';
  } finally {
    if (version === revision) loadingBases.value = false;
  }
}

function startEditing() {
  const draft = item.value.draft;
  title.value = draft.title;
  body.value = draft.markdown.replace(/^# [^\n]+\n+/, '');
  editError.value = '';
  editor.value?.showModal();
}

async function saveChanges() {
  if (!body.value.trim() || !title.value.trim() || working.value) return;
  working.value = true;
  noticeRecycled.value = false;
  try {
    const markdown = '# ' + title.value.trim() + '\n\n' + body.value.trim() + '\n';
    batch.value = await editDraft(batch.value.id, index.value, title.value, markdown);
    raw.value = false;
    notice.value = '修改已保存到本机';
    editor.value?.close();
  } catch (cause) {
    editError.value = String(cause);
  } finally {
    working.value = false;
  }
}

async function download() {
  try {
    if (await exportDraft(batch.value.id, index.value)) {
      noticeRecycled.value = false;
      notice.value = 'Markdown 已导出';
    }
  } catch (cause) {
    error.value = String(cause);
  }
}

async function openLibrary() {
  try {
    await openKnowledgeBase(item.value.upload?.knowledgeBaseId);
  } catch (cause) {
    error.value = String(cause);
  }
}

// 批量确认后锁定目标与选中项，逐份接收回执。失败项保持勾选，可单独重试。
async function publish() {
  if (!selectedBase.value || working.value || !pushable.value.length) return;
  const destination = selectedBase.value;
  const ids = [...pushable.value];
  const url = baseUrl.value;
  working.value = true;
  noticeRecycled.value = false;
  confirm.value?.close();
  error.value = '';
  let accepted = 0;
  try {
    for (const [step, position] of ids.entries()) {
      notice.value = '正在推送到「' + destination.name + '」 ' + (step + 1) + ' / ' + ids.length;
      const updated = await pushDraft(batch.value.id, position, batch.value.items[position].draft, url, destination.id);
      batch.value = updated;
      if (updated.items[position].upload?.document) {
        accepted++;
        selected.value = selected.value.filter(i => i !== position);
      }
    }
    if (pushable.value.length) {
      index.value = pushable.value[0];
      error.value = pushable.value.length + ' 份推送失败，可核对后重试';
    }
  } catch (cause) {
    error.value = String(cause);
  } finally {
    working.value = false;
    if (manual.value && !pushable.value.length) target.value = '';
    notice.value = accepted ? '本次已推送 ' + accepted + ' 份至「' + destination.name + '」' : '';
    schedulePoll(0);
  }
}

// 标签切换后停止后台轮询，用户随时可以从转换记录再次查询。
function schedulePoll(attempt: number) {
  clearTimeout(timer);
  if (props.active && pending.value.length && attempt < 30) {
    timer = setTimeout(() => checkStatus(attempt), 3000);
  }
}

async function checkStatus(attempt = 0, manual = false) {
  if (polling || working.value || !props.active) return;
  polling = true;
  const version = mutation;
  if (manual) error.value = '';
  const ids = manual ? batch.value.items.flatMap((entry, i) => entry.upload?.document ? [i] : []) : pending.value;
  try {
    for (const i of ids) {
      if (!props.active || working.value || mutation !== version) break;
      try {
        const updated = await refreshDocument(batch.value.id, i);
        if (working.value || mutation !== version) break;
        // 只更新刚查询的回执，保留用户同时修改的其他知识。
        batch.value.items[i].upload = updated.items[i].upload;
      } catch (cause) {
        error.value = '解析状态查询失败，' + String(cause);
      }
    }
  } finally {
    polling = false;
    schedulePoll(attempt + 1);
  }
}

watch(() => props.active, active => {
  if (active) {
    if (waiting.value.length) { target.value = ''; void loadBases(); }
    schedulePoll(0);
  } else {
    clearTimeout(timer);
    revision++;
  }
}, { immediate: true });
onBeforeUnmount(() => { clearTimeout(timer); revision++; });
defineExpose({ working });
</script>

<template>
  <div class="preview">
    <div class="controls wk-panel">
      <div class="tools">
        <button v-for="(entry, key) in actions" :key="key" class="wk-button" :class="{ danger: key === 'delete' }"
          :title="key === 'merge' ? '至少勾选两份知识，按列表顺序合并' : entry.hint"
          :disabled="working || selected.length < (key === 'merge' ? 2 : 1)" @click="startAction(key)">
          <component :is="entry.icon" :size="15" />{{ entry.label }}
        </button>
      </div>
      <div v-if="waiting.length" class="destination">
        <label for="knowledge-target">目标知识库</label>
        <button v-if="bases.length" class="config-link" title="查看 WeKnora 连接配置" :disabled="working" @click="emit('settings')">{{ bases.length }} 个可用</button>
        <select id="knowledge-target" v-model="target" aria-label="目标知识库" :disabled="loadingBases || working || !bases.length">
          <option value="" disabled>{{ loadingBases ? '正在读取…' : '请选择文档知识库' }}</option>
          <option v-for="base in bases" :key="base.id" :value="base.id">
            {{ base.name }}{{ bases.some(other => other.id !== base.id && other.name === base.name) ? ' · ' + base.id : '' }}
          </option>
        </select>
        <button class="wk-button tool" title="刷新知识库" aria-label="刷新知识库" :disabled="loadingBases || working" @click="loadBases"><RefreshCw :size="15" /></button>
        <button class="wk-button primary" :disabled="!pushable.length || !selectedBase || working || loadingBases" @click="confirm?.showModal()">
          <Send :size="15" />推送所选
        </button>
      </div>
      <button v-else class="wk-button" @click="emit('history')">查看转换记录</button>
    </div>
    <div v-if="connectionError && waiting.length" class="wk-alert" role="alert">{{ connectionError }}<button @click="emit('settings')">设置与连接</button></div>
    <div v-if="error" class="wk-alert" role="alert">{{ error }}<button aria-label="关闭提示" @click="error = ''"><X :size="16" /></button></div>
    <div v-if="received || notice" class="receipt" role="status">
      <CheckCircle2 :size="17" />
      <span>{{ notice || ('已接收 ' + received + ' 份知识') }}</span>
      <button v-if="noticeRecycled" class="wk-button" :disabled="working" @click="emit('recycle')">查看回收站</button>
      <span v-if="pending.length">{{ pending.length }} 份待解析</span>
      <button v-if="received" :disabled="working" class="wk-button refresh-status" @click="checkStatus(0, true)">刷新解析状态</button>
    </div>
    <div class="columns">
      <aside class="wk-panel documents">
        <header><strong>已选 {{ selected.length }} / {{ batch.items.length }}</strong>
          <button :disabled="working" @click="selected = selected.length ? [] : batch.items.map((_, i) => i)">
            {{ selected.length ? '清空' : '全选' }}
          </button>
          <button v-if="waiting.length && received" :disabled="working" @click="selected = [...waiting]">选待推送</button>
        </header>
        <div v-if="processing" class="work-status">
          <div ref="processingTitle" role="status" tabindex="-1">
            <LoaderCircle :size="16" class="spinner" aria-hidden="true" />
            <span>{{ processing.stopping ? '正在停止…' : actions[processing.action].running }}</span>
            <span v-if="processing.step >= 0 && processing.action === 'expand'" class="step">
              {{ processing.step + 1 }} / {{ processing.positions.length }}
            </span>
          </div>
          <button v-if="processing.model && processing.step >= 0" class="wk-button stop-job"
            :disabled="processing.stopping" @click="stopProcessing">停止</button>
        </div>
        <div ref="list" class="scroll">
          <div v-for="(entry, i) in batch.items" :key="i" class="row" :class="{ current: i === index, processing: rowStates.has(i) }">
            <input v-model="selected" type="checkbox" :value="i" :aria-label="'选择 ' + entry.draft.title"
              :disabled="working">
            <button :aria-current="i === index ? 'true' : undefined" @click="index = i; raw = false">
              <strong>{{ entry.draft.title }}</strong>
              <small>{{ knowledgeKindLabel(entry.draft.kind) }}</small>
              <small v-if="rowStates.has(i)" class="row-state">
                <component :is="rowStates.get(i)?.icon" :size="13" :class="{ spinner: rowStates.get(i)?.icon === LoaderCircle }" aria-hidden="true" />
                {{ rowStates.get(i)?.text }}
              </small>
              <small v-else-if="entry.upload?.document" :class="{ done: entry.upload.document.parse_status === 'completed' }">
                {{ entry.upload.name }} · {{ parseLabel(entry.upload.document.parse_status) }}
              </small>
              <small v-else :class="{ failed: entry.upload?.error }">{{ entry.upload?.error ? '推送失败' : '待推送' }}</small>
            </button>
          </div>
        </div>
      </aside>

      <section class="wk-panel reader" aria-label="知识正文">
        <header>
          <button class="sources" :title="sources.map(s => s.title).join('、')" @click="emit('inspect', sources)"><Files :size="15" />核对来源 · {{ sources.length }} 条</button>
          <button class="wk-button" :aria-pressed="raw" @click="raw = !raw">
            <Eye v-if="raw" :size="15" /><CodeXml v-else :size="15" />{{ raw ? '阅读预览' : 'Markdown' }}
          </button>
          <button v-if="!item.upload?.document" class="wk-button" :disabled="working" @click="startEditing"><FilePenLine :size="15" />编辑</button>
          <button v-else class="wk-button" @click="openLibrary">查看知识库<ArrowUpRight :size="14" /></button>
          <button class="wk-button tool" title="导出 Markdown" aria-label="导出 Markdown" @click="download"><Download :size="16" /></button>
        </header>
        <div v-if="item.upload?.error" class="wk-alert">{{ item.upload.name }} · {{ item.upload.error }}</div>
        <article :key="index" class="scroll">
          <pre v-if="raw">{{ item.draft.markdown }}</pre>
          <template v-else>
            <h1>{{ item.draft.title }}</h1>
            <p class="byline">{{ knowledgeKindLabel(item.draft.kind) }} · {{ new Date(batch.createdAt).toLocaleDateString('zh-CN') }}</p>
            <MarkdownView :markdown="item.draft.markdown" :title="item.draft.title" />
          </template>
        </article>
      </section>
    </div>

    <dialog ref="operation" class="wk-dialog operation" :aria-label="actions[action].label">
      <header><h2>{{ actions[action].label }} · {{ positions.length }} 份</h2>
        <button class="close" :disabled="working" aria-label="关闭操作" @click="operation?.close()"><X :size="17" /></button>
      </header>
      <div class="form operation-body">
        <p class="supporting">{{ actions[action].hint }}</p>
        <details class="operation-sources" :open="positions.length <= 2">
          <summary>所选知识<span>{{ positions.length }} 份</span></summary>
          <ul><li v-for="i in positions" :key="i">{{ batch.items[i].draft.title }}</li></ul>
        </details>
        <label v-if="action === 'merge'" class="text-field">合并后的标题<input v-model="instruction" maxlength="160" :disabled="working"></label>
        <label v-else-if="action === 'expand'" class="text-field">优化要求（可选）<textarea v-model="instruction" class="request" maxlength="2000" placeholder="例如，只保留日志留存策略，补齐操作步骤、风险和检查方法" :disabled="working"></textarea></label>
        <fieldset v-if="action === 'merge'" class="merge-options">
          <legend>合并方式</legend>
          <label :class="{ chosen: !useModel }">
            <input v-model="useModel" type="radio" name="merge-method" :value="false">
            <span><strong>本地拼接</strong><small>按列表顺序保留原文</small></span>
          </label>
          <label :class="{ chosen: useModel }">
            <input v-model="useModel" type="radio" name="merge-method" :value="true">
            <span><strong>模型整合</strong><small>梳理章节并合并重复内容</small></span>
          </label>
        </fieldset>
        <p v-if="operationUsesModel" class="supporting">
          {{ modelReady ? '所选知识正文和填写内容将发送给设置与接入中配置的聊天模型：' + modelName : '请先在「设置与连接」中配置聊天模型。' }}
        </p>
        <label v-if="action !== 'delete'" class="recycle-option">
          <input v-model="recycleOriginals" type="checkbox">
          <span>生成成功后将原稿移入回收站<small>7 天内可还原，逾期自动清理。</small></span>
        </label>
        <p v-else class="supporting">回收范围为本机知识。原始会话和 WeKnora 中的文档仍可照常访问。</p>
      </div>
      <footer>
        <button class="wk-button" :disabled="working" @click="operation?.close()">取消</button>
        <button class="wk-button" :class="action === 'delete' ? 'remove' : 'primary'"
          :disabled="working || (operationUsesModel && !modelReady) || (action === 'merge' && !instruction.trim())" @click="runAction">
          {{ action === 'delete' ? '移入回收站' : action === 'merge' ? '合并为新稿' : '生成优化稿' }}
        </button>
      </footer>
    </dialog>

    <dialog ref="editor" class="wk-dialog" aria-label="编辑知识" @cancel="working && $event.preventDefault()">
      <header><h2>编辑知识</h2><button class="close" aria-label="关闭编辑" :disabled="working" @click="editor?.close()"><X :size="17" /></button></header>
      <div class="form">
        <label class="text-field">知识标题<input v-model="title" :disabled="working"></label>
        <label class="text-field">Markdown 正文<textarea v-model="body" :disabled="working"></textarea></label>
        <p v-if="editError" class="wk-alert" role="alert">{{ editError }}</p>
      </div>
      <footer><button class="wk-button" :disabled="working" @click="editor?.close()">取消</button>
        <button class="wk-button primary" :disabled="working || !title.trim() || !body.trim()" @click="saveChanges">保存修改</button>
      </footer>
    </dialog>

    <dialog ref="confirm" class="wk-dialog confirm" aria-label="确认推送">
      <header><h2>确认推送 {{ pushable.length }} 份知识</h2><button class="close" aria-label="关闭确认" @click="confirm?.close()"><X :size="17" /></button></header>
      <div class="form">
        <p>目标知识库 <strong>{{ selectedBase?.name }}</strong></p>
        <small>{{ baseUrl }} · {{ target }}</small>
        <p v-if="selected.length > pushable.length">已跳过 {{ selected.length - pushable.length }} 份有入库回执的知识。</p>
        <ul><li v-for="i in pushable" :key="i">{{ batch.items[i].draft.title }}</li></ul>
      </div>
      <footer><button class="wk-button" @click="confirm?.close()">返回核对</button>
        <button class="wk-button primary" @click="publish">已核对，确认推送</button>
      </footer>
    </dialog>
  </div>
</template>

<style scoped>
.preview, .documents, .reader { display: flex; flex-direction: column; min-height: 0; min-width: 0; }
.preview { gap: 12px; }
.controls, .destination, .tools, .receipt, header, .row, .sources { display: flex; align-items: center; gap: 9px; }
.controls { justify-content: space-between; padding: 12px 16px; flex-wrap: wrap; }
.tools { flex-wrap: wrap; gap: 7px; }
.tools button { padding-inline: 10px; }
.tools button:not(:disabled) { box-shadow: none; }
.danger { color: var(--danger); }
.remove { color: white; background: #bd3338; border-color: transparent; }
.remove:hover:not(:disabled) { background: #a5232c; }
.form textarea.request { height: 90px; }
.form p { line-height: 1.65; }
.documents header { gap: 7px; font-size: 12px; }
.documents header strong { margin-right: auto; white-space: nowrap; font-size: 13px; }
@media (max-width: 1040px) {
  .controls { gap: 6px; }
  .destination { margin-left: auto; }
  .destination label, .config-link { display: none; }
  .tools .wk-button { padding-inline: 7px; gap: 4px; }
}
@media (max-width: 825px) {
  .tools .wk-button svg { display: none; }
  .destination select { min-width: 142px; max-width: 165px; }
  .documents header { flex-wrap: wrap; }
}
h2 { font-size: 16px; }
small, .byline { color: var(--wk-muted); }
select, .text-field input, .text-field textarea { border-radius: 6px; border: 1px solid var(--wk-line); padding: 7px 10px; }
select { min-width: 160px; max-width: min(270px, 25vw); height: 35px; }
.receipt { padding: 9px 16px; min-height: 47px; color: var(--wk-green); background: var(--wk-tint); border-radius: 8px; flex-wrap: wrap; }
.receipt .refresh-status { margin-left: auto; }
.columns { display: grid; grid-template-columns: clamp(225px, 22vw, 335px) minmax(0, 1fr); gap: 14px; min-height: 0; flex: 1; }
.reader, .documents { overflow: hidden; }
.reader header, .documents header { flex: none; padding: 11px 15px; min-height: 57px; border-bottom: 1px solid var(--wk-line); }
.reader header { background: color-mix(in srgb, var(--wk-soft) 44%, var(--wk-paper)); flex-wrap: wrap; }
.documents header { justify-content: space-between; }
.sources, .documents button { background: transparent; border: none; padding: 0; text-align: left; }
.sources, .documents header button { color: var(--accent-text); min-height: 32px; }
.sources { margin-right: auto; }
.sources:hover, .documents header button:hover { text-decoration: underline; }
.scroll { overflow: auto; min-height: 0; }
.row { padding: 0 14px; align-items: start; border-bottom: 1px solid var(--wk-line); }
.row:hover { background: var(--wk-blue); }
.row.current { box-shadow: inset 3px 0 0 var(--wk-navy); background: var(--wk-soft); }
.row.processing:not(.current) { background: color-mix(in srgb, var(--wk-blue) 60%, var(--wk-paper)); }
.row .row-state { display: flex; align-items: center; gap: 5px; color: var(--wk-navy); font-weight: 600; }
.work-status { display: flex; align-items: center; justify-content: space-between; gap: 6px; padding: 6px 12px; min-height: 41px; flex: none; background: var(--wk-blue); border-bottom: 1px solid var(--wk-line); color: var(--wk-navy); }
.work-status [role=status] { display: flex; align-items: center; gap: 6px; font-size: 12px; font-weight: 600; flex-wrap: wrap; }
.work-status .step { font-variant-numeric: tabular-nums; font-weight: 500; }
.work-status .stop-job { font-size: 12px; min-height: 28px; padding: 0 8px; }
.spinner { flex: none; animation: draft-spin 1s linear infinite; }
@keyframes draft-spin { to { transform: rotate(360deg); } }
@media (prefers-reduced-motion: reduce) { .spinner { animation: none; } }
.row button { display: grid; min-width: 0; gap: 6px; flex: 1; line-height: 1.55; padding: 16px 0; overflow-wrap: anywhere; }
.row strong { font-size: 14px; font-weight: 600; }
.row small { font-size: 12px; }
.documents .row input[type=checkbox] { margin-top: 19px; flex: none; }
.config-link { border: none; padding: 0; font-size: 12px; color: var(--wk-muted); background: transparent; }
.config-link:hover { text-decoration: underline; }
.row .done { color: var(--wk-green); }
.row .failed { color: var(--danger); }
.tool { padding: 0 9px; }
article { padding: 28px clamp(25px, 4vw, 64px) 44px; overflow-wrap: anywhere; }
article h1 { font-size: 24px; line-height: 1.45; font-weight: 650; }
.byline { margin: 12px 0 24px; }
article :deep(.markdown) { color: var(--wk-ink); }
article :deep(.markdown h2) { font-size: 17px; margin-block: 24px 10px; }
article :deep(.markdown .memory-conclusion) { padding: 14px 18px; background: var(--wk-blue); border-radius: 7px; }
article :deep(.markdown .memory-conclusion h2) { margin: 0 0 6px; font-size: 14px; }
article :deep(.markdown .memory-conclusion p) { font-size: 15px; }
pre { white-space: pre-wrap; margin: 0; font: 14px/1.8 Menlo, monospace; }
.form, .text-field { display: grid; gap: 8px; }
.form { padding: 18px 20px; gap: 16px; overflow-wrap: anywhere; }
.form textarea { resize: vertical; height: 38dvh; line-height: 1.75; }
.text-field, .text-field input, .text-field textarea { min-width: 0; width: 100%; }
.operation { width: min(540px, calc(100vw - 28px)); max-height: min(720px, calc(100dvh - 28px)); }
.operation[open] { display: grid; grid-template-rows: auto minmax(0, 1fr) auto; overflow: hidden; }
.operation-body { min-height: 0; overflow-y: auto; gap: 13px; }
.operation > header, .operation > footer { position: static; }
.operation-sources { background: var(--wk-soft); border-radius: 7px; padding: 8px 11px; }
.operation-sources summary { color: var(--wk-ink); cursor: pointer; font-size: 13px; font-weight: 600; }
.operation-sources summary span { margin-inline-start: 8px; font-size: 12px; font-weight: 400; color: var(--wk-muted); }
.operation-sources ul { margin: 6px 0 0; padding-inline-start: 17px; line-height: 1.55; font-size: 13px; }
.operation-sources li + li { margin-top: 3px; }
.form .supporting { font-size: 13px; color: var(--wk-muted); }
.merge-options { display: grid; grid-template-columns: repeat(2, minmax(0,1fr)); gap: 8px; border: 0; margin: 0; padding: 0; }
.merge-options legend { margin-bottom: 8px; }
.form .merge-options label { display: flex; align-items: flex-start; gap: 8px; min-height: 55px; padding: 9px 10px; border: 1px solid var(--wk-line); border-radius: 7px; cursor: pointer; }
.form .merge-options label.chosen { background: var(--wk-blue); border-color: var(--wk-navy); }
.form .merge-options input { width: auto; margin: 3px 0 0; accent-color: var(--wk-navy); }
.merge-options small, .recycle-option small { display: block; margin-top: 3px; line-height: 1.5; }
.form .recycle-option { display: grid; grid-template-columns: 16px minmax(0, 1fr); align-items: start; gap: 8px; min-height: 48px; padding: 9px 11px; border-radius: 7px; background: var(--wk-soft); cursor: pointer; }
.form .recycle-option input { inline-size: 15px; block-size: 15px; margin: 3px 0 0; }
.confirm { width: min(500px, 90vw); }
.confirm ul { max-height: 35dvh; overflow-y: auto; margin: 0; padding-left: 18px; line-height: 2; }
@media (max-width: 890px) {
  .config-link { display: none; }
  .columns { grid-template-columns: 185px minmax(0,1fr); gap: 10px; }
  .destination { gap: 7px; }
  .reader header, .documents header { gap: 5px; padding: 9px; }
  .reader .wk-button { padding: 0 8px; }
  .controls { padding: 9px; }
  .reader h1 { font-size: 21px; }
}
@media (max-width: 700px) {
  .columns { grid-template-columns: minmax(0,1fr); grid-template-rows: minmax(140px, 30%) minmax(0,1fr); }
  .destination { flex-wrap: wrap; }
  .destination label { display: none; }
  .destination select { min-width: 130px; }
  .documents header { min-height: 40px; padding-block: 3px; }
}
@media (max-width: 400px) {
  .merge-options { grid-template-columns: minmax(0, 1fr); }
  .operation-body { padding-inline: 14px; }
}
</style>
