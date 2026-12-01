<script setup lang="ts">
// 选课（复旦全量班次）：查班次 → 按画像判「能不能选」→ 勾选排课 → 自动求解 → 导入日历。
//
// 数据只读本地快照（进页面 / 点刷新时抓一次）；只有「导入日历」会写东西。
// 能力门由服务端 `/me` 决定：没能力时整页只显示说明。
import { computed, onMounted, ref, watch } from "vue";
import Card from "../components/Card.vue";
import CourseWeekGrid from "../components/CourseWeekGrid.vue";
import SoftButton from "../components/SoftButton.vue";
import {
  courseCapability,
  courseCatalog,
  courseCheck,
  courseConflicts,
  courseFetch,
  courseImport,
  coursePlan,
  getSettings,
  setSetting,
  type CourseBlock,
  type CourseConflict,
  type CourseLesson,
  type CoursePlan,
  type CourseProfile,
  type CourseReason,
  type CourseVerdict,
} from "../api";

const SEMESTERS: { id: string; label: string }[] = [
  { id: "527", label: "2026–2027 第 1 学期" },
  { id: "529", label: "2026–2027 第 2 学期" },
  { id: "530", label: "2026–2027 寒假" },
  { id: "528", label: "2025–2026 暑期" },
];

const LEVELS = [
  { value: "", label: "（没填）" },
  { value: "本科", label: "本科" },
  { value: "硕士", label: "硕士" },
  { value: "博士", label: "博士" },
];
const CATEGORIES = ["", "普通本科生", "留学生"];
const DEGREE = ["", "学历生", "非学历生"];
const GENDERS = ["", "男", "女"];
const TRAIN_TYPES = ["", "普通本科生", "双学士学位", "强基计划"];

const enabled = ref(false);
const gateChecked = ref(false);
const semester = ref("529");
const profile = ref<CourseProfile>({
  grade: "",
  dept: "",
  major: "",
  train_type: "",
  gender: "",
  category: "",
  degree_student: "",
  level: "",
});
const lessons = ref<CourseLesson[]>([]);
const kind = ref("");
const fetchedAt = ref("");
const stale = ref(false);
const unreachable = ref("");
const warnings = ref("");
/** 这次刷新失败了（正在显示的是上一次的数据）—— 要一直挂在横幅上，不能一闪而过 */
const fetchFailed = ref(false);
const loading = ref(false);
const query = ref("");
const onlyOk = ref(false);
const tab = ref<"ug" | "pg">("ug");
const verdicts = ref<Record<string, CourseVerdict>>({});
const picks = ref<string[]>([]);
const conflicts = ref<CourseConflict[]>([]);
const planWanted = ref<{ course_code: string; teacher: string; required: boolean }[]>([]);
const planCourse = ref("");
const planTeacher = ref("");
const avoidMorning = ref(true);
const minimizeGaps = ref(true);
const plans = ref<CoursePlan[]>([]);
const planBusy = ref(false);
const planNote = ref("");
const termStart = ref("");
const importNote = ref("");
const expanded = ref<string | null>(null);

const byCode = computed(() => {
  const map = new Map<string, CourseLesson>();
  for (const lesson of lessons.value) map.set(lesson.code, lesson);
  return map;
});

const depts = computed(() => Array.from(new Set(lessons.value.map((l) => l.dept).filter(Boolean))).sort());

const visible = computed(() => {
  const text = query.value.trim();
  return lessons.value
    .filter((l) => (l.route?.kind || "ug") === tab.value)
    .filter(
      (l) =>
        !text ||
        l.name.includes(text) ||
        l.code.includes(text) ||
        l.courseCode.includes(text) ||
        l.teachers.some((t) => t.includes(text)) ||
        l.dept.includes(text),
    )
    .filter((l) => !onlyOk.value || ["ok", "maybe"].includes(verdicts.value[l.code]?.level || ""));
});

const pickedLessons = computed(() =>
  picks.value.map((code) => byCode.value.get(code)).filter((l): l is CourseLesson => Boolean(l)),
);
const conflictCodes = computed(() => {
  const set = new Set<string>();
  for (const c of conflicts.value) {
    set.add(c.a);
    set.add(c.b);
  }
  return Array.from(set);
});
const pickedCredits = computed(() => pickedLessons.value.reduce((sum, l) => sum + (l.credits || 0), 0));
const conflictCount = computed(() => new Set(conflicts.value.map((c) => [c.a, c.b].sort().join("|"))).size);

function messageOf(reason: CourseReason): string {
  return reason.text;
}

function levelLabel(level: string): { text: string; cls: string } {
  if (level === "ok") return { text: "能选", cls: "ok" };
  if (level === "no") return { text: "不能选", cls: "no" };
  if (level === "maybe") return { text: "可能能选", cls: "maybe" };
  return { text: "", cls: "" };
}

function timeText(lesson: CourseLesson): string {
  return lesson.blocks
    .map((b) => `周${"一二三四五六日"[b.weekday - 1] || b.weekday} ${b.startUnit}~${b.endUnit}节`)
    .join("；");
}

function rollText(lesson: CourseLesson): string {
  if (lesson.stdCount == null && lesson.limitCount == null) return "";
  return `${lesson.stdCount ?? "?"}/${lesson.limitCount ?? "?"}`;
}

/** 画像变了：存起来，300ms 后重算判定 */
let checkTimer: ReturnType<typeof setTimeout> | null = null;
function scheduleCheck() {
  if (checkTimer) clearTimeout(checkTimer);
  checkTimer = setTimeout(() => void runCheck(), 300);
}

async function runCheck() {
  if (!lessons.value.length) return;
  const result = await courseCheck(
    semester.value,
    profile.value,
    lessons.value.map((l) => l.code),
  );
  if ((result as { denied?: boolean }).denied) {
    // 会话中途被撤掉校内能力：立刻收起整页
    enabled.value = false;
    return;
  }
  if (!result.ok) return;
  const map: Record<string, CourseVerdict> = {};
  for (const item of result.items) map[item.code] = item;
  verdicts.value = map;
}

async function refreshConflicts() {
  if (!picks.value.length) {
    conflicts.value = [];
    return;
  }
  const result = await courseConflicts(semester.value, picks.value);
  if ((result as { denied?: boolean }).denied) {
    enabled.value = false;
    conflicts.value = [];
    return;
  }
  conflicts.value = result.ok ? result.items : [];
}

async function loadCatalog() {
  loading.value = true;
  try {
    const data = await courseCatalog(semester.value);
    if (data.denied) {
      enabled.value = false;
      return;
    }
    if (!data.ok) {
      // 之前已经读到的数据先留着，但要把原因挂出来
      unreachable.value = data.error || "读不到班次数据";
      return;
    }
    unreachable.value = "";
    lessons.value = data.lessons || [];
    kind.value = data.kind || "";
    fetchedAt.value = data.fetchedAt || "";
    stale.value = Boolean(data.stale);
    await setSetting("course_last_semester", semester.value);
    await runCheck();
    await refreshConflicts();
  } finally {
    loading.value = false;
  }
}

async function refresh() {
  loading.value = true;
  try {
    const result = await courseFetch(semester.value);
    fetchFailed.value = result.attemptFailed === true;
    if (result.warning) warnings.value = String(result.warning);
    else if (!result.ok && result.error) warnings.value = String(result.error);
    else warnings.value = "";
  } finally {
    loading.value = false;
  }
  await loadCatalog();
}

function togglePick(code: string) {
  const lesson = byCode.value.get(code);
  if (!lesson) return;
  const existing = picks.value.find((one) => byCode.value.get(one)?.courseCode === lesson.courseCode);
  if (existing) {
    // 同一门课只勾一个班次：换班
    picks.value = picks.value.map((one) => (one === existing ? code : one));
  } else {
    picks.value = [...picks.value, code];
  }
  void refreshConflicts();
}

function removePick(code: string) {
  picks.value = picks.value.filter((one) => one !== code);
  void refreshConflicts();
}

function addPlanCourse() {
  const code = planCourse.value.trim().toUpperCase();
  if (!code) return;
  if (planWanted.value.some((w) => w.course_code === code)) return;
  planWanted.value = [...planWanted.value, { course_code: code, teacher: planTeacher.value.trim(), required: true }];
  planCourse.value = "";
  planTeacher.value = "";
}

function usePlan(plan: CoursePlan) {
  picks.value = [...plan.lessons];
  void refreshConflicts();
}

async function solve() {
  if (!planWanted.value.length) {
    planNote.value = "先加几门要修的课（课程代码）";
    return;
  }
  planBusy.value = true;
  planNote.value = "";
  try {
    // 已勾选的课当作占用，免得排出来的方案和手上选好的冲突
    const busy: CourseBlock[] = pickedLessons.value.flatMap((l) => l.blocks);
    const result = await coursePlan(semester.value, profile.value, planWanted.value, busy, {
      avoid_morning: avoidMorning.value,
      minimize_gaps: minimizeGaps.value,
      max_results: 5,
    });
    plans.value = result.ok ? result.plans : [];
    if (!result.ok) planNote.value = result.error || "求解失败";
    else if (!plans.value.length) {
      const why = (result.reasons || []).map((r) => `${r.courseCode}：${r.reason}`);
      planNote.value = why.length ? `排不出无冲突的方案。${why.join("；")}` : "排不出无冲突的方案";
    }
  } finally {
    planBusy.value = false;
  }
}

async function importToCalendar() {
  if (!picks.value.length) {
    importNote.value = "先勾几门课";
    return;
  }
  const result = await courseImport(semester.value, picks.value, termStart.value.trim());
  importNote.value = result.ok
    ? `已导入 ${result.added ?? 0} 节、跳过 ${result.skipped ?? 0} 节（第一周周一 ${result.term_start ?? ""}）`
    : result.error || "导入失败";
}

function saveProfile() {
  void setSetting("course_profile", JSON.stringify(profile.value));
}

function profileKey(): string {
  const missing: string[] = [];
  if (!profile.value.grade) missing.push("年级");
  if (!profile.value.dept) missing.push("院系");
  if (!profile.value.major) missing.push("专业");
  if (!profile.value.category) missing.push("学生类别");
  return missing.join("、");
}

onMounted(async () => {
  try {
    const cap = await courseCapability();
    enabled.value = Boolean(cap.enabled);
  } catch {
    enabled.value = false;
  }
  gateChecked.value = true;
  if (!enabled.value) return;
  try {
    const all = await getSettings();
    const saved = (all || {})["course_profile"] || "";
    if (saved) profile.value = { ...profile.value, ...JSON.parse(saved) };
    const last = (all || {})["course_last_semester"] || "";
    if (last) semester.value = last;
    termStart.value = (all || {})["term_start_auto"] || "";
  } catch {
    // 读不到设置就用默认画像
  }
  await loadCatalog();
});

watch(
  () => [semester.value],
  () => {
    if (!enabled.value) return;
    plans.value = [];
    picks.value = [];
    void loadCatalog();
  },
);
watch(profile, () => {
  if (!enabled.value) return;
  saveProfile();
  scheduleCheck();
}, { deep: true });

const kindLabel = computed(() => {
  if (kind.value === "seed") return "示例数据（还没有成功抓取过，点「刷新」抓一次真实数据）";
  if (kind.value === "cache") return stale.value ? `这是 ${fetchedAt.value} 抓的数据，可能已经过时` : `数据抓取于 ${fetchedAt.value}`;
  if (kind.value === "live") return `数据抓取于 ${fetchedAt.value}`;
  return "";
});
</script>

<template>
  <div class="page">
    <div class="page-head">
      <div class="titles">
        <h1 class="h1">选课</h1>
        <div class="muted">查复旦全量班次 · 判断能不能选 · 排无冲突课表 · 导入日历</div>
      </div>
      <div class="spacer" />
    </div>

    <Card v-if="gateChecked && !enabled" :padding="18">
      <div class="h2">选课面向复旦学生</div>
      <div class="muted">
        用复旦邮箱（@fudan.edu.cn / @m.fudan.edu.cn）登录 DanLume 账号后，这里会显示：全量班次查询、能不能选、排无冲突课表、导入日历。
        没登录或服务端没有为你的账号开放校内能力时，这一页不会出现。
      </div>
    </Card>

    <template v-else-if="enabled">
      <Card :padding="12">
        <div class="row wrap">
          <span class="label">学期</span>
          <select v-model="semester" class="input">
            <option v-for="item in SEMESTERS" :key="item.id" :value="item.id">{{ item.label }}</option>
          </select>
          <SoftButton variant="primary" glyph="REFRESH" :disabled="loading" @click="refresh">
            {{ loading ? "处理中…" : "刷新" }}
          </SoftButton>
          <span v-if="kindLabel" class="kind" :class="{ warn: kind === 'seed' || stale || fetchFailed }">{{ kindLabel }}</span>
        </div>
        <div v-if="fetchFailed" class="warn-banner">
          这次刷新失败了（{{ warnings || "原因未知" }}）。下面显示的是上一次抓到的数据，余量和条件可能已经变了。
        </div>
        <div v-else-if="warnings" class="warn-line">{{ warnings }}</div>
        <div v-if="unreachable" class="warn-line">{{ unreachable }}</div>

        <div class="row wrap profile">
          <span class="label">学生画像</span>
          <input v-model="profile.grade" class="input" placeholder="年级（如 2026）" />
          <input v-model="profile.dept" class="input wide" placeholder="院系" list="course-depts" />
          <datalist id="course-depts">
            <option v-for="dept in depts" :key="dept" :value="dept" />
          </datalist>
          <input v-model="profile.major" class="input wide" placeholder="专业" />
          <select v-model="profile.train_type" class="input">
            <option v-for="item in TRAIN_TYPES" :key="item" :value="item">{{ item || "培养类型" }}</option>
          </select>
          <select v-model="profile.gender" class="input">
            <option v-for="item in GENDERS" :key="item" :value="item">{{ item || "性别" }}</option>
          </select>
          <select v-model="profile.category" class="input">
            <option v-for="item in CATEGORIES" :key="item" :value="item">{{ item || "学生类别" }}</option>
          </select>
          <select v-model="profile.degree_student" class="input">
            <option v-for="item in DEGREE" :key="item" :value="item">{{ item || "是否学历生" }}</option>
          </select>
          <select v-model="profile.level" class="input">
            <option v-for="item in LEVELS" :key="item.value" :value="item.value">{{ item.label === "（没填）" ? "学历层次" : item.label }}</option>
          </select>
          <span v-if="profileKey()" class="hint">没填 {{ profileKey() }} —— 这些条件会按「可能能选」处理</span>
        </div>
      </Card>

      <div class="columns">
        <Card :padding="12" class="list">
          <div class="row wrap">
            <input v-model="query" class="input grow" placeholder="课名 / 课程代码 / 课序号 / 老师 / 院系" />
            <label class="check"><input v-model="onlyOk" type="checkbox" /> 只看能选</label>
          </div>
          <div class="tabs">
            <button class="tab" :class="{ active: tab === 'ug' }" @click="tab = 'ug'">本科课程</button>
            <button class="tab" :class="{ active: tab === 'pg' }" @click="tab = 'pg'">研究生课程</button>
            <span class="muted tiny">共 {{ visible.length }} 个班次</span>
          </div>
          <div class="lesson-list">
            <div v-for="lesson in visible" :key="lesson.code" class="lesson" :class="{ picked: picks.includes(lesson.code) }">
              <div class="lesson-main" @click="togglePick(lesson.code)">
                <span class="code">{{ lesson.code }}</span>
                <span class="name">{{ lesson.name || lesson.courseCode }}</span>
                <span class="tiny">{{ lesson.credits ?? "?" }} 学分 · {{ lesson.teachers.join("、") }} · {{ lesson.exam }}</span>
                <span class="tiny time">{{ timeText(lesson) }}</span>
                <span class="tiny">余量 {{ rollText(lesson) }}</span>
              </div>
              <div class="lesson-side">
                <span
                  v-if="verdicts[lesson.code]"
                  class="badge"
                  :class="levelLabel(verdicts[lesson.code].level).cls"
                  :title="verdicts[lesson.code].reasons.map(messageOf).join('\n')"
                  @click="expanded = expanded === lesson.code ? null : lesson.code"
                >
                  {{ levelLabel(verdicts[lesson.code].level).text }}
                </span>
                <SoftButton variant="ghost" :height="28" @click="togglePick(lesson.code)">
                  {{ picks.includes(lesson.code) ? "取消" : "加入" }}
                </SoftButton>
              </div>
              <div v-if="expanded === lesson.code" class="reasons">
                <div v-for="reason in verdicts[lesson.code]?.reasons || []" :key="reason.key + reason.effect" :class="'r-' + reason.effect">
                  · {{ reason.text }}
                </div>
                <details>
                  <summary>原始选课条件</summary>
                  <div class="sel">{{ lesson.sel || "（没有选课条件）" }}</div>
                </details>
              </div>
            </div>
            <div v-if="!visible.length && !loading" class="muted pad">没有符合条件的班次</div>
          </div>
        </Card>

        <div class="side">
          <Card :padding="12">
            <div class="row">
              <span class="h2">周课表</span>
              <div class="spacer" />
              <span class="tiny">已选 {{ pickedLessons.length }} 门 · {{ pickedCredits }} 学分 · 冲突 {{ conflictCount }} 组</span>
            </div>
            <CourseWeekGrid :lessons="pickedLessons" :conflict-codes="conflictCodes" removable @remove="removePick" />
            <div v-for="c in conflicts" :key="c.a + c.b + c.weekday" class="warn-line">
              {{ c.a }} 与 {{ c.b }}：周{{ "一二三四五六日"[c.weekday - 1] }} 第{{ c.startUnit }}~{{ c.endUnit }} 节（{{ c.weeks.length }} 周重叠）
            </div>
          </Card>

          <Card :padding="12">
            <div class="h2">自动排课</div>
            <div class="row wrap">
              <input v-model="planCourse" class="input" placeholder="课程代码（如 MATH10027）" @keyup.enter="addPlanCourse" />
              <input v-model="planTeacher" class="input" placeholder="指定老师（可空）" />
              <SoftButton :height="30" glyph="ADD" @click="addPlanCourse">加课</SoftButton>
            </div>
            <div class="chips">
              <span v-for="(item, index) in planWanted" :key="item.course_code" class="chip">
                {{ item.course_code }}{{ item.teacher ? "·" + item.teacher : "" }}
                <button class="x" @click="planWanted.splice(index, 1)">×</button>
              </span>
            </div>
            <div class="row wrap">
              <label class="check"><input v-model="avoidMorning" type="checkbox" /> 少早八</label>
              <label class="check"><input v-model="minimizeGaps" type="checkbox" /> 少空档</label>
              <div class="spacer" />
              <SoftButton variant="primary" :disabled="planBusy" @click="solve">{{ planBusy ? "求解中…" : "求解" }}</SoftButton>
            </div>
            <div v-if="planNote" class="warn-line">{{ planNote }}</div>
            <div v-for="(plan, index) in plans" :key="index" class="plan">
              <div class="row">
                <b>方案 {{ String.fromCharCode(65 + index) }}</b>
                <span class="tiny">{{ plan.conflicts }} 冲突 · {{ plan.morning }} 早八 · {{ plan.gaps }} 空档<template v-if="plan.missing.length"> · 缺 {{ plan.missing.join("、") }}</template></span>
                <div class="spacer" />
                <SoftButton :height="28" @click="usePlan(plan)">采用</SoftButton>
              </div>
              <div class="tiny">{{ plan.lessons.join("、") }}</div>
            </div>
          </Card>

          <Card :padding="12">
            <div class="h2">导入日历</div>
            <div class="row wrap">
              <input v-model="termStart" class="input" placeholder="第一周周一 YYYY-MM-DD（可空）" />
              <SoftButton :disabled="!picks.length" @click="importToCalendar">导入 {{ picks.length }} 门</SoftButton>
            </div>
            <div v-if="importNote" class="tiny">{{ importNote }}</div>
          </Card>
        </div>
      </div>
    </template>
  </div>
</template>

<style scoped>
.page {
  display: flex;
  flex-direction: column;
  gap: 10px;
  min-height: 100%;
}
.columns {
  display: grid;
  grid-template-columns: minmax(320px, 1.2fr) minmax(340px, 1fr);
  gap: 10px;
  align-items: start;
}
@media (max-width: 1100px) {
  .columns {
    grid-template-columns: 1fr;
  }
}
.side {
  display: flex;
  flex-direction: column;
  gap: 10px;
  min-width: 0;
}
.row {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}
.wrap {
  flex-wrap: wrap;
}
.spacer {
  flex: 1;
}
.label {
  color: var(--muted);
  font-size: var(--fs-small);
  flex: none;
}
.input {
  border: 1px solid var(--border);
  background: var(--input-bg);
  color: var(--text);
  border-radius: 8px;
  padding: 5px 8px;
  font-size: var(--fs-small);
  font-family: inherit;
  min-width: 110px;
}
.input.wide {
  min-width: 140px;
}
.input.grow {
  flex: 1;
}
.profile {
  margin-top: 8px;
}
.kind {
  font-size: var(--fs-tiny);
  color: var(--muted);
}
.warn-banner {
  margin-top: 6px;
  padding: 6px 10px;
  border-radius: 8px;
  background: color-mix(in srgb, var(--warning) 12%, var(--card));
  border: 1px solid color-mix(in srgb, var(--warning) 40%, transparent);
  color: var(--warning);
  font-size: var(--fs-tiny);
}
.kind.warn,
.warn-line {
  color: var(--warning);
  font-size: var(--fs-tiny);
}
.hint {
  color: var(--warning);
  font-size: var(--fs-tiny);
}
.tabs {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: 8px 0 4px;
}
.tab {
  border: none;
  background: none;
  color: var(--muted);
  padding: 4px 8px;
  border-radius: 8px;
  font-family: inherit;
  font-size: var(--fs-small);
  cursor: pointer;
}
.tab.active {
  background: color-mix(in srgb, var(--accent) 14%, transparent);
  color: var(--accent);
}
.lesson-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
  max-height: 70vh;
  overflow-y: auto;
}
.lesson {
  border: 1px solid var(--border-soft);
  border-radius: 10px;
  padding: 6px 8px;
  display: grid;
  grid-template-columns: 1fr auto;
  gap: 4px 8px;
}
.lesson.picked {
  border-color: var(--accent);
}
.lesson-main {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 6px;
  cursor: pointer;
  min-width: 0;
}
.code {
  font-family: var(--font-mono);
  font-size: var(--fs-tiny);
  color: var(--muted);
}
.name {
  font-weight: 600;
}
.lesson-side {
  display: flex;
  align-items: center;
  gap: 6px;
}
.badge {
  font-size: var(--fs-tiny);
  padding: 2px 8px;
  border-radius: 999px;
  cursor: pointer;
  white-space: nowrap;
}
.badge.ok {
  color: var(--success);
  background: color-mix(in srgb, var(--success) 12%, transparent);
}
.badge.maybe {
  color: var(--warning);
  background: color-mix(in srgb, var(--warning) 12%, transparent);
}
.badge.no {
  color: var(--danger);
  background: color-mix(in srgb, var(--danger) 12%, transparent);
}
.reasons {
  grid-column: 1 / -1;
  font-size: var(--fs-tiny);
  color: var(--text-soft);
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.r-fail {
  color: var(--danger);
}
.r-unknown,
.r-priority {
  color: var(--warning);
}
.sel {
  font-family: var(--font-mono);
  font-size: 11px;
  white-space: pre-wrap;
  color: var(--muted);
  margin-top: 4px;
}
.check {
  font-size: var(--fs-small);
  color: var(--text-soft);
  display: flex;
  align-items: center;
  gap: 4px;
}
.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  margin: 6px 0;
}
.chip {
  font-size: var(--fs-tiny);
  background: var(--card-alt);
  border-radius: 999px;
  padding: 2px 4px 2px 8px;
  display: flex;
  align-items: center;
  gap: 2px;
}
.chip .x {
  border: none;
  background: none;
  color: var(--muted);
  cursor: pointer;
  font-size: var(--fs-small);
  padding: 0 4px;
}
.plan {
  border-top: 1px solid var(--border-soft);
  padding-top: 6px;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.pad {
  padding: 12px 0;
}
</style>
