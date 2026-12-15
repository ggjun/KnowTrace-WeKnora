<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue';
import { Combine, Sparkles, ListFilter, Trash2, ArrowUpRight, CheckCircle2, CodeXml, Download, Eye, FilePenLine, Files, RefreshCw, Send, X } from 'lucide-vue-next';
import MarkdownView from './MarkdownView.vue';
import {
  editDraft, exportDraft, loadWeKnoraBases, loadWeKnoraSettings, openKnowledgeBase, parseLabel,
  cancelModelTask, processDrafts, type DraftAction, pushDraft, refreshDocument, type ConversationSession, type PublishBatch, type WeKnoraBase,
} from '../weknora';

const props = defineProps<{ active: boolean }>();
const emit = defineEmits<{ inspect: [items: ConversationSession[]]; settings: []; history: []; removed: [] }>();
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
  merge: { label: '合并资料', icon: Combine, hint: '按列表顺序拼接正文并合并来源，另存一份新稿。原稿及回执保留，不调用模型。' },
  expand: { label: '补充完善', icon: Sparkles, hint: '根据正文和你的要求逐份补充步骤、背景与验证方法。所选正文与要求将发送给聊天模型，结果另存为新稿。' },
  focus: { label: '聚焦主题', icon: ListFilter, hint: '逐份剔除与指定主题无关的段落及重复内容。所选正文和主题将发送给聊天模型，结果另存为新稿。' },
  delete: { label: '删除所选', icon: Trash2, hint: '仅删除本机资料和对应回执，无法撤销。原始对话和 WeKnora 已入库文档不受影响。' },
};
const action = ref<DraftAction>('merge');
const instruction = ref('');
const operation = ref<HTMLDialogElement>();
const list = ref<HTMLElement>();
const stage = ref('');
const actionError = ref('');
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
  instruction.value = key === 'merge' ? first.slice(0, 140) + ' · 合集' : key === 'focus' && positions.value.length === 1 ? first : '';
  actionError.value = '';
  operation.value?.showModal();
}

// 写入完成后只勾选本次新稿，避免推送时重复选中原稿。
async function runAction() {
  if (working.value || !positions.value.length) return;
  const count = batch.value.items.length;
  const deletion = action.value === 'delete';
  working.value = true;
  stage.value = '处理中…';
  mutation++;
  actionError.value = error.value = notice.value = '';
  try {
    const updated = await processDrafts(batch.value, positions.value, action.value, instruction.value, text => { stage.value = text; });
    operation.value?.close();
    if (!updated) {
      emit('removed');
      return;
    }
    const next = deletion ? Math.min(positions.value[0], updated.items.length - 1) : count;
    selected.value = deletion ? [] : updated.items.slice(count).map((_, i) => i + count);
    index.value = next;
    raw.value = false;
    batch.value = updated;
    notice.value = deletion ? '所选资料已从本机删除' : '已另存并勾选 ' + selected.value.length + ' 份新稿，原稿已保留';
    if (!deletion && !bases.value.length) void loadBases();
    await nextTick();
    list.value?.querySelector('.current')?.scrollIntoView({ block: 'nearest' });
  } catch (cause) {
    actionError.value = String(cause);
  } finally {
    working.value = false;
    stage.value = '';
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
    if (await exportDraft(batch.value.id, index.value)) notice.value = 'Markdown 已导出';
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

// 标签切换后停止后台轮询，用户随时可以从处理记录再次查询。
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
        // 只更新刚查询的回执，保留用户同时修改的其他资料。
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
    notice.value = '';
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
          :title="key === 'merge' ? '至少勾选两份资料，按列表顺序合并' : entry.hint"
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
      <button v-else class="wk-button" @click="emit('history')">查看处理记录</button>
    </div>
    <div v-if="connectionError && waiting.length" class="wk-alert" role="alert">{{ connectionError }}<button @click="emit('settings')">设置与连接</button></div>
    <div v-if="error" class="wk-alert" role="alert">{{ error }}<button aria-label="关闭提示" @click="error = ''"><X :size="16" /></button></div>
    <div v-if="received || notice" class="receipt" role="status">
      <CheckCircle2 :size="17" />
      <span>{{ notice || ('已接收 ' + received + ' 份资料') }}</span>
      <span v-if="pending.length">{{ pending.length }} 份待解析</span>
      <button v-if="received" :disabled="working" class="wk-button" @click="checkStatus(0, true)">刷新解析状态</button>
    </div>
    <div class="columns">
      <aside class="wk-panel documents">
        <header><strong>已选 {{ selected.length }} / {{ batch.items.length }}</strong>
          <button :disabled="working" @click="selected = selected.length ? [] : batch.items.map((_, i) => i)">
            {{ selected.length ? '清空' : '全选' }}
          </button>
          <button v-if="waiting.length && received" :disabled="working" @click="selected = [...waiting]">选待推送</button>
        </header>
        <div ref="list" class="scroll">
          <div v-for="(entry, i) in batch.items" :key="i" class="row" :class="{ current: i === index }">
            <input v-model="selected" type="checkbox" :value="i" :aria-label="'选择 ' + entry.draft.title"
              :disabled="working">
            <button :aria-current="i === index ? 'true' : undefined" @click="index = i; raw = false">
              <strong>{{ entry.draft.title }}</strong>
              <small>{{ entry.draft.kind }}</small>
              <small v-if="entry.upload?.document" :class="{ done: entry.upload.document.parse_status === 'completed' }">
                {{ entry.upload.name }} · {{ parseLabel(entry.upload.document.parse_status) }}
              </small>
              <small v-else :class="{ failed: entry.upload?.error }">{{ entry.upload?.error ? '推送失败' : '待推送' }}</small>
            </button>
          </div>
        </div>
      </aside>

      <section class="wk-panel reader" aria-label="资料正文">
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
            <p class="byline">{{ item.draft.kind }} · {{ new Date(batch.createdAt).toLocaleDateString('zh-CN') }}</p>
            <MarkdownView :markdown="item.draft.markdown" :title="item.draft.title" />
          </template>
        </article>
      </section>
    </div>

    <dialog ref="operation" class="wk-dialog confirm" :aria-label="actions[action].label" @cancel="working && $event.preventDefault()">
      <header><h2>{{ actions[action].label }} · {{ positions.length }} 份</h2>
        <button class="close" :disabled="working" aria-label="关闭操作" @click="operation?.close()"><X :size="17" /></button>
      </header>
      <div class="form">
        <p>{{ actions[action].hint }}</p>
        <ul><li v-for="i in positions" :key="i">{{ batch.items[i].draft.title }}</li></ul>
        <label v-if="action === 'merge'">合并后的标题<input v-model="instruction" maxlength="160" :disabled="working"></label>
        <label v-else-if="action === 'focus'">保留主题<input v-model="instruction" placeholder="例如，只保留日志留存策略及其验证过程" maxlength="500" :disabled="working"></label>
        <label v-else-if="action === 'expand'">补充要求（可选）<textarea v-model="instruction" class="request" maxlength="2000" placeholder="例如，补齐操作步骤，列出风险和检查方法" :disabled="working"></textarea></label>
        <p v-else-if="positions.length === batch.items.length" class="danger">删除全部资料也会移除此批处理记录。</p>
        <p v-if="actionError" class="wk-alert" role="alert">{{ actionError }}</p>
        <p v-if="stage" role="status">{{ stage }}</p>
      </div>
      <footer>
        <button v-if="working && (action === 'focus' || action === 'expand')" class="wk-button" @click="cancelModelTask().catch(cause => actionError = String(cause))">停止处理</button>
        <button v-else class="wk-button" :disabled="working" @click="operation?.close()">取消</button>
        <button class="wk-button" :class="action === 'delete' ? 'remove' : 'primary'" :disabled="working || (['focus', 'merge'].includes(action) && !instruction.trim())" @click="runAction">
          {{ action === 'delete' ? '确认删除' : action === 'merge' ? '合并为新稿' : '生成新稿' }}
        </button>
      </footer>
    </dialog>

    <dialog ref="editor" class="wk-dialog" aria-label="编辑资料" @cancel="working && $event.preventDefault()">
      <header><h2>编辑资料</h2><button class="close" aria-label="关闭编辑" :disabled="working" @click="editor?.close()"><X :size="17" /></button></header>
      <div class="form">
        <label>资料标题<input v-model="title" :disabled="working"></label>
        <label>Markdown 正文<textarea v-model="body" :disabled="working"></textarea></label>
        <p v-if="editError" class="wk-alert" role="alert">{{ editError }}</p>
      </div>
      <footer><button class="wk-button" :disabled="working" @click="editor?.close()">取消</button>
        <button class="wk-button primary" :disabled="working || !title.trim() || !body.trim()" @click="saveChanges">保存修改</button>
      </footer>
    </dialog>

    <dialog ref="confirm" class="wk-dialog confirm" aria-label="确认推送">
      <header><h2>确认推送 {{ pushable.length }} 份资料</h2><button class="close" aria-label="关闭确认" @click="confirm?.close()"><X :size="17" /></button></header>
      <div class="form">
        <p>目标知识库 <strong>{{ selectedBase?.name }}</strong></p>
        <small>{{ baseUrl }} · {{ target }}</small>
        <p v-if="selected.length > pushable.length">已跳过 {{ selected.length - pushable.length }} 份有入库回执的资料。</p>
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
select, .form input, .form textarea { border-radius: 6px; border: 1px solid var(--wk-line); padding: 7px 10px; }
select { min-width: 160px; max-width: min(270px, 25vw); height: 35px; }
.receipt { padding: 9px 16px; min-height: 47px; color: var(--wk-green); background: var(--wk-tint); border-radius: 8px; flex-wrap: wrap; }
.receipt button { margin-left: auto; }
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
.form, .form label { display: grid; gap: 10px; }
.form { padding: 18px 20px; gap: 16px; overflow-wrap: anywhere; }
.form textarea { resize: vertical; height: 38dvh; line-height: 1.75; }
.form label, .form input, .form textarea { min-width: 0; width: 100%; }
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
</style>
