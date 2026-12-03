// 只操作官网实际提供的学生登录和考勤入口。脚本结果只含状态、官方路径与次数。
(() => {
  const survey = new URL(location.href);
  const identityOrigin = "https://id.fudan.edu.cn";
  const pending = {state: "waiting"};
  const official = url => url.origin === "https://fdtyjw.fudan.edu.cn" &&
    (url.pathname === "/sportscore" || url.pathname.startsWith("/sportscore/"));
  const attempt = (key, visit) => {
    try {
      if (sessionStorage.getItem(key)) return false;
      sessionStorage.setItem(key, "1");
      visit();
      return true;
    } catch (_) { return false; }
  };
  function target(link, base) {
    const href = (link.getAttribute("href") || "").trim();
    if (!href || href.startsWith("#")) return null;
    try { return new URL(href, base); } catch (_) { return null; }
  }
  if (survey.origin === identityOrigin) {
    if (survey.pathname !== "/uc/" || !/^#\/pc\/appHub(?:[/?]|$)/.test(survey.hash)) return pending;
    // 只用大厅实际发布的服务链接。若应用以动态按钮提供，用户可以直接在大厅选择。
    for (const link of document.querySelectorAll("a[href]")) {
      if (!/^(复旦大学)?体育(管理综合查询|教务管理)系统$/.test(link.textContent.trim())) continue;
      const url = target(link, survey);
      if (url && (url.origin === identityOrigin || official(url))) {
        attempt("danlume.sports.hub-app", () => link.click());
        break;
      }
    }
    return pending;
  }
  if (survey.origin === "https://tac.fudan.edu.cn" && survey.pathname === "/thirds/tjb.act") {
    const notice = document.title + " " + (document.body ? document.body.innerText : "").slice(0, 2000);
    return notice.includes("旧版统一身份认证系统停止服务") ?
      {state: "retired", url: survey.origin + survey.pathname} : {state: "waiting"};
  }
  if (!official(survey)) return {state: "waiting"};
  const documents = [];
  function collect(doc) {
    if (!doc || documents.includes(doc) || documents.length === 8) return;
    const url = new URL(doc.URL);
    if (!official(url)) return;
    documents.push(doc);
    for (const frame of doc.querySelectorAll("frame, iframe")) {
      try { collect(frame.contentDocument); } catch (_) { /* 跨站认证页面由用户操作 */ }
    }
  }
  collect(document);
  const labels = /^(课外活动考勤次数|课外锻炼次数|实际刷锻次数|刷锻次数|实际出勤次数|有效锻炼次数|有效出勤次数|出勤次数)[：:\s]*(.*)$/;
  for (const doc of documents) {
    if (!doc.body || doc.querySelector('input[type="password"]')) continue;
    const text = doc.body.innerText;
    if (!text || text.includes("通知公告") || text.includes("出勤次数查询方式")) continue;
    const lines = text.split(/\r?\n/).map(line => line.trim()).filter(Boolean);
    const isExercise = lines.some(line => /^(我的)?课外活动考勤$|^课外锻炼考勤$|^个人刷锻记录$/.test(line));
    let count;
    let ambiguous = false;
    function accept(label, raw) {
      if (label.includes("出勤") && !isExercise) return;
      const number = /^(\d+)\s*次?$/.exec(raw);
      if (!number) return;
      const value = Number(number[1]);
      if (!Number.isSafeInteger(value) || value > 0xffffffff) return;
      if (count !== undefined && value !== count) ambiguous = true;
      count = value;
    }
    for (let i = 0; i < lines.length; i++) {
      const parts = labels.exec(lines[i]);
      if (parts) accept(parts[1], parts[2].trim() || lines[i + 1] || "");
    }
    // WebForms GridView 的多列表头与数据行分开，只取明确标为次数的那一列。
    for (const table of doc.querySelectorAll("table")) {
      const rows = Array.from(table.rows);
      rows.forEach((header, index) => Array.from(header.cells).forEach((cell, col) => {
        const name = cell.textContent.trim();
        const parts = labels.exec(name);
        if (!parts || parts[2].trim()) return;
        const data = rows.slice(index + 1).filter(row => row.cells.length === header.cells.length);
        const current = data.filter(row => /^(本学期|当前学期)$/.test(row.cells[0].textContent.trim()));
        const row = current.length === 1 ? current[0] : data.length === 1 ? data[0] : undefined;
        if (row) accept(parts[1], row.cells[col].textContent.trim());
      }));
    }
    if (count !== undefined && !ambiguous) {
      const url = new URL(doc.URL);
      return {state: "result", url: url.origin + url.pathname, count};
    }
  }
  for (const doc of documents) {
    const link = Array.from(doc.querySelectorAll("a[href]")).find(a => a.textContent.trim() === "课外活动考勤");
    if (!link) continue;
    const href = (link.getAttribute("href") || "").trim();
    // WebForms LinkButton 可能以 __doPostBack 实现。只点页面实际渲染的考勤链接，
    // 使用其原表单和事件目标；公开页面的 href="#" 始终是占位。
    const form = link.closest("form");
    const postback = /^javascript:\s*__doPostBack\s*\(/i.test(href) && form &&
      official(new URL(form.action || doc.URL, doc.URL));
    if (href && !href.startsWith("#") && (postback || official(new URL(href, doc.URL)))) {
      attempt("danlume.sports.attendance", () => link.click());
      return pending;
    }
  }
  for (const doc of documents) {
    const identity = doc.querySelector("#dlljs");
    const submit = doc.querySelector("#Button1");
    if (identity?.value !== "st" || submit?.value.trim() !== "登录系统") continue;
    // 现有 WebForms 学生表单仍转向停服的认证入口。优先采用官网给出的新版认证链接。
    const login = Array.from(doc.querySelectorAll("a[href]")).map(a => target(a, doc.URL))
      .find(url => url?.origin === identityOrigin);
    if (document.__danlumeSportsLeaving) return pending;
    const opened = attempt("danlume.sports.identity", () => {
      document.__danlumeSportsLeaving = true;
      location.assign(login?.href || identityOrigin + "/");
    });
    return opened ? pending : {state: "needs_service", url: survey.origin + survey.pathname};
  }
  return pending;
})()
