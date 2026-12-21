"use strict";

const $ = id => document.getElementById(id);
let tabId, origin, page, session, writable = false, busy = false, valid = true;
let entries = [], editId = "", expiry, until;
let revision = 0, debounce, queued = false, composing = false, crossSite = false, selected;

function notice(message, error = false) {
  $("status").textContent = message;
  $("status").classList.toggle("error", error);
}

function closeReview() {
  selected = undefined;
  $("review").hidden = true;
  $("source").textContent = $("destination").textContent = $("account").textContent = "";
}

function clear(keepQuery = false) {
  clearTimeout(expiry);
  clearTimeout(debounce);
  queued = crossSite = false;
  closeReview();
  entries = [];
  until = undefined;
  editId = "";
  $("results").hidden = $("editor").hidden = true;
  $("list").replaceChildren();
  if (!keepQuery) $("search").value = "";
  $("editor").reset();
  $("password").type = "password";
}

function invalidate() {
  valid = false;
  clear();
  controls();
  notice("網頁或權限已變更，請回到登入頁再點鎖頭圖示。", true);
}

browser.tabs.onRemoved.addListener(id => { if (id === tabId) invalidate(); });
browser.tabs.onUpdated.addListener((id, change) => {
  if (id === tabId && (change.status === "loading" || change.url || change.discarded)) invalidate();
});

function controls() {
  const reading = ["find", "search", "fill"].includes(busy);
  for (const el of document.querySelectorAll("button,input")) {
    el.disabled = !valid || !page || (!!busy && !(reading && el === $("search")));
  }
  const searching = Boolean($("search").value.trim());
  $("search").disabled ||= !session;
  $("find").textContent = searching ? "跨站搜尋" : "查詢登入資料";
  $("find").disabled ||= !session;
  $("add").disabled ||= !writable || searching || crossSite;
  $("save").disabled ||= !writable;
  $("generate").disabled ||= !writable;
}

const errors = {
  changed: "連線或資料庫已變更，請重新連線。",
  offline: "請解鎖 baseKeepass 並啟用 BaseFirefox，再重新連線。",
  bridge: "無法連線，請確認已安裝 FirefoxBridge，再重新連線。",
  noMatch: "本站沒有相符的登入資料。請確認資料庫內的 HTTPS 網址、連接埠及瀏覽器根群組。",
  empty: "舊版本機外掛未回傳項目。請確認主程式的提示，或更新 BaseFirefox 後再查詢。",
  readonly: "目前僅能查詢。請在主程式允許寫入，再重新連線。",
  timeout: "等候逾時。若剛才要求儲存，請先核對資料庫再重試。",
  busy: "正在處理其他要求，請稍後重試。",
  denied: "要求未獲核准，請確認後再試。",
  invalid: "請核對網站來源與輸入欄位。"
};

function send(op, fields = {}) {
  return browser.runtime.sendMessage({op, tabId, origin, page, session, ...fields});
}

function edit(entry, password = "") {
  clear();
  editId = entry?.id || "";
  $("heading").textContent = editId ? "更新帳號或密碼" : "新增登入資料";
  $("title").value = entry?.title ?? new URL(origin).hostname;
  $("title").readOnly = Boolean(editId);
  $("title").required = !editId;
  $("username").value = entry?.username || "";
  $("password").value = password;
  $("editor").hidden = false;
  notice("儲存後仍須在網站上自行完成操作。");
}

function pending(op) {
  if (op === "find") return "正在查詢本站登入資料…";
  if (op === "search") return "正在跨站搜尋…";
  if (op === "confirm") return "正在核對登入資料…";
  if (op === "generate" || op === "save") return "請到 baseKeepass 核准，再點鎖頭查看結果。";
  return "正在連線…";
}
const panelVisible = () => !document.hidden && document.hasFocus();

async function request(op, fields) {
  if (busy || !valid) return;
  let single;
  const start = revision;
  busy = op;
  if (fields?.draft) clear();
  controls();
  notice(pending(op));
  try {
    let reply = await send(op, fields);
    if (reply.status === "pending") {
      notice(pending(reply.op));
      reply = await send("wait");
    }
    if (!valid || !panelVisible() || reply.status === "skipped") return;
    if (reply.status === "lost") return invalidate();
    if (start !== revision) {
      if (reply.until) send("forget", {until: reply.until});
      return;
    }
    if ((op === "fill" || op === "confirm") && reply.entry) return reply.entry;
    clear(op === "search" || op === "confirm");
    session = reply.session;
    writable = reply.write === true;
    if (["changed", "offline", "bridge"].includes(reply.status)) {
      session = undefined;
      writable = false;
    }
    if (reply.status === "readonly") writable = false;
    if (reply.until && Date.now() >= reply.until) return expired();
    if (reply.draft && writable) edit(reply.draft, reply.password ?? reply.draft.password);
    if (reply.until) send("seen", {until: reply.until});
    if (reply.query && op === "open") $("search").value = reply.query;
    if (reply.entries || reply.draft || reply.query) {
      until = reply.until;
      expiry = setTimeout(expired, until - Date.now());
    }
    if (reply.status === "noMatch") {
      send("forget", {until: reply.until});
      if (reply.op === "search") return notice("沒有相符的登入資料，請換個關鍵字。");
      return notice(errors.noMatch);
    }
    if (reply.op === "search" && reply.status === "invalid") return notice("請更新 baseKeepass 和 BaseFirefox 外掛以使用跨站搜尋。", true);
    if (op === "confirm" && reply.status === "denied") return notice("這筆結果已失效，請重新搜尋並核對網站。", true);
    if (reply.status !== "ok") return notice(errors[reply.status] || "操作失敗，請重試。", true);
    if (reply.op === "find" || reply.op === "search") {
      crossSite = reply.op === "search";
      entries = reply.entries;
      $("results").hidden = false;
      render();
      if (crossSite) return notice(reply.truncated ? "僅列出前 50 筆，請縮小搜尋範圍。" : "點選帳號後，請核對填入網站。");
      notice("請在 " + Math.ceil((until - Date.now()) / 1000) + " 秒內點選帳號填入。");
      if (entries.length === 1 && entries[0].manualOnly === false && !reply.attempted &&
          $("list").childElementCount === 1) single = entries[0];
    } else if (reply.op === "generate") notice("密碼已產生，尚未儲存。核准後保留 30 秒。");
    else if (reply.op === "save") notice("已儲存。");
    else if (op === "open") return true;
    else notice(writable ? "已連線，可查詢或要求儲存。" : "已連線，目前僅能查詢。");
  } catch {
    session = undefined;
    writable = false;
    clear(op === "search");
    notice(errors.bridge, true);
  } finally {
    busy = false;
    controls();
    if (queued) lookup();
  }
  if (single && panelVisible()) await fill(single, true);
}

function expired() {
  clear();
  controls();
  if (!busy) notice("資料已清除，請重新操作。");
}

// 在頂層網頁的隔離環境執行。每次點選都重新辨識表單。
function fillForm(site, username, password, page, until, auto) {
  const currentPage = () => page && globalThis.baseFirefoxPage === page && Date.now() < until &&
    !document.hidden && location.origin === site && location.protocol === "https:" && window === top;
  if (!currentPage()) return "page";

  function visible(field) {
    if (field.closest("[hidden],[inert],[aria-hidden=true]") ||
        !field.checkVisibility({visibilityProperty:true, opacityProperty:true})) return false;
    const rect = field.getBoundingClientRect();
    return rect.width > 1 && rect.height > 1 && rect.right > 0 && rect.bottom > 0 &&
      rect.left < window.innerWidth && rect.top < window.innerHeight;
  }
  const blocked = /register|registration|sign[\s_-]*up|create[\s_-]*account|forgot|reset|recover|(?:new|change|confirm|repeat)[\s_-]*password|newsletter|subscribe|註冊|建立帳號|重設|忘記|變更密碼|確認密碼|訂閱/i;
  const verification = /one[\s_-]*time|otp|verification|(?:security|sms|auth|pass|pin)[\s_-]*code|(?:^|[^a-z])(?:code|pin)(?:[^a-z]|$)|captcha|2fa|mfa|cc-|驗證碼|一次性|安全碼/i;
  const login = /log[\s_-]*(in|on)|sign[\s_-]*in|登入/i;
  const autocomplete = f => f.getAttribute("autocomplete") || f.autocomplete;
  const text = f => [f.id, f.name, autocomplete(f), f.placeholder, f.ariaLabel,
    ...Array.from(f.labels || [], label => label.textContent)].join(" ");
  function accountField(f) {
    const hint = text(f);
    if (verification.test(hint)) return false;
    const name = /^(?:login|signin|user|account)?(?:email(?:address)?|username|userid|user|login|account|identifier)(?:input|field)?$/i;
    return f.type === "email" || [f.name, f.id].some(s => name.test(s.replace(/[\s_-]/g, ""))) ||
      /(?:^|\s)(?:e[\s_-]?mail|user[\s_-]?name|account|login)(?:\s|$)|電子郵件|信箱|帳號|使用者名稱/i.test(hint);
  }

  function fieldsForLogin() {
    const inputs = [...document.querySelectorAll("input")];
    const fields = inputs.filter(f => ["text","email","tel","password"].includes(f.type) && visible(f));
    const passwords = fields.filter(f => f.type === "password");
    const choices = [];
    let reason = "missing";
    for (const form of new Set((passwords.length ? passwords : fields).map(f => f.form))) {
      const group = fields.filter(f => f.form === form);
      if (form && typeof form.action !== "string") return "cross";
      const controls = form ? [...form.elements] : [];
      const target = new URL(form?.action || location.href, location.href);
      const context = [location.pathname, target.pathname, form?.id, form?.name, form?.ariaLabel,
        ...controls.filter(f => f.type === "submit").map(f => f.textContent || f.value)].join(" ");
      const purpose = [context, ...group.map(text)].join(" ");
      if (blocked.test(purpose) || verification.test(context)) { reason = "purpose"; continue; }
      const secrets = group.filter(f => f.type === "password");
      if (secrets.length > 1) return "multiple";
      const secret = secrets[0];
      if (secret && verification.test(text(secret))) return "purpose";
      const accounts = group.filter(f => f !== secret && accountField(f));
      if (accounts.length > 1) return "multiple";
      const account = accounts[0];
      if (!secret && (!account || !(login.test(purpose) || /\busername\b/i.test(autocomplete(account))))) continue;
      if (secret && !account && !login.test(context) && !/\bcurrent-password\b/i.test(autocomplete(secret))) return "ambiguous";
      if (auto && account?.value && account.value !== username) return "mismatch";
      if (target.protocol !== "https:" || target.origin !== site || controls.some(f => f.hasAttribute("formaction") &&
          new URL(f.formAction, location.href).origin !== site)) return "cross";
      if ((!account && group.length > 1) ||
          group.some(f => f !== secret && f !== account && !verification.test(text(f)))) return "ambiguous";
      if (account && secret && !(account.compareDocumentPosition(secret) & Node.DOCUMENT_POSITION_FOLLOWING)) return "ambiguous";
      if (secret && !account && inputs.some(f => f.form === form && f !== secret && accountField(f) &&
          f.value && f.value !== username)) return "mismatch";
      if ((secret && (secret.readOnly || secret.matches(":disabled"))) ||
          (account && (account.readOnly || account.matches(":disabled")) && account.value !== username)) return "readonly";
      choices.push({account, secret});
    }
    return choices.length > 1 ? "multiple" : choices[0] || reason;
  }
  function put(field, value) {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(field, value);
    for (const type of ["input","change"]) field.dispatchEvent(new Event(type, {bubbles:true}));
  }
  const first = fieldsForLogin();
  if (typeof first === "string") return first;
  const {account, secret} = first;
  if (!currentPage()) return "page";
  if (account && !username) return "empty";
  if (account && account.value !== username) put(account, username);
  if (!currentPage()) return "page";
  if (!secret) return account.value === username ? "account" : "changed";
  const current = fieldsForLogin();
  if (typeof current === "string") return current;
  if (current.secret !== secret || current.account !== account ||
      (account && account.value !== username) || !currentPage()) return "changed";
  put(secret, password);
  return secret.value === password && !secret.hidden && currentPage() ? true : "changed";
}

async function fill(item, auto = false) {
  if (busy || !valid || !entries.includes(item)) return;
  if (Date.now() >= until) return expired();
  const index = entries.indexOf(item);
  const manual = crossSite;
  if (manual && (auto || selected !== item)) return;
  const entry = manual ? await request("confirm", {index, until, id: item.id})
    : await request("fill", {index, until, auto});
  if (!entry || !valid || !entries.includes(item) || !panelVisible()) return;
  busy = true;
  controls();
  try {
    const args = [origin, entry.username, entry.password, page, until, auto];
    const [frame] = await browser.scripting.executeScript({target: {tabId}, func: fillForm, args});
    if (!valid || !entries.includes(item)) return;
    if (frame?.result === true) {
      send("forget", {until});
      clear();
      notice("已填入，請回到網頁核對。");
    } else if (frame?.result === "account" && manual) {
      notice("已填入帳號。到密碼步驟時，請重新搜尋並核對網站。");
    } else if (frame?.result === "account") {
      send("account", {index, until});
      entries = [item];
      render();
      notice("已填入帳號，到密碼步驟後請再點同一筆。");
    } else {
      const messages = {
        page: "網頁已變更或資料已逾時，請重新開啟面板。",
        missing: "找不到可見的登入欄位，請等登入頁載入後再試。",
        changed: "登入欄位已變更，請確認後再試。",
        ambiguous: "無法辨識帳號欄位，請確認登入表單。",
        multiple: "有多個可能的登入欄位，請只保留一個登入表單。",
        cross: "表單會送往其他網站，已停止填入。",
        purpose: "偵測到註冊、重設或驗證欄位，已停止填入。",
        mismatch: "網頁上的帳號不同，請確認後再點選。",
        readonly: "欄位尚未開放輸入，請稍後再試。",
        empty: "這筆資料沒有帳號，請選擇其他項目。"
      };
      notice(messages[frame?.result] || "無法讀取登入表單，請確認後再點同一筆。", true);
    }
  } catch {
    notice("無法存取這個分頁，請回到登入頁再開啟面板。", true);
  } finally {
    if (manual) clear(true);
    busy = false;
    controls();
  }
}

function review(item) {
  if (busy || !valid || !entries.includes(item)) return;
  if (Date.now() >= until) return expired();
  selected = item;
  $("source").textContent = item.site;
  $("destination").textContent = origin;
  $("account").textContent = item.username || "無帳號";
  $("results").hidden = true;
  $("review").hidden = false;
  notice("填入後，目前網站就能讀取密碼。請確認你信任此網站。", true);
  $("back").focus();
}

function render() {
  const list = $("list");
  list.replaceChildren();
  for (const entry of entries) {
    const row = document.createElement("article");
    const choose = document.createElement("button");
    choose.className = "fill";
    const title = document.createElement("strong");
    title.textContent = entry.title || "未命名";
    const account = document.createElement("span");
    account.textContent = entry.username || "無帳號";
    choose.append(title, account);
    if (crossSite) {
      const site = document.createElement("span");
      site.textContent = entry.site;
      choose.append(site);
    }
    choose.title = crossSite ? "核對填入網站" : "填入帳號與密碼";
    choose.onclick = () => crossSite ? review(entry) : fill(entry);
    row.append(choose);
    if (writable && !crossSite) {
      const update = document.createElement("button");
      update.className = "update";
      update.textContent = "更新";
      update.onclick = () => startEdit(entry);
      row.append(update);
    }
    list.append(row);
  }
  if (!list.childElementCount) list.textContent = "沒有符合的項目，請調整搜尋文字。";
}

function startEdit(entry) {
  if (crossSite || $("search").value.trim()) return;
  if (entry && (!entries.includes(entry) || Date.now() >= until)) return expired();
  send("forget");
  edit(entry);
  $("username").focus();
}

function draft() {
  return {id: editId, title: $("title").value, username: $("username").value, password: $("password").value};
}

$("connect").onclick = () => {
  clear();
  session = undefined;
  return request("connect");
};
function lookup() {
  clearTimeout(debounce);
  if (composing || !panelVisible() || !valid || !session) return;
  if (busy) { queued = true; return; }
  queued = false;
  const query = $("search").value.trim();
  clear(true);
  return query ? request("search", {query}) : request("find");
}

function changed(event) {
  revision++;
  clear(true);
  controls();
  notice("");
  if (!composing && !event?.isComposing) debounce = setTimeout(lookup, 300);
}
$("find").onclick = lookup;
$("search").oncompositionstart = () => { composing = true; changed(); };
$("search").oncompositionend = () => { composing = false; changed(); };
$("search").oninput = changed;
$("search").onkeydown = event => {
  if (event.key === "Enter" && !composing && !event.isComposing && event.keyCode !== 229) {
    event.preventDefault();
    lookup();
  }
};
$("back").onclick = () => {
  const index = entries.indexOf(selected);
  closeReview();
  $("results").hidden = false;
  notice("已取消，請選取帳號或繼續搜尋。");
  $("list").children[index]?.children[0].focus();
};
$("confirm").onclick = () => fill(selected);
$("add").onclick = () => startEdit();
$("cancel").onclick = () => { send("forget"); clear(); notice("已取消。"); };
$("show").onchange = () => { $("password").type = $("show").checked ? "text" : "password"; };
$("generate").onclick = () => request("generate", {draft: draft()});
$("editor").onsubmit = event => {
  event.preventDefault();
  return request("save", {draft: draft()});
};

(async () => {
  controls();
  // Firefox 可能在使用者展開前預載面板。
  if (!panelVisible()) await new Promise(resolve => {
    function shown() {
      if (!panelVisible()) return;
      document.removeEventListener("visibilitychange", shown);
      window.removeEventListener("focus", shown);
      resolve();
    }
    document.addEventListener("visibilitychange", shown);
    window.addEventListener("focus", shown);
  });
  let tab;
  try {
    [tab] = await browser.tabs.query({active: true, currentWindow: true});
    tabId = tab.id;
    const url = new URL(tab.url);
    if (url.protocol !== "https:" || url.username || url.password) throw new Error();
    origin = url.origin;
    $("origin").textContent = origin;
    // 隔離環境的識別碼不含帳密，同網址重新載入也會更換。
    const [frame] = await browser.scripting.executeScript({
      target: {tabId}, func: () => globalThis.baseFirefoxPage ??= crypto.randomUUID()
    });
    page = frame.result;
    if (!page) throw new Error();
    if (await request("open") && panelVisible()) await request("find");
  } catch {
    valid = false;
    controls();
    // 只在無法存取頁面時診斷權限，已有個別授權的分頁仍可正常使用。
    if ((!tab?.url || origin) && !await browser.permissions.contains({origins: ["https://*/*"]}).catch(() => true)) {
      notice("請在 Firefox 的「附加元件與佈景主題」開啟「baseKeepass 連線助手」的權限，允許存取所有網站，再回 HTTPS 登入頁點鎖頭。", true);
    } else {
      notice("請切換到 HTTPS 登入頁，再點工具列的鎖頭圖示。", true);
    }
  }
})();
