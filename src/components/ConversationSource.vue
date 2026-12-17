<script setup lang="ts">
import { computed, ref } from 'vue';
import { X } from 'lucide-vue-next';
import { readSession, type ConversationSession, type ConversationDetail } from '../weknora';
import { clientLabel, clientSources } from '../usage';

const dialog = ref<HTMLDialogElement>();
const sources = ref<ConversationSession[]>([]);
const selected = ref('');
const result = ref<ConversationDetail>();
const error = ref('');
const source = computed(() => sources.value.find(item => item.id === selected.value));
const client = computed(() => {
  const key = clientSources.find(item => item === source.value?.source);
  return key ? clientLabel(key) : source.value?.source;
});
let request = 0;

async function read(id: string) {
  const version = ++request;
  selected.value = id;
  result.value = undefined;
  error.value = '';
  try {
    const detail = await readSession(id);
    if (version === request) result.value = detail;
  } catch (cause) {
    if (version === request) error.value = String(cause);
  }
}

// 历史对话可能已有新轮次，只展示本批次生成时的轮次范围。
function open(items: ConversationSession[]) {
  if (!items.length) return;
  sources.value = items;
  void read(items[0].id);
  dialog.value?.showModal();
}

function close() {
  request++;
  result.value = undefined;
}

defineExpose({ open });
</script>

<template>
  <dialog ref="dialog" class="wk-dialog" aria-label="核对来源" @close="close">
    <header>
      <h2>核对来源</h2>
      <button class="close" aria-label="关闭原文" @click="dialog?.close()"><X :size="18" /></button>
    </header>
    <div class="details">
      <select v-if="sources.length > 1" aria-label="选择来源" :value="selected" @change="read(($event.target as HTMLSelectElement).value)">
        <option v-for="(entry, index) in sources" :key="entry.id" :value="entry.id">来源 {{ index + 1 }} · {{ entry.title }}</option>
      </select>
      <h3 v-else>{{ source?.title }}</h3>
      <p>{{ client }} · {{ source?.turnCount }} 轮 {{ source?.project }}</p>
    </div>
    <div v-if="error" role="alert" class="wk-alert">{{ error }}</div>
    <div v-else-if="!result" class="wk-empty">正在读取会话原文…</div>
    <template v-else-if="source">
      <p v-if="result.session.turnCount < source.turnCount" class="wk-alert">原始会话已变化，部分轮次可能缺失。</p>
      <article v-for="(turn, index) in result.turns.slice(0, source.turnCount)" :key="index">
        <h3>用户 <time>{{ new Date(turn.completedAt).toLocaleString('zh-CN') }}</time></h3>
        <p>{{ turn.user }}</p>
        <h3>助手</h3>
        <p>{{ turn.assistant }}</p>
      </article>
    </template>
  </dialog>
</template>

<style scoped>
.details, article { padding: 18px 24px; overflow-wrap: anywhere; }
.details { background: var(--wk-blue); }
.details p, time { color: var(--wk-muted); margin-top: 8px; font-size: 12px; font-weight: 400; }
select { width: 100%; border: 1px solid var(--wk-line); border-radius: 6px; padding: 9px; }
article + article { border-top: 1px solid var(--wk-line); }
h3 { font-size: 14px; }
time { margin-left: 10px; }
article p { white-space: pre-wrap; font-size: 14px; line-height: 1.8; margin-top: 7px; }
article p + h3 { margin-top: 18px; color: var(--wk-green); }
</style>
