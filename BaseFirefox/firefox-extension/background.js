"use strict";

// 工具列面板失焦即關閉。每個分頁只在背景記憶體保留一次操作。
const jobs = new Map();
const lifetime = 30000;
const lost = {status: "lost"};

function badge(tabId, text) {
  // 分頁可能已關閉。
  browser.action.setBadgeText({tabId, text}).catch(() => {});
}

function forget(tabId) {
  const job = jobs.get(tabId);
  if (!job) return;
  clearTimeout(job.timer);
  jobs.delete(tabId);
  badge(tabId, "");
  job.draft = job.result = job.query = undefined;
}

browser.tabs.onRemoved.addListener(forget);
browser.runtime.onSuspend.addListener(() => {
  for (const tabId of jobs.keys()) badge(tabId, "");
});
browser.tabs.onUpdated.addListener((id, change) => {
  if (change.status === "loading" || change.url || change.discarded) forget(id);
});

async function samePage({tabId, origin, page}) {
  try {
    const tab = await browser.tabs.get(tabId);
    const url = new URL(tab.url);
    if (url.protocol !== "https:" || url.origin !== origin || url.username || url.password) return false;
    if (!tab.active) return null;
    const [frame] = await browser.scripting.executeScript({
      target: {tabId}, func: () => globalThis.baseFirefoxPage
    });
    return !!page && frame?.result === page;
  } catch {
    return false;
  }
}

async function native(message) {
  try {
    return await browser.runtime.sendNativeMessage("basekeepass.firefox", message);
  } catch {
    return {status: "bridge"};
  }
}

function summaryOnly(result) {
  if (result.status !== "ok") return {status: result.status};
  if (!Array.isArray(result.entries) || !result.entries.length) return {status: "denied"};
  const entries = [];
  for (const item of result.entries) {
    const {id, title, username, site} = item ?? {};
    if (typeof id !== "string" || !id || typeof title !== "string" || typeof username !== "string" ||
        typeof site !== "string" || !/^https?:\/\//.test(site) || !URL.canParse(site) ||
        new URL(site).origin !== site) return {status: "denied"};
    entries.push({id, title, username, site, manualOnly: true});
  }
  return {status: "ok", truncated: result.truncated, entries};
}

async function run(job) {
  const {op, tabId, origin, session} = job;
  badge(tabId, "…");
  const fields = op === "search" ? {query: job.query} : op === "save" ? job.draft : {};
  const result = await native({...fields, op, origin, session});
  if (jobs.get(tabId) !== job) return;
  clearTimeout(job.timer);
  job.pending = null;
  if ((op === "save" && result.status === "ok") ||
      ["changed", "offline", "readonly", "bridge"].includes(result.status)) job.draft = undefined;
  // 舊版對查無項目與拒絕讀取都回覆 empty。
  if (["find", "search"].includes(op) && result.status === "empty" && result.noMatch === true) result.status = "noMatch";
  job.result = op === "search" ? summaryOnly(result) : result;
  badge(tabId, job.result.status === "ok" || job.result.status === "noMatch" ? "✓" : "!");
  job.until = Date.now() + lifetime;
  job.timer = setTimeout(() => forget(tabId), lifetime);
}

async function handle(request) {
  const {op, tabId, origin, page, session} = request;
  let job = jobs.get(tabId);
  // 事件頁若來不及清除徽章就被回收，重開面板時補清。
  if (!job && op === "open") badge(tabId, "");
  if (op === "seen") {
    if (job && job.page === page && job.until === request.until) badge(tabId, "");
    return;
  }
  if (op === "account") {
    // 第二步可能只剩密碼欄，僅保留剛填入的帳號，沿用原期限。
    const entry = job?.result?.entries?.[request.index];
    if (entry && job.op === "find" && job.page === page && job.session === session && job.until === request.until)
      job.result.entries = [entry];
    return;
  }
  if (job && (job.origin !== origin || job.page !== page || job.until <= Date.now())) {
    forget(tabId);
    job = undefined;
  }
  if (op === "forget") {
    if (!job?.pending && (!request.until || job?.until === request.until)) forget(tabId);
    return;
  }
  const active = await samePage(request);
  if (!active) {
    if (active === false && jobs.get(tabId) === job) forget(tabId);
    return lost;
  }
  if (jobs.get(tabId) !== job || job?.confirming) return {status: "busy"};
  if (job?.pending && op !== "wait") return {status: "pending", op: job.op};
  // 通道被其他分頁占用時，另開連線會被原生程式判成離線。
  for (const other of jobs.values()) {
    if (other !== job && (other.pending || other.check || other.confirming)) return {status: "busy"};
  }
  if (op === "connect" || ["find", "search", "generate", "save"].includes(op)) {
    forget(tabId);
    job = undefined;
    if (op !== "connect") {
      job = {op, tabId, origin, page, session, draft: request.draft, query: request.query};
      request.draft = request.query = undefined;
      jobs.set(tabId, job);
      // WebDAV 儲存可能超過 30 秒，逾時後只保留操作狀態。
      job.timer = setTimeout(() => { job.draft = job.query = undefined; }, lifetime);
      job.pending = run(job);
    }
  }
  if (job?.pending) await job.pending;
  if (jobs.get(tabId) !== job) return lost;
  // 原面板與重開的面板可能同時等候，原生程式一次只接受一個連線。
  const check = job?.check ?? native({op: "status"});
  if (job) job.check = check;
  const state = await check;
  if (job) job.check = null;
  if (jobs.get(tabId) !== job) return lost;
  if (state.status === "ok" || state.status === "offline") {
    for (const other of jobs.values()) {
      if (other !== job && !other.pending && (other.session !== state.session ||
          (other.draft && state.write !== true))) forget(other.tabId);
    }
  }
  if (state.status !== "ok" || !state.session || typeof state.session !== "string" ||
      (job && state.session !== job.session) || (session && state.session !== session)) {
    forget(tabId);
    return {status: state.status === "ok" ? "changed" : state.status};
  }
  if (!job) return op === "fill" || op === "confirm" ? lost : state;
  const current = await samePage(request);
  if (current === null) return lost;
  if (!current || jobs.get(tabId) !== job || Date.now() >= job.until) {
    if (jobs.get(tabId) === job) forget(tabId);
    return lost;
  }
  const {result, draft, query, until} = job;
  if (op === "confirm") {
    const item = result.entries?.[request.index];
    if (job.op !== "search" || job.confirming || request.auto || until !== request.until ||
        !item?.id || item.id !== request.id || session !== job.session) return lost;
    // 一次性確認的密碼只交給發出確認的面板，絕不存入可重開的 job。
    job.confirming = true;
    try {
      const reply = await native({op, origin, session, id: item.id});
      if (reply.status !== "ok") return {...state, status: reply.status};
      const now = await native({op: "status"});
      if (now.status !== "ok" || now.session !== session) return {status: "changed"};
      if (!await samePage(request) || jobs.get(tabId) !== job || Date.now() >= until ||
          reply.entry?.username !== item.username || typeof reply.entry?.password !== "string") return lost;
      return {...now, entry: reply.entry};
    } finally {
      if (jobs.get(tabId) === job) forget(tabId);
    }
  }
  if (op === "fill") {
    const entry = result.entries?.[request.index];
    if (job.op !== "find" || !entry || until !== request.until) return lost;
    if (request.auto && (entry.manualOnly !== false || job.attempted || result.entries.length !== 1)) return {status: "skipped"};
    job.attempted = true;
    return {...state, entry};
  }
  if ((job.op === "generate" || draft) && state.write !== true) {
    forget(tabId);
    return {...state, status: "readonly"};
  }
  if (job.op === "generate" && !draft && result.status === "ok") {
    forget(tabId);
    return {...state, status: "timeout"};
  }
  const entries = result.entries?.map(({id, title, username, manualOnly, site}) => ({id, title, username, manualOnly, site}));
  return {...state, op: job.op, status: result.status, entries, truncated: result.truncated,
    attempted: job.attempted, draft, query, until, password: result.password};
}

browser.runtime.onMessage.addListener((request, sender) => {
  if (sender.id === browser.runtime.id && sender.url === browser.runtime.getURL("panel.html")) return handle(request);
});
