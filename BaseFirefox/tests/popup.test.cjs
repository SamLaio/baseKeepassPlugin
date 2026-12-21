const assert = require("node:assert/strict");
const {readFileSync} = require("node:fs");
const {join} = require("node:path");
const vm = require("node:vm");
const test = require("node:test");
const source = name => readFileSync(join(__dirname, "../firefox-extension", name), "utf8");
const tick = () => new Promise(resolve => setImmediate(resolve));
const origin = "https://example.org";
const login = {id: "1", title: "測試", username: "Alice", password: "dummy", manualOnly: false};

const pair = [login, {id: "2", title: "私人", username: "Bob", password: "dummy2"}];
const summary = {id: "token", title: "論壇", username: "Alice", site: "http://www07.example.org", manualOnly: true};

function fixture() {
  const tab = {id: 7, url: origin, active: true};
  const state = {status: "ok", session: "first", write: true};
  const outcomes = [];
  const calls = [], updates = [], removals = [], timers = new Map();
  let time = 0, receive, approve, page, suspend;
  const clock = {
    Date: {now: () => time},
    setTimeout: (fn, delay) => { timers.set(fn, time + delay); return fn; },
    clearTimeout: fn => timers.delete(fn)
  };
  function advance(ms) {
    time += ms;
    for (const [fn, deadline] of timers) {
      if (deadline <= time) { timers.delete(fn); fn(); }
    }
  }
  const runtime = {
    id: "test", getURL: path => "moz-extension://test/" + path,
    onMessage: {addListener: listener => { receive = listener; }},
    onSuspend: {addListener: listener => { suspend = listener; }},
    sendNativeMessage: async (name, message) => {
      calls.push({...message});
      if (message.op === "status") return state.status === "ok" ? {...state} : {status: state.status};
      return new Promise(resolve => { approve = resolve; });
    },
    sendMessage: message => receive(structuredClone(message), {id: runtime.id, url: runtime.getURL("panel.html")})
  };
  const browser = {
    runtime,
    permissions: {contains: async ({origins}) => {
      assert.deepEqual([...origins], ["https://*/*"]);
      return state.granted !== false;
    }},
    action: {setBadgeText: async ({text}) => { tab.badge = text; }},
    tabs: {
      query: async () => [tab], get: async () => tab,
      onUpdated: {addListener: fn => updates.push(fn)},
      onRemoved: {addListener: fn => removals.push(fn)}
    },
    scripting: {
      executeScript: async ({func, args}) => {
        if (args) { calls.push({op: "fill", args}); return [{result: outcomes.shift() ?? true}]; }
        return [{result: vm.runInNewContext("(" + func + ")()", page)}];
      }
    }
  };
  function restart() {
    timers.clear();
    updates.length = removals.length = 0;
    vm.runInNewContext(source("background.js"), {browser, URL, ...clock});
  }
  restart();
  page = {crypto, baseFirefoxPage: "page"};
  async function popup(preload = false) {
    const dom = {};
    function element() {
      return {
        classList: {toggle() {}}, value: "", hidden: true, children: [],
        append(...items) { this.children.push(...items); },
        get childElementCount() { return this.children.length; },
        replaceChildren() { this.children = []; },
        focus() {}, click() { if (!this.disabled) return this.onclick(); },
        reset() { for (const id of ["title", "username", "password"]) document.getElementById(id).value = ""; }
      };
    }
    const window = new EventTarget();
    const document = Object.assign(new EventTarget(), {
      hidden: preload, hasFocus: () => !document.hidden,
      getElementById: id => dom[id] ??= element(), createElement: element,
      querySelectorAll: () => Object.values(dom)
    });
    for (const [, id] of source("panel.html").matchAll(/id="(\w+)"/g)) document.getElementById(id);
    const ready = vm.runInNewContext(source("panel.js"), {window, document, browser, URL, ...clock});
    await tick();
    return {dom, ready, close: () => { document.hidden = true; }, show: () => {
      document.hidden = false;
      document.dispatchEvent(new Event("visibilitychange"));
    }};
  }
  return {
    popup, calls, tab, state, advance, outcomes, approve: result => approve(result),
    restart, suspend: () => suspend?.(),
    backgroundFind: () => runtime.sendMessage({op: "find", tabId: tab.id, page: page.baseFirefoxPage, origin, session: state.session}),
    autoFill: until => runtime.sendMessage({op: "fill", tabId: tab.id, page: page.baseFirefoxPage,
      origin, session: state.session, index: 0, auto: true, until}),
    confirm: id => runtime.sendMessage({op: "confirm", tabId: tab.id, page: page.baseFirefoxPage,
      origin, session: state.session, id, index: 0, until: 30000}),
    reload: () => { page = {crypto}; },
    navigate: () => updates.forEach(fn => fn(tab.id, {status: "loading"})),
    remove: () => removals.forEach(fn => fn(tab.id))
  };
}

async function find(f) {
  const {dom, ready} = await f.popup();
  f.approve({status: "ok", entries: pair});
  await ready;
  return dom;
}

test("安裝時宣告網站權限，缺少存取時引導開啟，限使用者展開的 HTTPS 分頁", async () => {
  const manifest = JSON.parse(source("manifest.json"));
  assert.deepEqual(manifest.host_permissions, ["http://*/*", "https://*/*"]);
  assert.deepEqual(manifest.permissions, ["scripting", "nativeMessaging"]);
  assert.equal(manifest.content_scripts, undefined);
  const f = fixture();
  f.state.granted = false;
  f.tab.url = undefined;
  assert.match((await f.popup()).dom.status.textContent, /所有網站/);
  f.tab.url = "http://example.org";
  assert.match((await f.popup()).dom.status.textContent, /HTTPS/);
  assert.equal(f.calls.length, 0);
  f.tab.url = origin + "/login?private=1";
  await find(f);
  assert.deepEqual(f.calls.find(c => c.op === "find"), {op: "find", origin, session: "first"});
});

test("預載不連線，展開後自動查詢一次，關閉後核准要等重開才自動填入單筆", async () => {
  const f = fixture();
  const first = await f.popup(true);
  assert.deepEqual(f.calls, []);
  first.show();
  await tick();
  assert.deepEqual(f.calls.map(c => c.op), ["status", "find"]);
  first.close();
  f.approve({status: "ok", entries: [login]});
  await first.ready;
  assert.equal(f.tab.badge, "✓");
  assert.equal(f.calls.some(c => c.op === "fill"), false);
  const next = await f.popup();
  await next.ready;
  assert.deepEqual([...f.calls.at(-1).args].slice(0, 3), [origin, "Alice", "dummy"]);
  assert.equal(f.calls.filter(c => c.op === "find").length, 1);
  assert.equal(next.dom.list.childElementCount, 0);
  assert.match(next.dom.status.textContent, /已填入/);
  await f.popup();
  assert.equal(f.calls.filter(c => c.op === "find").length, 2);
});

test("Kee 禁止、舊版缺欄或 manualOnly 格式錯誤時，面板與背景只允許手動填入", async () => {
  for (const manualOnly of [true, undefined, null, 0, "", "false", {}]) {
    const f = fixture();
    const {dom, ready} = await f.popup();
    const entry = {...login, manualOnly};
    if (manualOnly === undefined) delete entry.manualOnly;
    f.approve({status: "ok", entries: [entry]});
    await ready;
    assert.deepEqual(f.calls.map(c => c.op), ["status", "find", "status"]);
    assert.equal(dom.list.childElementCount, 1);
    const blocked = await f.autoFill(30000);
    assert.equal(blocked.status, "skipped");
    assert.equal(blocked.entry, undefined);
    await dom.list.children[0].children[0].click();
    assert.equal(f.calls.at(-1).op, "fill");
    assert.equal(f.calls.at(-1).args.at(-1), false);
    assert.equal(dom.list.childElementCount, 0);
  }
});

test("單筆自動填入失敗保留結果，重開不反覆嘗試，手動再點不需重查", async () => {
  const f = fixture();
  f.outcomes.push("missing", "account");
  const {dom, ready} = await f.popup();
  f.approve({status: "ok", entries: [login]});
  await ready;
  assert.match(dom.status.textContent, /找不到可見/);
  assert.equal(dom.list.childElementCount, 1);
  const next = await f.popup();
  assert.equal(f.calls.filter(c => c.op === "fill").length, 1);
  const row = next.dom.list.children[0].children[0];
  await row.click();
  assert.match(next.dom.status.textContent, /已填入帳號/);
  await next.dom.list.children[0].children[0].click();
  assert.equal(next.dom.list.childElementCount, 0);
  assert.match(next.dom.status.textContent, /已填入，/);
  assert.equal(f.calls.filter(c => c.op === "find").length, 1);
});

test("分步登入重開後只保留已選帳號，須再點該筆才填密碼", async () => {
  const f = fixture();
  f.outcomes.push("account");
  const dom = await find(f);
  await dom.list.children[1].children[0].click();
  assert.equal(dom.list.childElementCount, 1);
  const next = await f.popup();
  assert.equal(next.dom.list.childElementCount, 1);
  assert.equal(f.calls.filter(c => c.op === "fill").length, 1);
  await next.dom.list.children[0].children[0].click();
  assert.deepEqual([...f.calls.at(-1).args].slice(0, 3), [origin, "Bob", "dummy2"]);
  assert.equal(f.calls.filter(c => c.op === "find").length, 1);
});

test("等候查詢重開不重送，手動輸入後 Enter 只送一次跨站搜尋", async () => {
  const f = fixture();
  const first = await f.popup();
  assert.equal(f.tab.badge, "…");
  first.close();
  const next = await f.popup();
  assert.equal(next.dom.find.disabled, true);
  assert.match(next.dom.status.textContent, /正在查詢/);
  f.approve({status: "ok", entries: pair});
  await next.ready;
  assert.equal(f.tab.badge, "");
  assert.equal(next.dom.list.childElementCount, 2);
  next.dom.search.value = "測試 al";
  next.dom.search.oninput();
  next.dom.search.onkeydown({key: "Enter", preventDefault() {}});
  await tick();
  assert.deepEqual(f.calls.at(-1), {op: "search", query: "測試 al", origin, session: "first"});
  f.approve({status: "ok", entries: [{...summary, title: "測試"}]});
  await tick();
  f.advance(300);
  await tick();
  assert.equal(f.calls.filter(m => m.op === "search").length, 1);
  assert.equal(next.dom.list.childElementCount, 1);
  assert.equal(f.calls.filter(m => m.op === "find").length, 1);
  assert.equal(f.calls.filter(m => m.op === "fill").length, 0);
  const [row] = next.dom.list.children;
  assert.equal(row.children[0].children[1].textContent, "Alice");
  await row.children[0].click();
  assert.equal(next.dom.review.hidden, false);
  assert.equal(f.calls.some(c => c.op === "confirm" || c.op === "fill"), false);
});

test("查詢期間不要求逐站授權，查無符合、舊版空回覆、拒絕及失聯分開顯示", async () => {
  for (const [response, expected] of [
    [{status: "empty", noMatch: true}, /沒有相符/],
    [{status: "empty"}, /舊版/],
    [{status: "denied"}, /未獲核准/],
    [{status: "offline"}, /解鎖/],
    [{status: "changed"}, /資料庫已變更/]
  ]) {
    const f = fixture();
    const {dom, ready} = await f.popup();
    assert.match(dom.status.textContent, /正在查詢/);
    f.approve(response);
    await ready;
    assert.match(dom.status.textContent, expected);
    if (response.status === "empty") assert.doesNotMatch(dom.status.textContent, /核准|拒絕/);
    assert.equal(dom.list.childElementCount, 0);
    if (response.noMatch) {
      await f.popup();
      assert.equal(f.calls.filter(m => m.op === "find").length, 2);
    }
  }
});

test("拒絕後重開不自動重送，搜尋組字不送出，可手動再查", async () => {
  const f = fixture();
  const first = await f.popup();
  f.approve({status: "denied"});
  await first.ready;
  const {dom} = await f.popup();
  assert.match(dom.status.textContent, /未獲核准/);
  dom.search.oncompositionstart();
  dom.search.value = "測試";
  dom.search.oninput({isComposing: true});
  dom.search.onkeydown({key: "Enter", isComposing: true});
  f.advance(600);
  await tick();
  assert.equal(f.calls.some(c => c.op === "search"), false);
  dom.search.oncompositionend();
  f.advance(299);
  await tick();
  assert.equal(f.calls.some(c => c.op === "search"), false);
  f.advance(1);
  await tick();
  assert.deepEqual(f.calls.at(-1), {op: "search", query: "測試", origin, session: "first"});
  f.approve({status: "ok", entries: [{...summary, title: "測試"}]});
  await tick();
  assert.equal(dom.search.value, "測試");
  assert.equal(dom.list.childElementCount, 1);
  assert.equal(f.calls.some(c => c.op === "fill"), false);
});

test("標題與帳號不含搜尋字仍可透過舊 HTTP 主機命中，只有核對後才可填入新 HTTPS 主機", async () => {
  const f = fixture();
  f.tab.url = "https://www53.example.org";
  const {dom, ready} = await f.popup();
  f.approve({status: "empty", noMatch: true});
  await ready;
  dom.search.value = " example ";
  const done = dom.find.click();
  await tick();
  assert.deepEqual(f.calls.at(-1), {op: "search", query: "example", origin: f.tab.url, session: "first"});
  f.approve({status: "ok", entries: [{...summary, manualOnly: false}]});
  await done;
  assert.equal(dom.search.value, " example ");
  assert.equal(dom.list.childElementCount, 1);
  assert.equal(dom.add.disabled, true);
  const row = dom.list.children[0];
  assert.equal(row.childElementCount, 1);
  row.children[0].click();
  assert.equal(dom.source.textContent, summary.site);
  assert.equal(dom.destination.textContent, f.tab.url);
  assert.equal(dom.account.textContent, summary.username);
  dom.back.click();
  assert.equal(dom.review.hidden, true);
  assert.equal(dom.results.hidden, false);
  row.children[0].click();
  assert.equal(f.calls.some(c => c.op === "confirm" || c.op === "fill"), false);
  const filled = dom.confirm.click();
  await tick();
  assert.deepEqual(f.calls.at(-1), {op: "confirm", id: summary.id, origin: f.tab.url, session: "first"});
  f.approve({status: "ok", entry: login});
  await filled;
  assert.deepEqual([...f.calls.at(-1).args], [f.tab.url, "Alice", "dummy", "page", 30000, false]);
  assert.equal(dom.list.childElementCount, 0);
  assert.equal(dom.source.textContent, "");
  assert.equal((await f.popup()).dom.list.childElementCount, 0);
  assert.equal(f.calls.at(-1).op, "find");
});

test("查詢中改字只顯示最後一次輸入，不重寫游標、不自動填入過期回覆，清空後恢復本站", async () => {
  const f = fixture();
  const {dom, ready} = await f.popup();
  function type(query) {
    assert.equal(dom.search.disabled, false);
    dom.search.value = query;
    dom.search.oninput();
    f.advance(300);
  }
  type("舊");
  f.approve({status: "ok", entries: [login]});
  await ready;
  await tick();
  assert.equal(f.calls.at(-1).query, "舊");
  type("新");
  f.approve({status: "ok", entries: [summary]});
  await tick();
  assert.equal(dom.list.childElementCount, 0);
  assert.equal(f.calls.at(-1).query, "新");
  f.approve({status: "empty", noMatch: true});
  await tick();
  assert.match(dom.status.textContent, /換個關鍵字/);
  type("新字");
  let writes = 0;
  Object.defineProperty(dom.search, "value", {get: () => "新字", set: () => writes++, configurable: true});
  await tick();
  f.approve({status: "ok", entries: [summary], truncated: true});
  await tick();
  assert.equal(writes, 0);
  assert.match(dom.status.textContent, /50/);
  assert.equal(dom.list.childElementCount, 1);
  Object.defineProperty(dom.search, "value", {value: "新字", writable: true});
  type("");
  await tick();
  assert.equal(f.calls.at(-1).op, "find");
  f.approve({status: "ok", entries: pair});
  await tick();
  assert.equal(dom.list.childElementCount, 2);
  assert.equal(dom.add.disabled, false);
  assert.equal(f.calls.some(c => c.op === "confirm" || c.op === "fill"), false);
});

async function search(f) {
  const dom = await find(f);
  dom.search.value = "example";
  const done = dom.find.click();
  await tick();
  f.approve({status: "ok", entries: [summary]});
  await done;
  dom.list.children[0].children[0].click();
  return dom;
}

test("跨站結果不能直接填入、冒用其他代碼或重複使用，失效後可重新搜尋", async () => {
  const f = fixture();
  const dom = await search(f);
  assert.equal((await f.autoFill(30000)).entry, undefined);
  assert.equal((await f.confirm("other")).entry, undefined);
  assert.equal(f.calls.some(c => c.op === "confirm"), false);
  const confirmation = dom.confirm.click();
  await tick();
  f.approve({status: "denied"});
  await confirmation;
  assert.match(dom.status.textContent, /重新搜尋/);
  assert.equal(dom.search.value, "example");
  assert.equal((await f.confirm(summary.id)).entry, undefined);
  assert.equal(f.calls.filter(c => c.op === "confirm").length, 1);
  const done = dom.find.click();
  await tick();
  assert.equal(f.calls.at(-1).op, "search");
  f.approve({status: "invalid"});
  await done;
  assert.match(dom.status.textContent, /更新 baseKeepass/);
});

test("跨站摘要必須能明確核對來源，拒絕空值、路徑或不明協定", async () => {
  const f = fixture();
  const dom = await find(f);
  dom.search.value = "example";
  for (const site of ["", "https://example.org/login", "ftp://example.org", "https://user@example.org"]) {
    const done = dom.find.click();
    await tick();
    f.approve({status: "ok", entries: [{...summary, site}]});
    await done;
    assert.equal(dom.list.childElementCount, 0);
    assert.match(dom.status.textContent, /未獲核准/);
  }
});

test("跨站確認前後，過期、關閉、切換分頁、重新載入或切庫都不可填入", async () => {
  for (const late of [false, true]) {
    for (const invalidate of [
      f => f.advance(30000), f => { f.state.session = "new"; },
      f => { f.tab.active = false; }, f => f.reload(), f => f.navigate(), f => f.remove()
    ]) {
      const f = fixture();
      const dom = await search(f);
      if (!late) invalidate(f);
      const done = dom.confirm.click();
      await tick();
      if (late) {
        assert.equal(f.calls.at(-1).op, "confirm");
        invalidate(f);
        f.approve({status: "ok", entry: login});
      } else {
        assert.equal(f.calls.some(c => c.op === "confirm"), false);
      }
      await done;
      assert.equal(f.calls.some(c => c.op === "fill"), false);
    }
  }
});

test("重開不延長 30 秒期限，切庫或權限失效時舊項目不能填入", async () => {
  for (const invalidate of [
    f => f.advance(1000), f => { f.state.session = "new"; },
    f => { f.tab.url = undefined; }, f => { f.tab.url = "https://example.org:444"; },
    f => f.navigate(), f => f.remove(), f => f.reload()
  ]) {
    const f = fixture();
    await find(f);
    f.advance(29000);
    const {dom} = await f.popup();
    const button = dom.list.children[0].children[0];
    invalidate(f);
    await button.click();
    assert.ok(!f.calls.some(call => call.op === "fill"));
    assert.equal((await f.popup()).dom.list.childElementCount, 0);
  }
});

test("切分頁不交付結果，回到原分頁可取回，導覽後遲到的結果作廢", async () => {
  for (const navigate of [false, true]) {
    const f = fixture();
    const {dom, ready: done} = await f.popup();
    if (navigate) f.navigate();
    f.tab.active = false;
    f.approve({status: "ok", entries: pair});
    await done;
    assert.equal(dom.list.childElementCount, 0);
    f.tab.active = true;
    f.tab.id = 8;
    const other = await f.popup();
    assert.equal(other.dom.list.childElementCount, 0);
    f.approve({status: "empty"});
    await other.ready;
    f.tab.id = 7;
    assert.equal((await f.popup()).dom.list.childElementCount, navigate ? 0 : 2);
  }
});

test("更新時只傳送產生要求，重開復原草稿與儲存結果，拒絕可重試", async () => {
  const f = fixture();
  const dom = await find(f);
  dom.list.children[0].children[1].click();
  dom.username.value = "新帳號";
  const done = dom.generate.click();
  await tick();
  assert.match(dom.status.textContent, /核准/);
  assert.deepEqual(f.calls.at(-1), {op: "generate", origin, session: "first"});
  f.approve({status: "ok", password: "generated"});
  await done;
  for (const status of ["denied", "ok"]) {
    const form = (await f.popup()).dom;
    assert.equal(form.title.readOnly, true);
    assert.equal(form.username.value, "新帳號");
    assert.equal(form.password.value, "generated");
    const saved = form.editor.onsubmit({preventDefault() {}});
    await tick();
    assert.match(form.status.textContent, /核准/);
    assert.equal(f.calls.at(-1).id, "1");
    f.approve({status});
    await saved;
  }
  const final = (await f.popup()).dom;
  assert.equal(final.editor.hidden, true);
  assert.equal(final.password.value, "");
  assert.match(final.status.textContent, /已儲存/);
});

test("失去寫入權限後不得復原密碼，非 HTTPS 不連線，離線可重試", async () => {
  const f = fixture();
  f.tab.url = "about:blank";
  assert.match((await f.popup()).dom.status.textContent, /HTTPS/);
  assert.equal(f.calls.length, 0);
  f.tab.url = origin;
  f.state.status = "offline";
  const {dom} = await f.popup();
  assert.equal(dom.find.disabled, true);
  f.state.status = "ok";
  await dom.connect.click();
  dom.add.click();
  const done = dom.generate.click();
  await tick();
  f.state.write = false;
  f.approve({status: "ok", password: "generated"});
  await done;
  assert.equal(dom.password.value, "");
  assert.equal(dom.add.disabled, true);
  assert.equal(dom.find.disabled, false);
  assert.equal((await f.popup()).dom.editor.hidden, true);
});

test("面板已關閉時徽章只顯示操作狀態，重開或到期後清除", async () => {
  for (const status of ["ok", "empty"]) {
    const f = fixture();
    const done = f.backgroundFind();
    await tick();
    f.approve(status === "ok" ? {status, entries: [login]} : {status});
    const result = await done;
    assert.equal(f.tab.badge, status === "ok" ? "✓" : "!");
    if (status === "ok") {
      assert.equal(result.entries[0].password, undefined);
      f.advance(30000);
    } else {
      const {dom} = await f.popup();
      assert.equal(dom.find.disabled, false);
      assert.match(dom.status.textContent, /再查/);
    }
    assert.equal(f.tab.badge, "");
  }
});

for (const normal of [true, false]) {
  test(normal ? "事件頁回收時清除徽章" : "事件頁突然中斷後重開面板清除舊徽章", async () => {
    const f = fixture();
    const done = f.backgroundFind();
    await tick();
    f.approve({status: "ok", entries: [login]});
    await done;
    assert.equal(f.tab.badge, "✓");
    if (normal) f.suspend();
    f.restart();
    f.advance(32000);
    assert.equal(f.tab.badge, normal ? "" : "✓");
    assert.equal((await f.popup()).dom.list.childElementCount, 0);
    assert.equal(f.tab.badge, "…");
    assert.equal(f.calls.filter(m => m.op === "find").length, 2);
  });
}

test("另一分頁等候核准時不占用原生通道，仍能回原分頁取回結果", async () => {
  const f = fixture();
  const done = f.backgroundFind();
  await tick();
  f.tab.id = 8;
  f.state.status = "offline";
  const {dom} = await f.popup();
  f.tab.id = 7;
  f.state.status = "ok";
  f.approve({status: "ok", entries: pair});
  assert.equal((await done).status, "ok");
  assert.deepEqual(f.calls.map(c => c.op), ["find", "status"]);
  assert.match(dom.status.textContent, /其他要求/);
  assert.equal(dom.connect.disabled, false);
  assert.equal((await f.popup()).dom.list.childElementCount, 2);
  f.tab.id = 8;
  await dom.connect.click();
  assert.equal(dom.find.disabled, false);
  assert.equal(dom.list.childElementCount, 0);
});
