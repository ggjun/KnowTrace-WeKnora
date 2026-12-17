<script setup lang="ts">
import { computed, ref } from 'vue';
import { LoaderCircle, Sparkles, X } from 'lucide-vue-next';
import { cancelModelTask, improveGenerationPrompt, loadGenerationPrompt, saveGenerationPrompt } from '../weknora';

defineProps<{ modelReady: boolean }>();
const dialog = ref<HTMLDialogElement>();
const template = ref('');
const initialTemplate = ref('');
const defaultTemplate = ref('');
const idea = ref('');
const suggestion = ref('');
const error = ref('');
const active = ref<'load' | 'optimize' | 'save'>();
const valid = computed(() => {
  const length = Array.from(template.value.trim()).length;
  return length > 0 && length <= 16_000;
});

async function open() {
  if (active.value || dialog.value?.open) return;
  template.value = '';
  initialTemplate.value = '';
  defaultTemplate.value = '';
  idea.value = '';
  suggestion.value = '';
  error.value = '';
  active.value = 'load';
  dialog.value?.showModal();
  try {
    const result = await loadGenerationPrompt();
    initialTemplate.value = result.template;
    template.value = result.template;
    defaultTemplate.value = result.defaultTemplate;
  } catch (cause) {
    error.value = String(cause);
  } finally {
    active.value = undefined;
  }
}

async function optimize() {
  if (active.value || !valid.value || !idea.value.trim()) return;
  active.value = 'optimize';
  error.value = '';
  try {
    suggestion.value = await improveGenerationPrompt(template.value, idea.value);
  } catch (cause) {
    error.value = String(cause);
  } finally {
    active.value = undefined;
  }
}

function applySuggestion() {
  template.value = suggestion.value;
  suggestion.value = '';
}

async function save() {
  if (active.value || !valid.value) return;
  active.value = 'save';
  error.value = '';
  try {
    await saveGenerationPrompt(template.value);
    dialog.value?.close();
  } catch (cause) {
    error.value = String(cause);
  } finally {
    active.value = undefined;
  }
}

defineExpose({ open });
</script>

<template>
  <dialog ref="dialog" class="wk-dialog prompt-dialog" aria-labelledby="generation-prompt-heading"
    @cancel="active && $event.preventDefault()">
    <header>
      <div>
        <h2 id="generation-prompt-heading">知识生成提示词模板</h2>
        <p>保存后，模型会按此模板整理此后所选的会话。</p>
      </div>
      <button type="button" class="close" aria-label="关闭提示词模板" :disabled="!!active" @click="dialog?.close()">
        <X :size="18" />
      </button>
    </header>
    <div class="editor">
      <p v-if="error" class="wk-alert" role="alert">{{ error }}</p>
      <p v-if="active === 'load'" class="state" role="status">正在读取模板…</p>
      <template v-else-if="defaultTemplate">
        <div class="editor-label">
          <label for="generation-template">模板正文</label>
          <button type="button" class="wk-button" :disabled="!!active || template === defaultTemplate"
            @click="template = defaultTemplate; suggestion = ''">载入预设</button>
        </div>
        <textarea id="generation-template" v-model="template" rows="10" :readonly="!!active" spellcheck="false" />
        <div class="optimizer">
          <label for="generation-idea">想让模型怎么调整？</label>
          <textarea id="generation-idea" v-model="idea" rows="2" maxlength="4000" :readonly="!!active"
            placeholder="例如，故障排查章节增加诊断顺序和回退步骤。" />
          <div class="optimizer-actions">
            <p v-if="!modelReady" class="state">配置聊天模型后可使用此功能。</p>
            <p v-else class="state">优化时只发送当前模板和修改想法。</p>
            <button v-if="active === 'optimize'" type="button" class="wk-button"
              @click="cancelModelTask().catch(cause => error = String(cause))">停止</button>
            <button type="button" class="wk-button optimize" :disabled="!!active || !modelReady || !valid || !idea.trim()" @click="optimize">
              <LoaderCircle v-if="active === 'optimize'" :size="15" class="spinner" /><Sparkles v-else :size="15" />
              {{ active === 'optimize' ? '正在优化…' : '用模型优化' }}
            </button>
          </div>
        </div>
        <div v-if="suggestion" class="suggestion">
          <div class="editor-label">
            <label for="generation-suggestion">优化建议稿</label>
            <button type="button" class="wk-button" :disabled="!!active || !suggestion.trim()" @click="applySuggestion">采用建议稿</button>
          </div>
          <textarea id="generation-suggestion" v-model="suggestion" rows="7" :readonly="!!active" spellcheck="false" />
        </div>
      </template>
    </div>
    <footer>
      <span v-if="defaultTemplate && !valid" class="state">模板须为 1 至 16,000 个字符。</span>
      <button type="button" class="wk-button" :disabled="!!active" @click="dialog?.close()">取消</button>
      <button type="button" class="wk-button primary" :disabled="!!active || !valid || template.trim() === initialTemplate" @click="save">
        {{ active === 'save' ? '正在保存…' : '保存模板' }}
      </button>
    </footer>
  </dialog>
</template>

<style scoped>
.prompt-dialog[open] { display: grid; grid-template-rows: auto minmax(0, 1fr) auto; overflow: hidden; }
.prompt-dialog header { align-items: flex-start; }
.prompt-dialog header p { margin-top: 5px; color: var(--wk-muted); font-size: 13px; }
.editor { min-height: 0; display: grid; align-content: start; gap: 9px; padding: 16px 20px; overflow: auto; }
.editor-label, .optimizer-actions { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 8px; }
label { font-size: 13px; font-weight: 600; }
textarea { width: 100%; min-height: 60px; padding: 10px 12px; border: 1px solid var(--wk-line); border-radius: 8px;
  color: var(--wk-ink); background: var(--wk-paper); font: inherit; font-size: 13px; line-height: 1.65; resize: vertical; }
textarea:focus-visible { outline: 2px solid var(--wk-navy); outline-offset: 1px; }
.optimizer, .suggestion { display: grid; gap: 8px; margin-top: 4px; padding: 12px; border: 1px solid var(--wk-line);
  border-radius: 9px; background: var(--wk-soft); }
.state { color: var(--wk-muted); font-size: 12px; }
.optimizer-actions .state, footer .state { margin-right: auto; }
.spinner { animation: rotate 1s linear infinite; }
@keyframes rotate { to { transform: rotate(360deg); } }
@media (prefers-reduced-motion: reduce) { .spinner { animation: none; } }
</style>
