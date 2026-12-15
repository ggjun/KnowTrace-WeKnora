<script setup lang="ts">
import { ref } from 'vue';
import { ArrowUpRight, Settings2, X } from 'lucide-vue-next';
import brandMark from '../../src-tauri/icons/128x128.png';
import { openKnowledgeBase, type PublishTab } from '../weknora';

defineProps<{ active: PublishTab | 'home'; modelReady: boolean; weknoraReady: boolean }>();
defineEmits<{ home: []; publish: [tab: PublishTab]; settings: [tab: 'models' | 'weknora'] }>();
const tabs = [
  { key: 'select', label: '选择对话' },
  { key: 'preview', label: '生成与预览' },
  { key: 'history', label: '处理记录' },
] as const;
const error = ref('');

async function openLibrary() {
  error.value = '';
  try {
    await openKnowledgeBase();
  } catch (cause) {
    error.value = '无法打开本机 WeKnora，' + String(cause);
  }
}
</script>

<template>
  <header class="workspace-tabs">
    <div class="product"><img :src="brandMark" alt="" width="29" height="29"><strong>知迹</strong><span>KnowTrace</span></div>
    <nav aria-label="主导航">
      <button :aria-current="active === 'home' ? 'page' : undefined" @click="$emit('home')">主页</button>
      <button v-for="tab in tabs" :key="tab.key" :aria-current="active === tab.key ? 'page' : undefined"
        @click="$emit('publish', tab.key)">{{ tab.label }}</button>
      <button title="在浏览器打开本机 WeKnora" @click="openLibrary">知识库<ArrowUpRight :size="14" /></button>
    </nav>
    <div class="connections">
      <button :class="{ ready: modelReady }" @click="$emit('settings', 'models')">模型 · {{ modelReady ? '已配置' : '待配置' }}</button>
      <button :class="{ ready: weknoraReady }" @click="$emit('settings', 'weknora')">WeKnora · {{ weknoraReady ? '已配置' : '待配置' }}</button>
    </div>
    <button class="configure" aria-label="设置与连接" @click="$emit('settings', 'weknora')"><Settings2 :size="16" /><span>设置与连接</span></button>
    <div v-if="error" class="open-error" role="alert">{{ error }}<button aria-label="关闭提示" @click="error = ''"><X :size="16" /></button></div>
  </header>
</template>

<style scoped>
.workspace-tabs, nav, button, .product, .connections { display: flex; align-items: center; }
.workspace-tabs {
  flex: none; gap: clamp(12px, 2vw, 40px); min-height: 61px; padding: 9px clamp(16px, 2vw, 36px);
  color: var(--wk-ink); background: var(--wk-paper); border-bottom: 1px solid var(--wk-line);
}
.product { gap: 8px; white-space: nowrap; font-size: 17px; }
.product span { font-size: 12px; color: var(--wk-muted); letter-spacing: .25px; }
nav { gap: 4px; }
button {
  gap: 5px; padding: 0 13px; min-height: 36px; border: none; border-radius: 7px; white-space: nowrap;
  color: var(--wk-muted); background: transparent; font-weight: 500; font-size: 14px;
}
button:hover { background: var(--wk-soft); color: var(--wk-ink); }
button[aria-current] { background: var(--wk-soft); color: var(--wk-ink); font-weight: 650; }
.connections { margin-left: auto; }
.connections button { font-size: 12px; padding: 0 8px; }
.connections button::before { content: ''; width: 6px; height: 6px; border-radius: 50%; background: #b68039; }
.connections .ready::before { background: var(--wk-green); }
.configure { font-size: 13px; color: var(--wk-ink); background: var(--wk-blue); gap: 7px; }
.open-error { position: fixed; top: 62px; right: 18px; z-index: 25; padding: 4px 12px; display: flex; align-items: center; color: var(--danger); background: var(--wk-paper); box-shadow: 0 3px 10px #101c321c; }
@media (max-width: 1090px) {
  .connections { display: none; }
  .configure { margin-left: auto; }
}
@media (max-width: 875px) {
  .product span, .configure span { display: none; }
  button { padding-inline: 10px; }
}
@media (max-width: 700px) {
  .workspace-tabs { flex-wrap: wrap; gap: 6px; padding: 6px 12px; }
  nav { order: 3; width: 100%; overflow-x: auto; }
  button { padding-inline: 7px; font-size: 13px; }
  .configure span { display: inline; }
}
</style>
