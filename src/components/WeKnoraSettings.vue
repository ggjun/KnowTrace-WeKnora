<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import { ArrowUpRight, ShieldCheck, X } from 'lucide-vue-next';
import {
  loadWeKnoraBases, loadWeKnoraSettings, saveWeKnoraSettings, inspectScope, applyScope, discardScope, manageKeys,
  type KeyScope, type WeKnoraBase,
} from '../weknora';

const emit = defineEmits<{ saved: [] }>();
const baseUrl = ref('');
const savedUrl = ref('');
const apiKey = ref('');
const knowledgeBaseId = ref('');
const hasApiKey = ref(false);
const bases = ref<WeKnoraBase[]>([]);
const verified = ref(false);
const busy = ref(false);
const error = ref('');
const status = ref('');
const savedKey = computed(() => hasApiKey.value && baseUrl.value === savedUrl.value && !apiKey.value.trim());
const dialog = ref<HTMLDialogElement>();
const email = ref('');
const password = ref('');
const scope = ref<KeyScope>();
const chosen = ref<string[]>([]);
const reviewing = ref(false);
const issue = ref('');
const added = computed(() => chosen.value.filter(id => !scope.value?.selected.includes(id)));
const removed = computed(() => scope.value?.selected.filter(id => !chosen.value.includes(id)) ?? []);
const changed = computed(() => added.value.length + removed.value.length);
const capability: Record<string, string> = { ingest: '入库', retrieve: '检索' };
const hidden = computed(() => scope.value?.selected.filter(id => !scope.value?.bases.some(b => b.id === id)) ?? []);

function label(id: string) {
  const bases = scope.value?.bases ?? [];
  const name = bases.find(b => b.id === id)?.name;
  if (!name) return id;
  return bases.filter(b => b.name === name).length > 1 ? name + ' · ' + id : name;
}

onMounted(async () => {
  try {
    const saved = await loadWeKnoraSettings();
    savedUrl.value = baseUrl.value = saved.baseUrl;
    knowledgeBaseId.value = saved.knowledgeBaseId;
    hasApiKey.value = saved.hasApiKey;
    if (saved.hasApiKey) await checkConnection();
  } catch (cause) { error.value = String(cause); }
});

function invalidate() {
  bases.value = [];
  verified.value = false;
  status.value = error.value = '';
}

async function checkConnection() {
  busy.value = true;
  invalidate();
  try {
    bases.value = await loadWeKnoraBases(baseUrl.value, apiKey.value);
    verified.value = true;
    if (!bases.value.some(base => base.id === knowledgeBaseId.value)) knowledgeBaseId.value = '';
    status.value = bases.value.length ? '连接成功，可访问 ' + bases.value.length + ' 个文档库' : '连接成功，当前密钥没有可访问的文档库';
  } catch (cause) {
    error.value = String(cause);
  } finally {
    busy.value = false;
  }
}

async function save() {
  if (busy.value || !verified.value) return;
  busy.value = true;
  error.value = status.value = '';
  try {
    const saved = await saveWeKnoraSettings(baseUrl.value, apiKey.value, knowledgeBaseId.value);
    savedUrl.value = baseUrl.value = saved.baseUrl;
    knowledgeBaseId.value = saved.knowledgeBaseId;
    hasApiKey.value = saved.hasApiKey;
    apiKey.value = '';
    status.value = '配置已保存，' + (knowledgeBaseId.value ? '推送时仍可改选目标库' : '每次推送时手动选库');
    emit('saved');
  } catch (cause) {
    error.value = String(cause);
  } finally {
    busy.value = false;
  }
}

async function openKeys() {
  try { await manageKeys(); } catch (cause) { error.value = String(cause); }
}

function reset() {
  if (scope.value) void discardScope(scope.value.ticket).catch(() => {});
  scope.value = undefined;
  password.value = email.value = issue.value = '';
  reviewing.value = false;
  chosen.value = [];
}
onBeforeUnmount(reset);

// 空间所有者凭据仅用于本次登录。读取后立即清空密码，由本机后端管理短期授权。
async function authorize() {
  if (busy.value) return;
  busy.value = true;
  issue.value = '';
  try {
    if (!scope.value) {
      const result = await inspectScope(savedUrl.value, email.value, password.value);
      scope.value = result;
      chosen.value = [...result.selected];
    } else if (!reviewing.value) {
      reviewing.value = true;
    } else {
      const current = scope.value;
      await applyScope(current.ticket, [...chosen.value]);
      scope.value = undefined;
      dialog.value?.close();
      await checkConnection();
      if (!error.value) status.value = '授权已更新，可访问 ' + bases.value.length + ' 个文档库';
      else error.value = '授权已提交，重新读取失败。' + error.value;
      emit('saved');
    }
  } catch (cause) {
    if (reviewing.value) reset();
    issue.value = String(cause);
  } finally {
    password.value = '';
    busy.value = false;
  }
}
</script>

<template>
  <section class="settings-main-panel weknora-settings" aria-label="WeKnora 连接">
    <h2>WeKnora 连接</h2>
    <form @submit.prevent="save">
      <label>服务地址<input v-model="baseUrl" type="url" required :disabled="busy" @input="invalidate"></label>
      <label>API Key<input v-model="apiKey" type="password" autocomplete="off"
        :placeholder="hasApiKey && baseUrl === savedUrl ? '已加密保存，留空沿用当前密钥' : '请输入具有检索和入库权限的密钥'"
        :disabled="busy" @input="invalidate"></label>
      <label v-if="verified">推送目标
        <select v-model="knowledgeBaseId" :disabled="busy">
          <option value="">每次手动选择</option>
          <option v-for="base in bases" :key="base.id" :value="base.id">{{ base.name }}</option>
        </select>
      </label>
      <div class="weknora-actions">
        <button type="button" class="button" :disabled="busy || !baseUrl" @click="checkConnection">测试连接并读取知识库</button>
        <button type="submit" class="button primary" :disabled="busy || !verified">保存配置</button>
      </div>
    </form>
    <p v-if="error" class="inline-error" role="alert">{{ error }}</p>
    <p v-if="status" class="success" role="status">{{ status }}</p>
    <div class="access-card">
      <h3><ShieldCheck :size="18" />知识库授权</h3>
      <div v-if="bases.length" class="libraries"><span v-for="base in bases" :key="base.id" :title="base.id">{{ base.name }}</span></div>
      <p>空间所有者可调整已保存密钥的访问范围。授权会影响所有使用此密钥的应用，推送时仍需确认目标。</p>
      <p v-if="!savedKey">请先测试并保存连接，再配置授权。</p>
      <div class="weknora-actions">
        <button class="button" :disabled="busy || !savedKey" @click="dialog?.showModal()">配置授权</button>
        <button v-if="baseUrl === 'http://127.0.0.1:18081'" class="button" @click="openKeys">创建或复制密钥<ArrowUpRight :size="14" /></button>
      </div>
      <p>密钥由 WeKnora 生成。进入「设置 → 集成 → API 接入」，在密钥列表中查看或复制。</p>
    </div>

    <dialog ref="dialog" class="wk-dialog" aria-label="配置知识库授权" @close="reset" @cancel="busy && $event.preventDefault()">
      <header><h2>{{ reviewing ? '确认授权变更' : '配置知识库授权' }}</h2>
        <button class="close" :disabled="busy" aria-label="关闭授权" @click="dialog?.close()"><X :size="17" /></button>
      </header>
      <form id="scope-form" @submit.prevent="authorize">
        <template v-if="!scope">
          <p>请核对登录地址 <strong>{{ savedUrl }}</strong>。使用该空间所有者账号验证身份。密码不会保存，本次授权会话 5 分钟内有效。</p>
          <label>所有者邮箱<input v-model="email" required type="email" autocomplete="off" :disabled="busy"></label>
          <label>密码<input v-model="password" required type="password" autocomplete="off" :disabled="busy"></label>
        </template>
        <template v-else>
          <div class="summary">
            <strong>{{ scope.workspace }} · {{ scope.name }}</strong>
            <p>保留现有能力 {{ scope.capabilities.map(c => capability[c] || c).join('、') }} 和有效期。</p>
          </div>
          <template v-if="!reviewing">
            <label v-for="base in scope.bases" :key="base.id" class="choice">
              <input v-model="chosen" type="checkbox" :value="base.id">{{ label(base.id) }}
            </label>
            <p v-if="hidden.length">另有 {{ hidden.length }} 个非文档库或不可见的授权项，默认保留。需要移除时请在 WeKnora 管理。</p>
            <p v-if="!scope.bases.length">此空间没有可授权的文档库，请先在 WeKnora 创建。</p>
          </template>
          <template v-else>
            <p v-if="added.length" class="success">新增授权 · {{ added.map(label).join('、') }}</p>
            <p v-if="removed.length" class="inline-error">移除授权 · {{ removed.map(label).join('、') }}</p>
            <p>确认后立即更新 WeKnora。移除授权可能导致历史文档无法查询，已入库文档仍会保留。</p>
          </template>
        </template>
        <p v-if="issue" class="inline-error" role="alert">{{ issue }}</p>
      </form>
      <footer>
        <button class="wk-button" :disabled="busy" @click="reviewing ? reviewing = false : dialog?.close()">{{ reviewing ? '返回修改' : '取消' }}</button>
        <button class="wk-button primary" type="submit" form="scope-form"
          :disabled="busy || (!!scope && (!changed || chosen.length <= hidden.length))">
          {{ busy ? '处理中…' : !scope ? '验证并读取' : reviewing ? '确认更新授权' : '核对变更' }}
        </button>
      </footer>
    </dialog>
  </section>
</template>

<style scoped>
.weknora-settings { max-width: 710px; display: grid; gap: 14px; align-content: start; }
.weknora-settings form, .weknora-settings label, .access-card { display: grid; gap: 9px; }
.weknora-settings form { gap: 15px; }
.weknora-settings input:not([type=checkbox]), .weknora-settings select { width: 100%; min-height: 35px; border: 1px solid var(--wk-line); border-radius: 7px; padding: 7px 10px; color: var(--wk-ink); background: var(--wk-paper); }
.weknora-actions, .libraries, h3, .weknora-settings .choice { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
.access-card { background: var(--wk-blue); padding: 16px; border: 1px solid var(--wk-line); border-radius: 11px; gap: 12px; }
.libraries span { padding: 4px 9px; background: var(--wk-paper); border-radius: 6px; font-size: 12px; overflow-wrap: anywhere; }
.weknora-settings p { line-height: 1.65; font-size: 13px; overflow-wrap: anywhere; }
.access-card p { color: var(--wk-muted); }
.weknora-settings .success { color: var(--wk-green); }
.weknora-settings .inline-error { color: var(--danger); }
.weknora-settings dialog { width: min(480px, 90vw); }
dialog form { padding: 20px; }
.choice { padding: 10px 12px; cursor: pointer; border: 1px solid var(--wk-line); border-radius: 7px; overflow-wrap: anywhere; }
.choice:has(:checked) { background: var(--wk-blue); }
.choice input { width: 16px; height: 16px; margin: 0; accent-color: var(--wk-navy); }
.summary { line-height: 1.7; overflow-wrap: anywhere; }
</style>
