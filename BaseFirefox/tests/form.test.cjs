const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const vm = require("node:vm");
const test = require("node:test");
const source = readFileSync(join(__dirname, "../firefox-extension/panel.js"), "utf8");
const origin = "https://example.org";
function page() {
  const form = { action: origin, elements: [], id: "login" };
  const inputs = [];
  class Input {
    constructor(type, autocomplete = "", owner = form) {
      Object.assign(this, {type, autocomplete, form: owner, name: "", id: ""});
      this.value = "";
      inputs.push(this);
      owner?.elements.push(this);
    }
    set value(text) { this.text = text; }
    get value() { return this.text; }
    dispatchEvent(event) { if (event.type === "input") this.oninput?.(); }
    hasAttribute(name) { return name === "formaction" && !!this.formAction; }
    getAttribute(name) { return name === "autocomplete" ? this.rawAutocomplete : null; }
    compareDocumentPosition() { return 4; }
    checkVisibility() { return !this.hidden; }
    closest() { return this.concealed; }
    matches() { return !!this.disabled; }
    getBoundingClientRect() { return {width:100,height:20,top:1,left:1,right:101,bottom:21}; }
  }
  const account = new Input("text","email");
  const code = new Input("text","one-time-code");
  const password = new Input("password","current-password");
  const doc = {querySelectorAll: selector => selector === "input" ? inputs : inputs.filter(f => f.type === "password")};
  const window = {innerWidth: 800, innerHeight: 600};
  const context = {
    window, top:window, location:new URL(origin), document:doc, HTMLInputElement:Input, URL, baseFirefoxPage: "first",
    Date: {now: () => 1000}, Event, Node:{DOCUMENT_POSITION_FOLLOWING:4}
  };
  const fill = vm.runInNewContext(source.slice(source.indexOf("function fillForm("),
    source.indexOf("async function fill(")) + "\nfillForm", context);
  return { form, account, code, password, Input, context,
    fill: (site = origin, page = "first", until = 31000, username = "demo", auto = true) =>
      fill(site, username, "dummy", page, until, auto) };
}

test("只填入同源登入欄位，保留驗證碼欄", () => {
  const p = page();
  assert.notEqual(p.fill(origin + ":444"), true);
  assert.notEqual(p.fill(origin, "other"), true);
  assert.notEqual(p.fill(origin, "first", 1000), true);
  assert.equal(p.fill(), true);
  assert.equal(p.account.value, "demo");
  assert.equal(p.password.value, "dummy");
  assert.equal(p.code.value, "");
});

test("Cloudflare 類型的登入頁可填帳密，顯示密碼、勾選與送出按鈕維持原樣", () => {
  const p = page();
  p.context.location = new URL(origin + "/login");
  p.form.id = p.form.name = "login-form";
  p.account.id = p.account.name = p.account.type = "email";
  p.password.id = p.password.name = "password";
  p.code.hidden = true;
  const show = new p.Input("button");
  const remember = new p.Input("checkbox");
  const submit = new p.Input("submit");
  submit.name = "login-submit-button";
  assert.equal(p.fill(origin, "first", 31000, "demo@example.org"), true);
  assert.equal(p.account.value, "demo@example.org");
  assert.equal(p.password.value, "dummy");
  assert.equal(show.value + remember.value + submit.value, "");
});

test("網頁重建密碼欄時先停止，使用者重點後才填入新欄位", () => {
  const p = page();
  let replacement;
  p.account.oninput = () => {
    p.password.hidden = true;
    replacement = new p.Input("password", "current-password");
  };
  assert.equal(p.fill(), "changed");
  assert.equal(replacement.value + p.password.value, "");
  assert.equal(p.fill(), true);
  assert.equal(replacement.value, "dummy");
  assert.equal(p.password.value, "");
});

test("略過不同帳號的唯讀欄位", () => {
  const p = page();
  p.account.readOnly = true;
  p.account.value = "different";
  assert.notEqual(p.fill(), true);
  assert.equal(p.password.value, "");
});

test("帳號輸入引發欄位或目的地變更時重新檢查", () => {
  for (const change of [
    p => p.context.Date.now = () => 31000,
    p => p.context.document.hidden = true,
    p => p.context.baseFirefoxPage = "other",
    p => p.form.action = "https://other.invalid",
    p => new p.Input("submit", "").formAction = "https://other.invalid",
    p => new p.Input("password", "new-password"),
    p => p.password.autocomplete = "section-id new-password",
    p => p.password.autocomplete = "one-time-code",
    p => p.account.value = "different"
  ]) {
    const p = page();
    p.account.oninput = () => change(p);
    assert.notEqual(p.fill(), true);
    assert.equal(p.password.value, "");
  }
});
test("分步登入只先填帳號，動態出現的密碼欄須再點一次", () => {
  const p = page();
  p.password.hidden = true;
  p.account.autocomplete = "off";
  p.account.name = "login-email";
  p.account.oninput = () => { p.password.hidden = false; };
  assert.equal(p.fill(), "account");
  assert.equal(p.account.value, "demo");
  assert.equal(p.password.value, "");
  assert.equal(p.fill(), true);
  assert.equal(p.password.value, "dummy");
});

test("可見登入表單旁另有搜尋、註冊或隱藏的密碼欄，不會選錯", () => {
  for (const name of ["emailAddress", "user_email", "login-email", "username", "userNameInput"]) {
    const p = page();
    p.account.autocomplete = "";
    p.account.name = name;
    const other = {action: origin, elements: [], id: "signup"};
    const signup = new p.Input("email", "email", other);
    const otherSecret = new p.Input("password", "new-password", other);
    new p.Input("text", "", null);
    new p.Input("password").hidden = true;
    assert.equal(p.fill(), true);
    assert.equal(p.account.value, "demo");
    assert.equal(p.password.value, "dummy");
    assert.equal(signup.value + otherSecret.value, "");
  }
});

test("無明確登入用途、註冊重設、驗證碼、非同站或不唯一的欄位都不寫入", () => {
  for (const change of [
    p => { p.password.hidden = true; p.form.id = "news"; },
    p => { p.password.hidden = true; p.account.name = "otp"; },
    p => { p.password.hidden = true; p.account.concealed = true; },
    p => { p.password.hidden = true; p.form.action = "https://other.invalid"; },
    p => p.form.id = "sign-up",
    p => p.form.action = origin + "/reset-password",
    p => p.context.location = new URL(origin + "/register"),
    p => p.password.name = "verification-code",
    p => p.password.autocomplete = "new-password",
    p => p.password.autocomplete = "one-time-code",
    p => new p.Input("password", "current-password", {action: origin, elements: []}),
    p => new p.Input("email", "email"),
    p => p.account.autocomplete = "one-time-code"
  ]) {
    const p = page();
    change(p);
    assert.notEqual(p.fill(), true, change.toString());
    assert.equal(p.account.value + p.password.value, "", change.toString());
  }
});

test("密碼步驟允許單一目前密碼欄，帳號不一致時不得寫密碼", () => {
  const p = page();
  p.account.hidden = true;
  p.code.hidden = true;
  assert.equal(p.fill(), true);
  assert.equal(p.account.value, "");
  assert.equal(p.password.value, "dummy");
  const second = page();
  second.account.hidden = true;
  second.code.hidden = true;
  second.account.value = "another";
  assert.notEqual(second.fill(), true);
  assert.equal(second.password.value, "");
});

test("單一密碼欄仍要有登入用途，拒絕驗證碼、PIN 與用途不明的表單", () => {
  for (const [id, name] of [["otp", "code"], ["login", "pin_code"], ["login", "pinCode"],
      ["login", "code"], ["otp", "password"], ["upload", "zip-password"]]) {
    const p = page();
    p.account.hidden = p.code.hidden = true;
    p.password.autocomplete = "";
    p.password.name = name;
    p.form.id = id;
    p.form.action = origin + "/" + id;
    assert.notEqual(p.fill(), true, name);
    assert.equal(p.password.value, "");
  }
});

test("Firefox 未反映 autocomplete 屬性時仍辨識驗證碼，拒絕新密碼或被遮蔽的表單目的地", () => {
  const p = page();
  p.account.type = "email";
  p.code.autocomplete = "";
  p.code.name = "code";
  p.code.rawAutocomplete = "one-time-code";
  assert.equal(p.fill(), true);
  assert.equal(p.code.value, "");
  for (const change of [
    q => { q.password.autocomplete = ""; q.password.rawAutocomplete = "new-password"; },
    q => { q.password.autocomplete = ""; q.password.rawAutocomplete = "one-time-code"; },
    q => q.form.action = new q.Input("hidden")
  ]) {
    const q = page();
    change(q);
    assert.notEqual(q.fill(), true);
    assert.equal(q.account.value + q.password.value, "");
  }
});

test("自動填入不得覆蓋不同帳號，使用者確認後可點選取代可編輯欄位", () => {
  const p = page();
  p.account.value = "other";
  assert.equal(p.fill(), "mismatch");
  assert.equal(p.account.value, "other");
  assert.equal(p.password.value, "");
  assert.equal(p.fill(origin, "first", 31000, "demo", false), true);
});
