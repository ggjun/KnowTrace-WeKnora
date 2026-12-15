<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { CheckSquare, ChevronLeft, ChevronRight, MessagesSquare, Search, SearchX } from 'lucide-vue-next';
import { clientMarks } from '../client-marks';
import { clientLabel, clientSources, dateInput, dateTime } from '../usage';
import type { ConversationSession } from '../weknora';

const props = defineProps<{ sessions: ConversationSession[]; busy: boolean; modelReady: boolean }>();
const selected = defineModel<string[]>({ required: true });
const emit = defineEmits<{ inspect: [session: ConversationSession]; generate: [single: boolean]; models: [] }>();
const limit = 20;
const single = ref(false);
const characters = computed(() => props.sessions.reduce((sum, s) =>
  sum + (selectedIds.value.has(s.id) ? s.charCount || 0 : 0), 0));
const tooLong = computed(() => characters.value > 160000);
const pageSize = 10;
const start = ref('');
const end = ref('');
const search = ref('');
const directory = ref('all');
const page = ref(1);
const scroller = ref<HTMLElement>();
const selectedIds = computed(() => new Set(selected.value));
const invalidRange = computed(() => Boolean(start.value && end.value && start.value > end.value));

// 来源目录按工具归并，表格保留实际的客户端或 CLI 名称。日期以本机时区为准。
const rows = computed(() => props.sessions.map(session => {
  const client = clientSources.find(key => key === session.source);
  const source = client ? clientLabel(client) : session.source;
  const group = client === 'codex-app' || client === 'codex-cli' ? 'Codex'
    : client === 'antigravity-app' || client === 'antigravity-cli' ? 'Antigravity' : source;
  const date = new Date(session.completedAt);
  const day = Number.isNaN(date.getTime()) ? '' : dateInput(date);
  return { session, source, group, mark: client && clientMarks[client], day, at: date.getTime() };
}));

const matches = computed(() => {
  const text = search.value.trim().toLowerCase();
  return rows.value.filter(({ session, day }) =>
    (!start.value || day >= start.value) && (!end.value || (!!day && day <= end.value))
    && (!text || session.title.toLowerCase().includes(text) || session.project.toLowerCase().includes(text) || day.includes(text)));
});
const groups = computed(() => {
  const tools = new Map<string, { name: string; mark?: string; count: number }>();
  for (const { group, mark } of rows.value) {
    if (!tools.has(group)) tools.set(group, { name: group, mark, count: 0 });
  }
  for (const { group } of matches.value) tools.get(group)!.count++;
  return [...tools.values()];
});
const filtered = computed(() => {
  if (directory.value === 'all') return matches.value;
  if (directory.value === 'selected') return matches.value.filter(({ session }) => selectedIds.value.has(session.id));
  return matches.value.filter(row => row.group === directory.value);
});
const pageCount = computed(() => Math.max(1, Math.ceil(filtered.value.length / pageSize)));
const visible = computed(() => filtered.value.slice((page.value - 1) * pageSize, page.value * pageSize));

// 小批次可跨页全选，超过单批上限时只操作当前页，始终保留其他筛选下勾选的项。
const selectPage = computed(() => filtered.value.length > limit);
const bulkIds = computed(() => (selectPage.value ? visible.value : filtered.value).map(row => row.session.id));
const checkedCount = computed(() => bulkIds.value.filter(id => selectedIds.value.has(id)).length);
const checked = computed(() => bulkIds.value.length > 0 && checkedCount.value === bulkIds.value.length);
const overLimit = computed(() => selected.value.length + bulkIds.value.length - checkedCount.value > limit);

function toggleAll() {
  if (checked.value) {
    selected.value = selected.value.filter(id => !bulkIds.value.includes(id));
  } else if (!overLimit.value) {
    selected.value = [...new Set([...selected.value, ...bulkIds.value])];
  }
}

function resetFilters(target = 'all') {
  directory.value = target;
  start.value = '';
  end.value = '';
  search.value = '';
}

watch([directory, start, end, search, () => props.sessions], () => {
  page.value = 1;
  if (scroller.value) scroller.value.scrollTop = 0;
});
watch(page, () => { if (scroller.value) scroller.value.scrollTop = 0; });
watch(pageCount, count => { page.value = Math.min(page.value, count); });
watch(selected, ids => {
  if (!ids.length && directory.value === 'selected') directory.value = 'all';
});
watch(groups, items => {
  if (!['all', 'selected'].includes(directory.value) && !items.some(item => item.name === directory.value)) {
    directory.value = 'all';
  }
});
</script>

<template>
  <section class="picker" aria-label="选择对话">
    <nav class="directory" aria-label="对话目录">
      <h2>目录</h2>
      <button type="button" :aria-pressed="directory === 'all'" @click="directory = 'all'">
        <MessagesSquare :size="16" />全部对话<span>{{ matches.length }}</span>
      </button>
      <button type="button" :aria-pressed="directory === 'selected'" :disabled="!selected.length" @click="resetFilters('selected')">
        <CheckSquare :size="16" />已选对话<span>{{ selected.length }}</span>
      </button>
      <h2 v-if="groups.length">AI 对话工具</h2>
      <button v-for="group in groups" :key="group.name" type="button" :aria-pressed="directory === group.name"
        @click="directory = group.name">
        <img v-if="group.mark" :src="group.mark" width="16" height="16" alt="">
        {{ group.name }}<span>{{ group.count }}</span>
      </button>
    </nav>

    <div class="results">
      <div class="filters">
        <div class="date-range">
          <span>完成日期</span>
          <input v-model="start" type="date" aria-label="开始日期" :max="end || undefined" :aria-invalid="invalidRange">
          至
          <input v-model="end" type="date" aria-label="结束日期" :min="start || undefined" :aria-invalid="invalidRange">
        </div>
        <label class="query">
          <Search :size="15" />
          <input v-model="search" type="search" aria-label="搜索对话" placeholder="搜索会话标题或项目">
        </label>
        <button v-if="search || start || end" type="button" class="link" @click="resetFilters(directory)">重置</button>
      </div>

      <div ref="scroller" class="table-scroll">
        <table aria-label="对话列表">
          <thead>
            <tr>
              <th class="choose">
                <input type="checkbox" :checked="checked" :indeterminate="checkedCount > 0 && !checked"
                  :disabled="busy || !bulkIds.length || overLimit" :aria-label="selectPage ? '全选本页' : '全选筛选结果'" @change="toggleAll">
              </th>
              <th class="subject">会话标题
                <small v-if="overLimit && selected.length >= limit">已选满 {{ limit }} 条，请先取消部分勾选</small>
                <small v-else-if="overLimit">还可选 {{ limit - selected.length }} 条，请逐条勾选</small>
                <small v-else-if="pageCount > 1">{{ selectPage ? '全选本页' : '全选包含其他分页' }}</small>
              </th>
              <th class="source">来源</th>
              <th class="time">完成时间</th>
              <th class="turns">轮次</th>
              <th class="view">操作</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="{ session, source, at, day } in visible" :key="session.id" :class="{ picked: selectedIds.has(session.id) }">
              <td class="choose">
                <input v-model="selected" type="checkbox" :value="session.id" :aria-label="'选择 ' + session.title"
                  :disabled="busy || (selected.length >= limit && !selectedIds.has(session.id))">
              </td>
              <td class="subject">
                <button type="button" :title="session.title" :disabled="busy" @click="emit('inspect', session)">
                  <strong>{{ session.title || '无标题对话' }}</strong>
                  <small v-if="session.project" :title="session.project">{{ session.project }}</small>
                </button>
              </td>
              <td class="source">{{ source }}</td>
              <td class="time" :title="day">{{ day ? dateTime(at) : session.completedAt }}</td>
              <td class="turns">{{ session.turnCount }}</td>
              <td class="view">
                <button type="button" class="link" :disabled="busy" @click="emit('inspect', session)">查看</button>
              </td>
            </tr>
          </tbody>
        </table>
        <div v-if="!filtered.length && !busy" class="empty" role="status">
          <SearchX :size="25" />
          <p v-if="invalidRange">开始日期应早于或等于结束日期。</p>
          <p v-else>{{ sessions.length ? '没有符合筛选条件的对话' : '暂未读取到已完成的对话' }}</p>
          <button v-if="sessions.length" type="button" class="link" @click="resetFilters()">查看全部对话</button>
        </div>
      </div>

      <footer>
        <div class="paging">
          <span>共 {{ filtered.length }} 条</span>
          <template v-if="pageCount > 1">
            <button type="button" aria-label="上一页" :disabled="page === 1" @click="page--"><ChevronLeft :size="16" /></button>
            {{ page }} / {{ pageCount }}
            <button type="button" aria-label="下一页" :disabled="page === pageCount" @click="page++"><ChevronRight :size="16" /></button>
          </template>
        </div>
        <div class="selection">
          <span aria-live="polite">已选 <b>{{ selected.length }}</b> / {{ limit }} 条 · <strong :class="{ excess: tooLong }">{{ characters.toLocaleString('zh-CN') }} 字符{{ tooLong ? '，请分批' : '' }}</strong></span>
          <button type="button" class="link" :disabled="busy || !selected.length" @click="selected = []">清空</button>
        </div>
        <select v-if="modelReady" v-model="single" aria-label="整理方式" :disabled="busy" :title="single ? '所有内容按章节汇成一份' : '相同目标合并，仅独立主题分开'">
          <option :value="false">按主题整理</option>
          <option :value="true">合为一份</option>
        </select>
        <button v-if="modelReady" type="button" class="wk-button primary" :disabled="busy || !selected.length || tooLong || selected.length > limit"
          @click="emit('generate', single)">生成资料</button>
        <button v-else type="button" class="wk-button" :disabled="busy" @click="emit('models')">配置聊天模型</button>
      </footer>
    </div>
  </section>
</template>

<style scoped>
.picker {
  display: grid;
  grid-template-columns: clamp(186px, 15vw, 228px) minmax(0, 1fr);
  grid-template-rows: minmax(0, 1fr);
  gap: 14px;
  min-height: 0;
  min-width: 0;
  color: var(--wk-ink);
  font-size: 13px;
}
.directory, .results {
  min-width: 0;
  min-height: 0;
  border-radius: 10px;
  border: 1px solid var(--wk-line);
  background: var(--wk-paper);
  box-shadow: 0 1px 3px #1c2a4005;
}
.directory { padding: 12px 8px; overflow: auto; }
.directory h2 { color: var(--wk-muted); font-size: 12px; padding: 4px 10px 9px; font-weight: 500; }
.directory h2:not(:first-child) { margin: 12px 5px 0; padding: 18px 5px 8px; border-top: 1px solid var(--wk-line); }
.directory button, .paging button, .link, .subject button {
  background: transparent;
  border: 0;
  border-radius: 6px;
  padding: 0;
}
.directory button, .paging button, .paging, .selection, .filters, .date-range, .query, footer {
  display: flex;
  align-items: center;
  gap: 8px;
}
.directory button { min-height: 39px; width: 100%; padding: 7px 9px; text-align: start; }
.directory button span { margin-left: auto; color: var(--wk-muted); font-size: 12px; }
.directory button[aria-pressed=true] { background: var(--wk-soft); font-weight: 600; }
.directory button:not(:disabled):hover, .link:not(:disabled):hover, .paging button:not(:disabled):hover {
  background: var(--wk-soft);
}
.results { display: grid; grid-template-rows: auto minmax(0, 1fr) auto; overflow: hidden; }
.filters, footer { color: var(--wk-muted); padding: 12px 16px; font-size: 12px; flex-wrap: wrap; }
.filters { border-bottom: 1px solid var(--wk-line); }
.query, .date-range input {
  min-width: 0;
  height: 34px;
  border: 1px solid var(--wk-line);
  border-radius: 6px;
  padding: 0 9px;
  color: var(--wk-ink);
  background: var(--wk-paper);
  font-size: 13px;
}
.query { margin-left: auto; flex: 0 1 235px; color: var(--wk-muted); }
.query:focus-within { outline: 2px solid var(--accent); outline-offset: 1px; }
.query input { width: 100%; min-width: 0; color: var(--wk-ink); background: none; border: 0; outline: none; padding: 0; }
.query input::placeholder { color: var(--wk-muted); }
.table-scroll { min-height: 0; overflow: auto; }
table { width: 100%; border-collapse: separate; border-spacing: 0; table-layout: fixed; text-align: left; }
td, th { padding: 0 8px; border-bottom: 1px solid var(--wk-line); font-size: 12px; color: var(--wk-muted); }
th { position: sticky; top: 0; z-index: 1; background: var(--wk-soft); height: 42px; font-weight: 500; }
td { height: 66px; }
tbody tr:hover, .picked { background: color-mix(in srgb, var(--wk-soft) 65%, var(--wk-paper)); }
input[type=checkbox] { width: 15px; height: 15px; margin: 0; cursor: pointer; vertical-align: middle; }
input[type=checkbox]:disabled { cursor: default; }
.choose { width: 40px; text-align: center; padding: 0 0 0 8px; }
.source { width: clamp(115px, 13vw, 175px); }
.time { width: clamp(105px, 10vw, 130px); }
.turns, .view { width: clamp(55px, 6vw, 80px); text-align: center; }
.view { padding-right: 14px; }
.subject { overflow: hidden; }
.subject button { width: 100%; text-align: left; display: block; padding: 10px 0; }
.subject strong, td.subject small { display: block; text-overflow: ellipsis; overflow: hidden; white-space: nowrap; }
.subject strong { color: var(--wk-ink); font-size: 14px; font-weight: 550; }
.subject button:hover strong { text-decoration: underline; text-underline-offset: 3px; }
td.subject small { margin-top: 4px; font-size: 12px; }
th.subject small { margin-left: 8px; font-size: 11px; font-weight: 400; }
.empty { text-align: center; color: var(--wk-muted); padding: 40px 12px; }
.empty p { margin-top: 10px; }
.link { font-size: 13px; color: var(--wk-ink); min-height: 32px; padding: 0 6px; white-space: nowrap; }
footer { border-top: 1px solid var(--wk-line); gap: 12px; }
.paging { margin-right: auto; }
.paging button { justify-content: center; width: 30px; height: 30px; }
.selection { color: var(--wk-ink); font-size: 13px; gap: 4px; }
footer select { height: 34px; border: 1px solid var(--wk-line); padding: 0 9px; border-radius: 7px; font-size: 13px; }
.selection strong { font-weight: 500; }
.excess { color: var(--danger); }
@media (max-width: 1030px) {
  .picker { grid-template-columns: minmax(0, 1fr); grid-template-rows: auto minmax(0, 1fr); gap: 10px; }
  .directory { padding: 5px; display: flex; gap: 4px; }
  .directory h2 { display: none; }
  .directory button { width: auto; white-space: nowrap; min-height: 32px; }
}
@media (max-width: 820px) {
  .filters, footer { padding: 9px 12px; gap: 8px; }
  footer small { order: 1; flex-basis: 100%; text-align: right; }
  .query { flex-basis: 190px; }
}
@media (max-width: 680px) {
  .query { margin-left: 0; flex: 1 0 70%; }
  .date-range { width: 100%; }
  .date-range input { flex: 1; }
  .date-range span, th.source, th.time, th.turns, th.view { display: none; }
  tr { display: grid; align-items: center; grid-template-columns: 30px minmax(0, 1fr) auto auto 50px; }
  thead { position: sticky; top: 0; z-index: 1; }
  th, td { height: auto; border: 0; padding: 4px; }
  th { position: static; background: none; }
  thead tr { background: var(--wk-soft); min-height: 36px; }
  tbody tr { padding: 6px 0; border-bottom: 1px solid var(--wk-line); }
  .choose, .source, .time, .turns, .view { width: auto; text-align: start; padding: 4px; }
  .choose { grid-row: 1 / 3; text-align: center; }
  .subject { grid-column: 2 / -1; }
  td.subject { grid-column-end: 5; }
  .subject button { padding: 0; }
  .view { grid-row: 1 / 3; grid-column: 5; }
  .turns::after { content: ' 轮'; }
  .paging { flex-basis: 100%; justify-content: center; }
  .selection { margin-right: auto; }
}
</style>
