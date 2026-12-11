<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "../api";
import SoftButton from "./SoftButton.vue";

const props = defineProps<{ user: string }>();
const client = ref("");
const linked = ref(false);
const busy = ref(false);
const message = ref("");
const code = ref("");
let flow = "";
let timer: number | undefined;
let mounted = true;

interface Response {
  id?: string; user?: string; code?: string; wait?: number; done?: boolean; linked?: boolean;
}
const invokeAuth = (action: string, value = "") =>
  invoke<Response>("outlook_imap_auth", { action, value });

function cancel() {
  window.clearTimeout(timer);
  if (flow) void invokeAuth("cancel", flow).catch(() => {});
  flow = "";
  code.value = "";
}

function schedule(wait: number) {
  timer = window.setTimeout(async () => {
    const id = flow;
    if (!id) return;
    try {
      const result = await invokeAuth("poll", id);
      if (!mounted || flow !== id) return;
      if (result.done) {
        flow = ""; code.value = ""; linked.value = true;
        message.value = "授权已保存，可在收件箱同步邮件。";
      } else schedule(result.wait || 5);
    } catch (err) {
      if (flow === id) { cancel(); message.value = String(err); }
    }
  }, wait * 1000);
}

async function begin() {
  busy.value = true; message.value = "";
  try {
    const state = await invokeAuth("status");
    if (!state.user || state.user !== props.user.trim().toLowerCase()) {
      throw new Error("请先保存当前收件邮箱和服务器设置");
    }
    const result = await invokeAuth("begin", client.value.trim());
    if (!mounted) {
      if (result.id) await invokeAuth("cancel", result.id);
      return;
    }
    flow = result.id!; code.value = result.code!;
    message.value = "请在微软登录页输入此代码，并使用 " + result.user + " 登录。";
    schedule(result.wait || 5);
  } catch (err) { message.value = String(err); }
  finally { busy.value = false; }
}
async function disconnect() {
  busy.value = true;
  try {
    await invokeAuth("disconnect", props.user.trim().toLowerCase());
    linked.value = false; message.value = "已移除此邮箱在本机的收件授权。";
  } catch (err) { message.value = String(err); }
  finally { busy.value = false; }
}
onMounted(async () => {
  try { const state = await invokeAuth("status"); linked.value = state.linked === true && state.user === props.user.trim().toLowerCase(); }
  catch { /* 浏览器预览没有系统授权服务 */ }
});
onUnmounted(() => { mounted = false; cancel(); });
</script>

<template>
  <div class="outlook-auth">
    <strong>Outlook 收件授权</strong>
    <span v-if="linked">当前邮箱已授权</span>
    <template v-if="!code">
      <label>微软应用客户端 ID
        <input v-model="client" type="text" placeholder="已注册的公共客户端 ID" />
      </label>
      <div>
        <SoftButton :disabled="busy || !client.trim()" @click="begin">{{ linked ? "重新授权" : "开始微软授权" }}</SoftButton>
        <SoftButton v-if="linked" :disabled="busy" @click="disconnect">移除本机授权</SoftButton>
      </div>
    </template>
    <div v-else>
      <strong>{{ code }}</strong>
      <SoftButton @click="openUrl('https://microsoft.com/devicelogin')">打开微软登录页</SoftButton>
      <SoftButton @click="cancel(); message = '已取消授权'">取消</SoftButton>
    </div>
    <span role="status">{{ message }}</span>
  </div>
</template>
<style scoped>
.outlook-auth { display: grid; gap: 8px; justify-items: start; }
.outlook-auth input { width: min(330px, 95%); }
</style>
