<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { aiProfileSave, aiProfiles, settingsAll, settingsSave } from "../api";

type Status = { running: boolean; base_url: string; model: string | null };
const emit = defineEmits<{ activated: [id: number] }>();
const form = reactive({ engine: "llamacpp", model: "", bin_dir: "", port: 8080, context: 8192, gpu_layers: 0 });
const stopped: Status = { running: false, base_url: "", model: null };
const state = ref<Status>(stopped);
const busy = ref(false);
const note = ref("");
const summary = computed(() => state.value.model ? `已就绪 · ${state.value.model}` :
  state.value.running ? "正在加载模型…" : "已停止");
let timer: ReturnType<typeof setTimeout>;
let mounted = true;
let revision = 0;

async function refresh() {
  clearTimeout(timer);
  const request = ++revision;
  try {
    const result = await invoke<Status>("plugin:local-model|status");
    if (!mounted || request !== revision) return;
    state.value = result;
    if (result.running) timer = setTimeout(refresh, 2000);
  } catch (err) {
    if (!mounted || request !== revision) return;
    state.value = stopped;
    note.value = String(err);
  }
}

onMounted(async () => {
  busy.value = true;
  try {
    const { values } = await settingsAll();
    form.engine = values.llm_runtime === "sglang" ? "sglang" : "llamacpp";
    form.model = values.llm_model_path || "";
    form.bin_dir = values.llm_bin_dir || "";
    form.port = Number(values.llm_port || 8080);
    form.context = Number(values.llm_ctx || 8192);
    form.gpu_layers = Number(values.llm_gpu_layers || 0);
    if (mounted) await refresh();
  } catch (err) { note.value = String(err); }
  finally { busy.value = false; }
});
onBeforeUnmount(() => { mounted = false; clearTimeout(timer); });

async function browse(field: "model" | "bin_dir") {
  try {
    const directory = field === "bin_dir" || form.engine === "sglang";
    const choice = await open({ multiple: false, directory,
      filters: directory ? undefined : [{ name: "GGUF 模型", extensions: ["gguf"] }] });
    if (typeof choice === "string") form[field] = choice;
  } catch (err) { note.value = String(err); }
}

async function act(action: "start" | "stop" | "activate") {
  if (busy.value) return;
  busy.value = true;
  note.value = "";
  ++revision;
  clearTimeout(timer);
  try {
    if (action === "start") {
      await settingsSave({
        llm_runtime: form.engine, llm_model_path: form.model.trim(), llm_bin_dir: form.bin_dir.trim(),
        llm_port: String(form.port), llm_ctx: String(form.context), llm_gpu_layers: String(form.gpu_layers),
      });
      await invoke("plugin:local-model|start", { config: { ...form, model: form.model.trim(), bin_dir: form.bin_dir.trim() } });
    } else if (action === "stop") {
      await invoke("plugin:local-model|stop");
    } else {
      const { base_url, model } = await invoke<Status>("plugin:local-model|status");
      if (!model) throw new Error("模型尚未就绪");
      const name = "本地模型";
      const found = (await aiProfiles()).find(p => p.name === name && p.base_url === base_url && p.model === model);
      const id = found?.id ?? await aiProfileSave(0, name, base_url, model);
      await settingsSave({ ai_profile: String(id) });
      emit("activated", id);
      window.dispatchEvent(new Event("danlume-ai-profile-changed"));
      note.value = "AI 助手已切换到本地模型";
    }
  } catch (err) { note.value = String(err); }
  finally { if (mounted) await refresh(); busy.value = false; }
}
</script>

<template>
  <details class="local-model">
    <summary>本地模型运行时</summary>
    <form @submit.prevent="act('start')">
      <fieldset :disabled="busy || state.running">
        <label>运行时
          <select v-model="form.engine"><option value="llamacpp">llama.cpp</option><option value="sglang">SGLang</option></select>
        </label>
        <label>{{ form.engine === "sglang" ? "模型目录" : "GGUF 模型文件" }}
          <span><input v-model="form.model" required><button type="button" @click="browse('model')">浏览</button></span>
        </label>
        <label>{{ form.engine === "sglang" ? "安装了 SGLang 的 Python 目录" : "llama-server 所在目录" }}
          <span><input v-model="form.bin_dir" placeholder="留空时查找 PATH"><button type="button" @click="browse('bin_dir')">浏览</button></span>
        </label>
        <div class="numbers">
          <label>端口<input v-model.number="form.port" type="number" min="1" max="65535" required></label>
          <label>上下文长度<input v-model.number="form.context" type="number" min="1" required></label>
          <label v-if="form.engine === 'llamacpp'">GPU 层数<input v-model.number="form.gpu_layers" type="number" min="0" max="65535" required></label>
        </div>
        <button type="submit">保存并启动</button>
      </fieldset>
    </form>
    <p role="status">{{ summary }} {{ state.base_url }}</p>
    <button v-if="state.running" type="button" :disabled="busy" @click="act('stop')">停止模型</button>
    <button v-if="state.model" type="button" :disabled="busy" @click="act('activate')">在 AI 助手中使用</button>
    <p v-if="note" role="status">{{ note }}</p>
  </details>
</template>

<style scoped>
.local-model { margin: 12px 0; }
summary { cursor: pointer; font-weight: 600; }
fieldset { display: grid; gap: 8px; margin: 10px 0 0; padding: 0; border: 0; }
label { display: grid; gap: 4px; font-size: 13px; }
label span, .numbers { display: flex; gap: 8px; }
label span input, .numbers label { flex: 1; min-width: 0; }
.numbers { flex-wrap: wrap; }
input, select { width: 100%; min-width: 0; box-sizing: border-box; }
button { width: fit-content; cursor: pointer; }
button + button { margin-left: 8px; }
p { overflow-wrap: anywhere; }
</style>
