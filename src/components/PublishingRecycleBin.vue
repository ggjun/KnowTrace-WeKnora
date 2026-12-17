<script setup lang="ts">
import { computed, nextTick, ref } from 'vue';
import { ArchiveRestore, Clock3, LoaderCircle, Trash2, TriangleAlert, X } from 'lucide-vue-next';
import { knowledgeKindLabel, listRecycledDrafts, removeRecycledDrafts, restoreRecycledDrafts, type PublishBatch, type RecycledDraft } from '../weknora';

const emit = defineEmits<{ restored: [batches: PublishBatch[]] }>();
const dialog = ref<HTMLDialogElement>();
const confirmation = ref<HTMLDialogElement>();
const removalScope = ref<'selected' | 'all'>('selected');
const items = ref<RecycledDraft[]>([]);
const selected = ref<string[]>([]);
const loading = ref(false);
const restoring = ref(false);
const removing = ref(false);
const busy = computed(() => restoring.value || removing.value);
const closeButton = ref<HTMLButtonElement>();
const error = ref('');
const notice = ref('');
const reasons = { delete: '手动删除', merge: '合并知识', expand: 'AI 优化', focus: 'AI 优化（历史）' };
const formatDate = new Intl.DateTimeFormat('zh-CN', { dateStyle: 'short', timeStyle: 'short' });

async function load() {
  if (loading.value) return;
  loading.value = true;
  try {
    items.value = await listRecycledDrafts();
    const available = new Set(items.value.map(item => item.id));
    selected.value = selected.value.filter(id => available.has(id));
  } catch (cause) {
    error.value = [error.value, '无法读取回收站，' + String(cause)].filter(Boolean).join('。');
  } finally {
    loading.value = false;
  }
}

function open() {
  items.value = [];
  selected.value = [];
  error.value = notice.value = '';
  dialog.value?.showModal();
  void load();
}

function selectedBatches() {
  const picked = new Set(selected.value);
  const groups = new Map<string, string[]>();
  for (const item of items.value) {
    if (!picked.has(item.id)) continue;
    const group = groups.get(item.batchId);
    if (group) group.push(item.id);
    else groups.set(item.batchId, [item.id]);
  }
  return groups;
}

// 各批还原独立写入，部分失败时保留其余可还原的勾选并显示错误。
async function restore() {
  if (busy.value || loading.value || !selected.value.length) return;
  restoring.value = true;
  error.value = notice.value = '';
  const groups = selectedBatches();
  try {
    const results = await Promise.allSettled(Array.from(groups, async ([batchId, ids]) => ({
      batch: await restoreRecycledDrafts(batchId, ids), ids,
    })));
    const restoredIds = new Set<string>();
    const updated: PublishBatch[] = [];
    const failures = new Set<string>();
    for (const result of results) {
      if (result.status === 'fulfilled') {
        updated.push(result.value.batch);
        result.value.ids.forEach(id => restoredIds.add(id));
      } else {
        failures.add(String(result.reason));
      }
    }
    if (restoredIds.size) {
      items.value = items.value.filter(item => !restoredIds.has(item.id));
      selected.value = selected.value.filter(id => !restoredIds.has(id));
      notice.value = `已还原 ${restoredIds.size} 份知识，可在原转换记录中查看。`;
      emit('restored', updated);
    }
    if (failures.size) {
      error.value = Array.from(failures).join('。');
      await load();
    }
  } finally {
    restoring.value = false;
  }
}

function confirmRemoval(scope: 'selected' | 'all') {
  if (busy.value || loading.value || (scope === 'selected' && !selected.value.length)) return;
  removalScope.value = scope;
  confirmation.value?.showModal();
}

async function remove() {
  if (busy.value) return;
  const request = removalScope.value === 'all'
    ? { scope: 'all' } as const
    : { scope: 'selected', batches: Object.fromEntries(selectedBatches()) } as const;
  removing.value = true;
  error.value = notice.value = '';
  confirmation.value?.close();
  try {
    const result = await removeRecycledDrafts(request);
    if (result.failures.length) {
      error.value = '部分知识文件清理失败。' + Array.from(new Set(result.failures)).join('。');
    }
    if (result.removed) notice.value = `已永久删除 ${result.removed} 份知识。`;
    else if (!result.failures.length) notice.value = '此次没有需要删除的知识。';
  } catch (cause) {
    error.value = '无法清理回收站，' + String(cause);
  } finally {
    await load();
    removing.value = false;
    await nextTick();
    closeButton.value?.focus({ preventScroll: true });
  }
}

defineExpose({ open, busy });
</script>

<template>
  <dialog ref="dialog" class="wk-dialog recycle-bin" aria-label="知识回收站" @cancel="busy && $event.preventDefault()">
    <header>
      <div class="heading"><Trash2 :size="18" aria-hidden="true" /><h2>知识回收站</h2></div>
      <button ref="closeButton" class="close" aria-label="关闭回收站" autofocus :disabled="busy" @click="dialog?.close()"><X :size="17" /></button>
    </header>
    <div class="body">
      <div class="retention">
        <Clock3 :size="18" aria-hidden="true" />
        <p><strong>进入回收站后保留 7 天</strong><span>这里存放手动删除的知识，以及合并或 AI 优化后回收的原稿。到期自动清理。</span></p>
      </div>
      <p v-if="error" class="wk-alert" role="alert">
        {{ error }}<button :disabled="loading || busy" @click="error = ''; load()">重新读取</button>
      </p>
      <p v-if="notice" class="restored" role="status">{{ notice }}</p>
      <div v-if="loading && !items.length" class="empty" role="status">
        <LoaderCircle :size="22" class="spin" aria-hidden="true" />正在读取回收站…
      </div>
      <template v-else-if="items.length">
        <div class="list-toolbar">
          <strong>共 {{ items.length }} 份知识</strong>
          <div class="list-actions">
            <button class="wk-button" :disabled="loading || busy"
              @click="selected = selected.length === items.length ? [] : items.map(item => item.id)">
              {{ selected.length === items.length ? '清空选择' : '全选' }}
            </button>
            <button class="wk-button danger-button" :disabled="loading || busy" @click="confirmRemoval('all')">清空回收站</button>
          </div>
        </div>
        <ul class="entries">
          <li v-for="item in items" :key="item.id">
            <label class="entry" :class="{ checked: selected.includes(item.id) }">
              <input v-model="selected" type="checkbox" :value="item.id" :disabled="busy || loading">
              <span class="item-copy"><strong>{{ item.title }}</strong>
                <small>{{ knowledgeKindLabel(item.kind) }} · 移入于 {{ formatDate.format(new Date(item.recycledAt)) }}</small></span>
              <span class="item-retention"><span class="reason">{{ reasons[item.reason] }}</span>
                <small>{{ formatDate.format(new Date(item.expiresAt)) }} 到期</small></span>
            </label>
          </li>
        </ul>
      </template>
      <div v-else-if="!error" class="empty">
        <Trash2 :size="23" aria-hidden="true" /><strong>回收站为空</strong>
      </div>
    </div>
    <footer>
      <span class="selection" role="status">{{ removing ? '正在清理…' : `已选 ${selected.length} 份` }}</span>
      <button class="wk-button danger-button" :disabled="!selected.length || loading || busy" @click="confirmRemoval('selected')">删除所选</button>
      <button class="wk-button" :disabled="busy" @click="dialog?.close()">关闭</button>
      <button class="wk-button primary" :disabled="!selected.length || loading || busy" @click="restore">
        <LoaderCircle v-if="restoring" :size="15" class="spin" aria-hidden="true" />
        <ArchiveRestore v-else :size="15" aria-hidden="true" />{{ restoring ? '正在还原…' : '还原所选' }}
      </button>
    </footer>
  </dialog>
  <dialog ref="confirmation" class="wk-dialog removal-confirmation" aria-labelledby="recycle-confirm-title" aria-describedby="recycle-confirm-description">
    <header><div class="heading"><TriangleAlert :size="18" aria-hidden="true" /><h2 id="recycle-confirm-title">
      {{ removalScope === 'all' ? '清空回收站' : '永久删除所选知识' }}
    </h2></div></header>
    <div class="body" id="recycle-confirm-description">
      <p>{{ removalScope === 'all' ? '清空后，回收站内的全部本机知识将立即删除，无法还原。' : `所选的 ${selected.length} 份本机知识将立即删除，无法还原。` }}</p>
      <small>原始会话和已推送文档仍可在各自的位置访问。</small>
    </div>
    <footer>
      <button class="wk-button" autofocus @click="confirmation?.close()">取消</button>
      <button class="wk-button remove-confirm" :disabled="busy" @click="remove">
        {{ removalScope === 'all' ? '确认清空' : '永久删除' }}
      </button>
    </footer>
  </dialog>
</template>

<style scoped>
.recycle-bin { width: min(700px, 92vw); }
.recycle-bin > header, .recycle-bin > footer { z-index: 1; }
.heading, .retention, .list-toolbar, .list-actions, .entry { display: flex; align-items: center; gap: 10px; }
.heading > svg { color: var(--wk-navy); }
.body { display: grid; gap: 12px; padding: 16px 20px; }
.retention { align-items: flex-start; padding: 12px; border-radius: 8px; background: var(--wk-blue); color: var(--wk-navy); }
.retention > svg { flex: none; margin-top: 2px; }
.retention span, .entry small { display: block; margin-top: 4px; color: var(--wk-muted); line-height: 1.55; font-size: 12px; }
.list-toolbar { justify-content: space-between; }
.list-actions { flex-wrap: wrap; justify-content: flex-end; gap: 7px; }
.list-toolbar button { min-height: 30px; }
.entries { list-style: none; padding: 0; margin: 0; border: 1px solid var(--wk-line); border-radius: 8px; }
.entries > li + li { border-top: 1px solid var(--wk-line); }
.entry { padding: 11px 12px; cursor: pointer; }
.entry:hover, .entry.checked { background: var(--wk-blue); }
.entry input, .entry .reason { flex: none; }
.entry .item-copy { flex: 1; min-width: 0; overflow-wrap: anywhere; }
.entry strong { font-size: 13px; }
.item-retention { flex: none; text-align: right; }
.reason { display: inline-block; border-radius: 5px; background: var(--wk-soft); color: var(--wk-ink); padding: 2px 7px; font-size: 12px; }
.restored { color: var(--wk-green); }
.selection { margin-right: auto; font-size: 13px; color: var(--wk-muted); }
.recycle-bin > footer { flex-wrap: wrap; }
.wk-button.danger-button { color: var(--danger); }
.removal-confirmation { width: min(450px, calc(100vw - 28px)); }
.removal-confirmation :is(.heading svg, small) { color: var(--danger); }
.wk-button.remove-confirm { background: #ac272e; color: white; border-color: transparent; }
.wk-button.remove-confirm:hover:not(:disabled) { background: #912027; }
.empty { display: grid; justify-items: center; gap: 9px; padding: 28px 12px; color: var(--wk-muted); }
.spin { animation: rotate 1s linear infinite; }
@keyframes rotate { to { transform: rotate(360deg); } }
@media (prefers-reduced-motion: reduce) { .spin { animation: none; } }
@media (max-width: 540px) {
  .entry { display: grid; grid-template-columns: auto minmax(0, 1fr); }
  .item-retention { grid-column: 2; display: flex; align-items: center; gap: 8px; flex-wrap: wrap; text-align: left; }
  .item-retention small { margin: 0; }
}
</style>
