<script setup lang="ts">
// 发微信（J2-5，照旧版 `wechat_send_dialog.py`）：填联系人 → 「预览会话」（只搜索并读标题，不发）
// → 标题对得上再「发送」。内容走剪贴板粘贴，中文和表情不会乱。
// 后端 `wechat_send_enabled=0` 时整体关掉，这里只显示一句说明。
import { ref } from "vue";
import { wechatPreview, wechatSend } from "../api";
import ConfirmDialog from "./ConfirmDialog.vue";
import SoftButton from "./SoftButton.vue";

const name = ref("");
const text = ref("");
const busy = ref(false);
const message = ref("");
/** 预览读到的会话标题；发送时原样带回，后端再核一次（防发错人） */
const previewed = ref("");
const confirming = ref(false);

async function doPreview() {
  if (busy.value) return;
  previewed.value = "";
  busy.value = true;
  message.value = "正在搜索并打开会话（不发送）…";
  try {
    const result = await wechatPreview(name.value.trim());
    if (result.disabled) {
      message.value = result.error || "发微信已在设置里关闭";
      return;
    }
    if (result.ok) {
      previewed.value = result.title || "";
      message.value = result.detail || `已打开「${result.title}」，核对无误就可以发送`;
    } else {
      message.value = result.error || result.detail || "预览没成功";
    }
  } catch (err) {
    message.value = `预览失败：${String(err)}`;
  } finally {
    busy.value = false;
  }
}

function askSend() {
  if (!previewed.value || !text.value.trim()) return;
  confirming.value = true;
}

async function doSend() {
  if (busy.value) return;
  busy.value = true;
  message.value = "正在发送…";
  try {
    const result = await wechatSend(name.value.trim(), text.value, previewed.value);
    if (result.disabled) {
      message.value = result.error || "发微信已在设置里关闭";
      return;
    }
    message.value = result.error || result.detail || (result.ok ? "已发送" : "没发出去");
    if (result.ok) {
      // 发完重新核对：同一会话还可以接着发，但每次都要求重新预览
      previewed.value = "";
    }
  } catch (err) {
    message.value = `发送失败：${String(err)}`;
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <div class="wx-send">
    <strong>发微信消息</strong>
    <p class="hint">
      ① 填微信里显示的名字（联系人 / 群名）②「预览会话」只会搜索并读会话标题，<b>不发消息</b>
      ③ 标题对得上再「发送」。内容通过剪贴板粘贴，中文和表情都不会乱。
    </p>
    <label class="row">
      <span>发给</span>
      <input v-model="name" type="text" placeholder="联系人 / 群名" :disabled="busy" />
    </label>
    <label class="row">
      <span>内容</span>
      <textarea v-model="text" rows="4" placeholder="要发的内容…" :disabled="busy" />
    </label>
    <div class="actions">
      <SoftButton :disabled="busy || !name.trim()" @click="doPreview">
        {{ previewed ? "重新预览" : "预览会话" }}
      </SoftButton>
      <SoftButton
        variant="primary"
        :disabled="busy || !previewed || !text.trim()"
        @click="askSend"
      >
        发送
      </SoftButton>
    </div>
    <span v-if="previewed" class="title-ok">当前打开：{{ previewed }}</span>
    <span role="status">{{ message }}</span>

    <ConfirmDialog
      v-model:open="confirming"
      :danger="false"
      :title="`发给「${previewed}」？`"
      :message="`这条消息会真的发出去：${text.trim().slice(0, 60)}${text.trim().length > 60 ? '…' : ''}`"
      confirm-text="确认发送"
      @confirm="doSend"
    />
  </div>
</template>

<style scoped>
.wx-send {
  display: grid;
  gap: 8px;
  justify-items: start;
  max-width: 520px;
}
.hint {
  margin: 0;
  font-size: 12px;
  line-height: 1.7;
  color: var(--muted);
}
.row {
  display: grid;
  grid-template-columns: 52px 1fr;
  gap: 8px;
  align-items: start;
  width: 100%;
  font-size: 12.5px;
  color: var(--muted);
}
.row input,
.row textarea {
  width: 100%;
  box-sizing: border-box;
  font: inherit;
  color: var(--text);
}
.row textarea {
  resize: vertical;
  min-height: 72px;
}
.actions {
  display: flex;
  gap: 8px;
}
.title-ok {
  font-size: 12.5px;
  color: var(--text);
}
</style>
