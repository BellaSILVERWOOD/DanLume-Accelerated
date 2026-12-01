<script setup lang="ts">
// 周课表（14 节 × 周一~周五）：把每个时段平铺上去，冲突的格子红框。
// 与日历页的按分钟定位不同：这里只排「节次」，高度固定，够看一学期的课表。
import { computed } from "vue";
import type { CourseBlock, CourseLesson } from "../api";

type Entry = { code: string; name: string; teacher: string; block: CourseBlock };

const props = defineProps<{
  lessons: CourseLesson[];
  /** 冲突的课序号（两门课都标红） */
  conflictCodes: string[];
  /** 点了某个块 */
  removable?: boolean;
}>();

const emit = defineEmits<{ (e: "remove", code: string): void }>();

const DAYS = ["一", "二", "三", "四", "五"];
const UNITS = Array.from({ length: 14 }, (_, index) => index + 1);
const ROW = 30;

const entries = computed<Entry[]>(() => {
  const out: Entry[] = [];
  for (const lesson of props.lessons) {
    for (const block of lesson.blocks) {
      if (block.weekday > 5) continue;
      out.push({ code: lesson.code, name: lesson.name || lesson.courseCode, teacher: lesson.teachers.join("、"), block });
    }
  }
  return out;
});

/** 周次写成「1-8,10-16」这种连续段 */
function weekText(weeks: number[]): string {
  if (!weeks.length) return "";
  const sorted = [...weeks].sort((a, b) => a - b);
  const parts: string[] = [];
  let start = sorted[0];
  let prev = sorted[0];
  for (const week of sorted.slice(1)) {
    if (week === prev + 1) {
      prev = week;
      continue;
    }
    parts.push(start === prev ? `${start}` : `${start}-${prev}`);
    start = week;
    prev = week;
  }
  parts.push(start === prev ? `${start}` : `${start}-${prev}`);
  return parts.join(",");
}

function blockStyle(entry: Entry) {
  const top = (entry.block.startUnit - 1) * ROW + 1;
  const height = (entry.block.endUnit - entry.block.startUnit + 1) * ROW - 2;
  return { top: `${top}px`, height: `${height}px` };
}

function title(entry: Entry): string {
  return [
    entry.name,
    entry.code,
    entry.teacher,
    `第${entry.block.startUnit}-${entry.block.endUnit}节`,
    `第 ${weekText(entry.block.weeks)} 周`,
    entry.block.room,
  ]
    .filter(Boolean)
    .join(" · ");
}
</script>

<template>
  <div class="week">
    <div class="head" />
    <div v-for="(day, index) in DAYS" :key="day" class="head" :style="{ gridColumn: String(index + 1), gridRow: '1' }">
      周{{ day }}
    </div>
    <div class="body">
      <div class="rows">
        <div v-for="unit in UNITS" :key="unit" class="row" :style="{ height: ROW + 'px' }">
          <span>{{ unit }}</span>
        </div>
      </div>
      <div class="cols">
        <div v-for="day in DAYS" :key="day" class="col" />
      </div>
      <div class="layer" :style="{ height: UNITS.length * ROW + 'px' }">
        <div
          v-for="(entry, index) in entries"
          :key="entry.code + index"
          class="slot"
          :class="{ clash: conflictCodes.includes(entry.code), clickable: removable }"
          :style="[blockStyle(entry), { left: `calc(${((entry.block.weekday - 1) * 100) / 5}% + 2px)`, width: `calc(20% - 4px)` }]"
          :title="title(entry)"
          @click="removable && emit('remove', entry.code)"
        >
          <div class="slot-name">{{ entry.name }}</div>
          <div class="slot-sub">{{ weekText(entry.block.weeks) }} 周</div>
        </div>
      </div>
    </div>
    <div v-if="!entries.length" class="empty">还没有勾选课程</div>
  </div>
</template>

<style scoped>
.week {
  display: grid;
  grid-template-columns: 22px repeat(5, 1fr);
  min-width: 0;
  position: relative;
}
.head {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 26px;
  font-size: var(--fs-tiny);
  color: var(--muted);
  border-bottom: 1px solid var(--border-soft);
}
.body {
  grid-column: 1 / -1;
  position: relative;
  display: flex;
  min-width: 0;
}
.rows {
  width: 22px;
  flex: none;
  display: flex;
  flex-direction: column;
}
.row {
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 11px;
  color: var(--faint);
  border-bottom: 1px dashed var(--border-soft);
  box-sizing: border-box;
}
.cols {
  flex: 1;
  display: grid;
  grid-template-columns: repeat(5, 1fr);
}
.col {
  border-left: 1px solid var(--border-soft);
}
.layer {
  position: absolute;
  left: 22px;
  right: 0;
  top: 0;
  display: grid;
  grid-template-columns: repeat(5, 1fr);
  pointer-events: none;
}
.slot {
  position: absolute;
  margin: 1px 0;
  padding: 2px 4px;
  border-radius: 6px;
  background: color-mix(in srgb, var(--accent) 14%, var(--card));
  border: 1px solid color-mix(in srgb, var(--accent) 40%, transparent);
  color: var(--text);
  font-size: 11px;
  line-height: 1.25;
  overflow: hidden;
  pointer-events: auto;
}
.slot.clickable {
  cursor: pointer;
}
.slot.clash {
  border: 2px solid var(--danger);
  background: color-mix(in srgb, var(--danger) 12%, var(--card));
}
.slot-name {
  font-weight: 600;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.slot-sub {
  color: var(--muted);
}
.empty {
  position: absolute;
  left: 0;
  right: 0;
  bottom: 8px;
  text-align: center;
  font-size: var(--fs-tiny);
  color: var(--faint);
}
</style>
