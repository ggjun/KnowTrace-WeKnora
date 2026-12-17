<script setup lang="ts">
import { computed, ref } from 'vue';
import { ArrowRight, Files, Search } from 'lucide-vue-next';
import { parseLabel, type BatchSummary, type ConversationSession } from '../weknora';

const props = defineProps<{ records: BatchSummary[]; busy: boolean }>();
defineEmits<{ clear: [id: string]; open: [id: string]; select: []; inspect: [sources: ConversationSession[]] }>();
const query = ref('');
const confirming = ref('');
const status = ref('全部状态');
const states = ['全部状态', '待推送', '解析中', '解析完成', '异常'];
const filtered = computed(() => {
  const term = query.value.toLocaleLowerCase().trim();
  return props.records.filter(record => {
    const matches = record.sessions.some(s => (s.title + ' ' + s.project).toLocaleLowerCase().includes(term))
      || record.items.some(item => (item.title + ' ' + (item.upload?.name ?? '')).toLocaleLowerCase().includes(term));
    if (term && !matches) return false;
    if (status.value === '全部状态') return true;
    if (record.error) return status.value === '异常';
    return record.items.some(item => {
      if (!item.upload) return status.value === '待推送';
      const phase = item.upload.document?.parse_status;
      if (item.upload.error || ['failed', 'cancelled', 'deleting'].includes(phase ?? '')) return status.value === '异常';
      return status.value === (phase === 'completed' ? '解析完成' : '解析中');
    });
  });
});
</script>

<template>
  <section class="wk-panel history">
    <header>
      <h2>转换批次 <span>{{ filtered.length }}</span></h2>
      <select v-model="status" aria-label="筛选转换记录状态"><option v-for="state in states" :key="state">{{ state }}</option></select>
      <label><Search :size="16" /><input v-model="query" type="search" placeholder="搜索知识、项目或知识库" aria-label="搜索转换记录"></label>
    </header>
    <div v-if="!filtered.length" class="wk-empty">
      <Files :size="36" />
      <h2>{{ busy ? '正在读取转换记录…' : records.length ? '没有符合条件的记录' : '还没有转换记录' }}</h2>
      <button v-if="!records.length && !busy" class="wk-button primary" @click="$emit('select')">选择会话</button>
    </div>
    <div v-else class="records">
      <article v-for="record in filtered" :key="record.id">
        <div class="date">
          <strong>{{ record.createdAt ? new Date(record.createdAt).toLocaleString('zh-CN', { hour12: false }) : '记录异常' }}</strong>
          <button v-if="record.sessions.length" @click="$emit('inspect', record.sessions)">来源会话 {{ record.sessions.length }} 条</button>
        </div>
        <div class="items">
          <p v-if="record.error" class="problem">{{ record.error }}</p>
          <div v-for="(item, index) in record.items" :key="index" class="item">
            <span class="name">{{ item.title }}</span>
            <span class="destination" :title="item.upload?.knowledgeBaseId">{{ item.upload?.name ?? '未选择知识库' }}</span>
            <span :class="{ problem: item.upload?.error || item.upload?.document?.parse_status === 'failed', done: item.upload?.document?.parse_status === 'completed' }">
              {{ item.upload?.error ? '推送失败' : item.upload?.document ? parseLabel(item.upload.document.parse_status) : '待推送' }}
            </span>
            <small v-if="item.upload">{{ new Date(item.upload.attemptedAt).toLocaleString('zh-CN') }} · {{ item.upload.error ?? ('文档 ID ' + item.upload.document?.id) }}</small>
          </div>
        </div>
        <div class="operations">
        <button class="wk-button" :disabled="busy || !record.sessions.length" @click="$emit('open', record.id)">
          {{ record.error ? '重新选择' : '查看知识' }}<ArrowRight :size="14" />
        </button>
        <template v-if="record.error && !record.items.length && record.createdAt">
          <template v-if="confirming === record.id">
            <button class="link" @click="confirming = ''">取消</button>
            <button class="link danger" :disabled="busy" @click="$emit('clear', record.id); confirming = ''">确认删除记录</button>
          </template>
          <button v-else class="link" :disabled="busy" @click="confirming = record.id">删除失败记录</button>
        </template>
        </div>
      </article>
    </div>
  </section>
</template>

<style scoped>
.history { display: grid; grid-template-rows: auto minmax(0,1fr); }
header, label, h2 { display: flex; align-items: center; gap: 10px; }
header { padding: 14px 20px; border-bottom: 1px solid var(--wk-line); flex-wrap: wrap; }
h2 { font-size: 16px; margin-right: auto; }
.wk-empty h2 { margin-right: 0; }
h2 span { font-size: 13px; color: var(--wk-muted); font-weight: 400; }
select, label { padding: 0 10px; border: 1px solid var(--wk-line); border-radius: 7px; min-height: 34px; }
input { border: none; max-width: 200px; }
.records { overflow-y: auto; }
.operations { display: grid; gap: 8px; }
.operations .link { border: none; background: none; font-size: 12px; color: var(--wk-muted); }
.operations .danger { color: var(--danger); }
article { display: grid; grid-template-columns: 170px minmax(0,1fr) auto; gap: 22px; padding: 22px; align-items: start; border-bottom: 1px solid var(--wk-line); }
article:hover { background: color-mix(in srgb, var(--wk-soft) 45%, transparent); }
.date, .items { display: grid; gap: 12px; overflow-wrap: anywhere; }
.date button { width: fit-content; border: none; background: transparent; color: var(--accent-text); padding: 0; }
.date button:hover { text-decoration: underline; }
.item { display: grid; grid-template-columns: minmax(0,1fr) minmax(96px,22%) 76px; gap: 6px 20px; line-height: 1.6; }
.item + .item { padding-top: 12px; border-top: 1px dashed var(--wk-line); }
.name { font-weight: 600; font-size: 14px; }
.destination, small { color: var(--wk-muted); }
small { grid-column: 1/-1; font-size: 12px; }
.done { color: var(--wk-green); }
.problem { color: var(--danger); }
@media (max-width: 950px) {
  article { grid-template-columns: 1fr auto; gap: 12px; padding: 16px; }
  .date { display: flex; align-items: center; flex-wrap: wrap; }
  .items { grid-row: 2; grid-column: 1/-1; }
}
</style>
