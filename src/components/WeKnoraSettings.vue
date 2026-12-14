<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { loadWeKnoraBases, loadWeKnoraSettings, saveWeKnoraSettings, type WeKnoraBase } from '../weknora';

const baseUrl = ref('');
const apiKey = ref('');
const knowledgeBaseId = ref('');
const hasApiKey = ref(false);
const bases = ref<WeKnoraBase[]>([]);
const checkedUrl = ref('');
const busy = ref(false);
const error = ref('');
const status = ref('');

onMounted(async () => {
  try {
    const saved = await loadWeKnoraSettings();
    baseUrl.value = saved.baseUrl;
    knowledgeBaseId.value = saved.knowledgeBaseId;
    hasApiKey.value = saved.hasApiKey;
  } catch (cause) {
    error.value = String(cause);
  }
});

// 只有最近一次验证过的地址和密钥可选择知识库。
function invalidate() {
  bases.value = [];
  checkedUrl.value = '';
  status.value = '';
}

async function checkConnection() {
  busy.value = true;
  error.value = '';
  invalidate();
  try {
    bases.value = await loadWeKnoraBases(baseUrl.value, apiKey.value);
    checkedUrl.value = baseUrl.value;
    if (!bases.value.some(base => base.id === knowledgeBaseId.value)) {
      knowledgeBaseId.value = bases.value[0]?.id ?? '';
    }
    status.value = bases.value.length ? '连接成功，请选择要写入的文档知识库' : '已连接，当前密钥下没有可见的文档知识库';
  } catch (cause) {
    error.value = String(cause);
  } finally {
    busy.value = false;
  }
}

async function save() {
  busy.value = true;
  error.value = '';
  status.value = '';
  try {
    const saved = await saveWeKnoraSettings(baseUrl.value, apiKey.value, knowledgeBaseId.value);
    baseUrl.value = saved.baseUrl;
    knowledgeBaseId.value = saved.knowledgeBaseId;
    hasApiKey.value = saved.hasApiKey;
    apiKey.value = '';
    checkedUrl.value = '';
    status.value = 'WeKnora 配置已保存';
  } catch (cause) {
    error.value = String(cause);
  } finally {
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
        :placeholder="hasApiKey ? '已保存。测试同一地址时可以留空' : '请输入具有目标知识库写入权限的密钥'"
        :disabled="busy" @input="invalidate"></label>
      <label v-if="bases.length">目标文档知识库
        <select v-model="knowledgeBaseId" required :disabled="busy">
          <option v-for="base in bases" :key="base.id" :value="base.id">{{ base.name }}</option>
        </select>
      </label>
      <div class="weknora-actions">
        <button type="button" class="button" :disabled="busy || !baseUrl" @click="checkConnection">测试连接并读取知识库</button>
        <button type="submit" class="button primary" :disabled="busy || checkedUrl !== baseUrl || !knowledgeBaseId || !bases.length">保存配置</button>
      </div>
    </form>
    <p v-if="error" class="inline-error" role="alert">{{ error }}</p>
    <p v-if="status" role="status">{{ status }}</p>
  </section>
</template>

<style scoped>
.weknora-settings { max-width: 700px; }
.weknora-settings form, .weknora-settings label { display: grid; gap: 10px; }
.weknora-settings form { gap: 16px; }
.weknora-settings input, .weknora-settings select { width: 100%; }
.weknora-actions { display: flex; flex-wrap: wrap; gap: 8px; }
</style>
