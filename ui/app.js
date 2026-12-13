// concord web UI. No build step, no framework. All text written by people or agents is set
// through textContent (never innerHTML): task text, notes and messages are untrusted.

const app = document.getElementById("app");
const state = { me: null };

// ---------- helpers ----------

async function api(method, path, body) {
  const res = await fetch(path, {
    method,
    credentials: "same-origin",
    headers: { "content-type": "application/json", "x-concord-ui": "1" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  let data = null;
  try { data = text ? JSON.parse(text) : null; } catch { data = text; }
  if (!res.ok) {
    const err = new Error((data && data.error && data.error.message) || `${res.status} ${res.statusText}`);
    err.status = res.status;
    err.data = data;
    throw err;
  }
  return data;
}

function h(tag, attrs, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === null || v === undefined || v === false) continue;
    if (k === "class") el.className = v;
    else if (k === "on") for (const [ev, fn] of Object.entries(v)) el.addEventListener(ev, fn);
    else if (k === "value") el.value = v;
    else if (k === "checked") el.checked = Boolean(v);
    else el.setAttribute(k, v === true ? "" : String(v));
  }
  for (const kid of kids.flat(Infinity)) {
    if (kid === null || kid === undefined || kid === false) continue;
    el.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
  }
  return el;
}

// replaceChildren() turns null into the text "null"; this drops empty slots first.
function fill(el, ...kids) {
  el.replaceChildren(...kids.flat(Infinity).filter((k) => k !== null && k !== undefined && k !== false));
}

const SVG = "http://www.w3.org/2000/svg";
function s(tag, attrs, ...kids) {
  const el = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs || {})) el.setAttribute(k, String(v));
  for (const kid of kids) el.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
  return el;
}

function icon(name, cls = "") {
  return s("svg", { class: `icon ${cls}`, "aria-hidden": "true" }, s("use", { href: `/ui/icons.svg#i-${name}` }));
}

// Brand marks from Simple Icons 16.39.0 (CC0). The trademarks belong to their owners.
const BRAND_ICONS = {"claudecode":{"c":"#D97757","d":"M21 10.5h3v3h-3v3h-1.5v3H18v-3h-1.5v3H15v-3H9v3H7.5v-3H6v3H4.5v-3H3v-3H0v-3h3v-6h18Zm-15 0h1.5v-3H6Zm10.5 0H18v-3h-1.5z"},"googlegemini":{"c":"#8E75B2","d":"M11.04 19.32Q12 21.51 12 24q0-2.49.93-4.68.96-2.19 2.58-3.81t3.81-2.55Q21.51 12 24 12q-2.49 0-4.68-.93a12.3 12.3 0 0 1-3.81-2.58 12.3 12.3 0 0 1-2.58-3.81Q12 2.49 12 0q0 2.49-.96 4.68-.93 2.19-2.55 3.81a12.3 12.3 0 0 1-3.81 2.58Q2.49 12 0 12q2.49 0 4.68.96 2.19.93 3.81 2.55t2.55 3.81"},"cursor":{"c":null,"d":"M11.503.131 1.891 5.678a.84.84 0 0 0-.42.726v11.188c0 .3.162.575.42.724l9.609 5.55a1 1 0 0 0 .998 0l9.61-5.55a.84.84 0 0 0 .42-.724V6.404a.84.84 0 0 0-.42-.726L12.497.131a1.01 1.01 0 0 0-.996 0M2.657 6.338h18.55c.263 0 .43.287.297.515L12.23 22.918c-.062.107-.229.064-.229-.06V12.335a.59.59 0 0 0-.295-.51l-9.11-5.257c-.109-.063-.064-.23.061-.23"},"githubcopilot":{"c":null,"d":"M23.922 16.997C23.061 18.492 18.063 22.02 12 22.02 5.937 22.02.939 18.492.078 16.997A.641.641 0 0 1 0 16.741v-2.869a.883.883 0 0 1 .053-.22c.372-.935 1.347-2.292 2.605-2.656.167-.429.414-1.055.644-1.517a10.098 10.098 0 0 1-.052-1.086c0-1.331.282-2.499 1.132-3.368.397-.406.89-.717 1.474-.952C7.255 2.937 9.248 1.98 11.978 1.98c2.731 0 4.767.957 6.166 2.093.584.235 1.077.546 1.474.952.85.869 1.132 2.037 1.132 3.368 0 .368-.014.733-.052 1.086.23.462.477 1.088.644 1.517 1.258.364 2.233 1.721 2.605 2.656a.841.841 0 0 1 .053.22v2.869a.641.641 0 0 1-.078.256Zm-11.75-5.992h-.344a4.359 4.359 0 0 1-.355.508c-.77.947-1.918 1.492-3.508 1.492-1.725 0-2.989-.359-3.782-1.259a2.137 2.137 0 0 1-.085-.104L4 11.746v6.585c1.435.779 4.514 2.179 8 2.179 3.486 0 6.565-1.4 8-2.179v-6.585l-.098-.104s-.033.045-.085.104c-.793.9-2.057 1.259-3.782 1.259-1.59 0-2.738-.545-3.508-1.492a4.359 4.359 0 0 1-.355-.508Zm2.328 3.25c.549 0 1 .451 1 1v2c0 .549-.451 1-1 1-.549 0-1-.451-1-1v-2c0-.549.451-1 1-1Zm-5 0c.549 0 1 .451 1 1v2c0 .549-.451 1-1 1-.549 0-1-.451-1-1v-2c0-.549.451-1 1-1Zm3.313-6.185c.136 1.057.403 1.913.878 2.497.442.544 1.134.938 2.344.938 1.573 0 2.292-.337 2.657-.751.384-.435.558-1.15.558-2.361 0-1.14-.243-1.847-.705-2.319-.477-.488-1.319-.862-2.824-1.025-1.487-.161-2.192.138-2.533.529-.269.307-.437.808-.438 1.578v.021c0 .265.021.562.063.893Zm-1.626 0c.042-.331.063-.628.063-.894v-.02c-.001-.77-.169-1.271-.438-1.578-.341-.391-1.046-.69-2.533-.529-1.505.163-2.347.537-2.824 1.025-.462.472-.705 1.179-.705 2.319 0 1.211.175 1.926.558 2.361.365.414 1.084.751 2.657.751 1.21 0 1.902-.394 2.344-.938.475-.584.742-1.44.878-2.497Z"},"windsurf":{"c":null,"d":"M23.55 5.067c-1.2038-.002-2.1806.973-2.1806 2.1765v4.8676c0 .972-.8035 1.7594-1.7597 1.7594-.568 0-1.1352-.286-1.4718-.7659l-4.9713-7.1003c-.4125-.5896-1.0837-.941-1.8103-.941-1.1334 0-2.1533.9635-2.1533 2.153v4.8957c0 .972-.7969 1.7594-1.7596 1.7594-.57 0-1.1363-.286-1.4728-.7658L.4076 5.1598C.2822 4.9798 0 5.0688 0 5.2882v4.2452c0 .2147.0656.4228.1884.599l5.4748 7.8183c.3234.462.8006.8052 1.3509.9298 1.3771.313 2.6446-.747 2.6446-2.0977v-4.893c0-.972.7875-1.7593 1.7596-1.7593h.003a1.798 1.798 0 0 1 1.4718.7658l4.9723 7.0994c.4135.5905 1.05.941 1.8093.941 1.1587 0 2.1515-.9645 2.1515-2.153v-4.8948c0-.972.7875-1.7594 1.7596-1.7594h.194a.22.22 0 0 0 .2204-.2202v-4.622a.22.22 0 0 0-.2203-.2203Z"},"qwen":{"c":"#6950EF","d":"M23.919 14.545 20.817 9.17l1.47-2.544a.56.56 0 0 0 0-.566l-1.633-2.83a.57.57 0 0 0-.49-.283h-6.207L12.487.402a.57.57 0 0 0-.49-.284H8.732a.56.56 0 0 0-.49.284L5.139 5.775h-2.94a.56.56 0 0 0-.49.284L.077 8.887a.56.56 0 0 0 0 .567L3.18 14.83l-1.47 2.545a.56.56 0 0 0 0 .566l1.634 2.83a.57.57 0 0 0 .49.283h6.205l1.47 2.545a.57.57 0 0 0 .49.284h3.266a.57.57 0 0 0 .49-.284l3.104-5.375h2.94a.57.57 0 0 0 .49-.283l1.634-2.828a.55.55 0 0 0-.004-.568M8.733.686l1.634 2.828-1.634 2.828H21.8L20.164 9.17H7.425L5.63 6.06Zm1.306 19.801-6.205-.002 1.634-2.83h3.265L2.201 6.344h3.267q3.182 5.517 6.367 11.032zm10.124-5.66L18.53 12l-6.532 11.315-1.634-2.83c2.129-3.673 4.25-7.351 6.373-11.028h3.592l3.102 5.374z"},"kimi":{"c":null,"d":"M21.765.351C22.998.351 24 1.353 24 2.586S22.998 4.82 21.765 4.82h-1.974c-.15 0-.26-.12-.26-.26V2.586A2.237 2.237 0 0 1 21.765.35M9.41 13.388l8.447-8.377c.16-.16.07-.471-.14-.471h-4.55s-.1.02-.14.06l-9.099 9.029c-.14.14-.35.02-.35-.21V4.81c0-.15-.1-.27-.221-.27H.22c-.12 0-.22.12-.22.27v18.57c0 .15.1.27.22.27h3.137c.12 0 .22-.12.22-.27v-3.79c0-.08.03-.16.08-.21l2.826-2.796c.07-.07.16-.08.241-.03l7.546 5.551a8.9 8.9 0 0 0 4.018 1.493c.12.01.23-.11.23-.27V19.76c0-.14-.08-.25-.19-.26a5.8 5.8 0 0 1-2.355-.942l-6.533-4.73c-.14-.09-.15-.32-.03-.441"},"opencode":{"c":null,"d":"M22 24H2V0h20zM17 4.8H7v14.4h10z"},"cline":{"c":null,"d":"m23.365 13.556-1.442-2.895V8.994c0-2.764-2.218-5.002-4.954-5.002h-2.464c.178-.367.276-.779.276-1.213A2.77 2.77 0 0 0 12.018 0a2.77 2.77 0 0 0-2.763 2.779c0 .434.098.846.276 1.213H7.067c-2.736 0-4.954 2.238-4.954 5.002v1.667L.64 13.549c-.149.29-.149.636 0 .927l1.472 2.855v1.667C2.113 21.762 4.33 24 7.067 24h9.902c2.736 0 4.954-2.238 4.954-5.002V17.33l1.44-2.865c.143-.286.143-.622.002-.91m-12.854 2.36a2.27 2.27 0 0 1-2.261 2.273 2.27 2.27 0 0 1-2.261-2.273v-4.042A2.27 2.27 0 0 1 8.249 9.6a2.267 2.267 0 0 1 2.262 2.274zm7.285 0a2.27 2.27 0 0 1-2.26 2.273 2.27 2.27 0 0 1-2.262-2.273v-4.042A2.267 2.267 0 0 1 15.535 9.6a2.267 2.267 0 0 1 2.261 2.274z"}};

// A tool's mark: a brand from BRAND_ICONS or a "lucide:<name>" icon.
function toolMark(iconId, size = 20) {
  if (!iconId || iconId.startsWith("lucide:")) {
    const el = icon((iconId || "lucide:bot").slice(7), "tool-mark");
    el.style.width = el.style.height = `${size}px`;
    return el;
  }
  const b = BRAND_ICONS[iconId];
  if (!b) return toolMark("lucide:bot", size);
  return s("svg", { class: "tool-mark", viewBox: "0 0 24 24", width: size, height: size, "aria-hidden": "true" },
    s("path", { d: b.d, fill: b.c || "currentColor" }));
}

function brandMark() {
  return s("svg", { class: "brand-mark", viewBox: "0 0 32 32", "aria-hidden": "true" },
    s("circle", { cx: 16, cy: 16, r: 13, fill: "none", stroke: "currentColor", "stroke-width": 2 }),
    s("circle", { cx: 16, cy: 16, r: 8, fill: "none", stroke: "currentColor", "stroke-width": 2 }),
    s("path", { d: "M12 16.5l3 3 5-6", fill: "none", stroke: "currentColor", "stroke-width": 2, "stroke-linecap": "round", "stroke-linejoin": "round" }));
}

const enc = encodeURIComponent;

function ago(iso) {
  if (!iso) return "never";
  const sec = (Date.now() - Date.parse(iso)) / 1000;
  if (sec < 60) return "just now";
  if (sec < 3600) return `${Math.round(sec / 60)} min ago`;
  if (sec < 86400) return `${Math.round(sec / 3600)} h ago`;
  return `${Math.round(sec / 86400)} d ago`;
}

function until(iso) {
  const sec = (Date.parse(iso) - Date.now()) / 1000;
  if (sec <= 0) return "due now";
  if (sec < 3600) return `in ${Math.ceil(sec / 60)} min`;
  if (sec < 86400) return `in ${Math.round(sec / 3600)} h`;
  return `in ${Math.round(sec / 86400)} d`;
}

// Agents get exact RFC 3339 times; people get "Nov 26, 10:41 (in 30 min)".
function humanTimes(text) {
  return text.replace(/\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?Z/g, (iso) => `${stamp(iso)} (${until(iso)})`);
}

function stamp(iso) {
  return iso ? new Date(iso).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) : "";
}

function dur(secs) {
  if (secs % 86400 === 0) return `${secs / 86400}d`;
  if (secs % 3600 === 0) return `${secs / 3600}h`;
  if (secs % 60 === 0) return `${secs / 60}m`;
  return `${secs}s`;
}

function toast(message, bad = false) {
  const t = h("div", { class: `toast${bad ? " bad" : ""}`, role: "status" }, message);
  document.body.append(t);
  setTimeout(() => t.remove(), 4200);
}

async function busy(btn, fn) {
  btn.disabled = true;
  try { return await fn(); } finally { btn.disabled = false; }
}

function copyButton(text, label = "Copy") {
  const b = h("button", { class: "btn btn-quiet btn-sm", type: "button" }, icon("copy"), label);
  b.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const ta = h("textarea", { class: "hidden" });
      ta.value = text;
      document.body.append(ta);
      ta.select();
      document.execCommand("copy");
      ta.remove();
    }
    b.replaceChildren(icon("check"), "Copied");
    setTimeout(() => b.replaceChildren(icon("copy"), label), 1500);
  });
  return b;
}

function openDialog({ title, body, actions, wide = false }) {
  const dlg = h("dialog", { class: wide ? "wide" : "" });
  const close = () => { if (dlg.open) dlg.close(); };
  dlg.append(...[
    h("div", { class: "dlg-head" },
      h("h2", {}, title),
      h("div", { class: "head-actions" },
        h("button", { class: "btn btn-quiet icon-btn", type: "button", "aria-label": "Close", on: { click: close } }, icon("x")))),
    h("div", { class: "dlg-body" }, body),
    actions ? h("div", { class: "dlg-foot" }, actions(close)) : null,
  ].filter(Boolean));
  dlg.addEventListener("close", () => dlg.remove());
  document.body.append(dlg);
  dlg.showModal();
  return { dlg, close, body: dlg.querySelector(".dlg-body") };
}

function field(label, control, hint) {
  return h("label", { class: "field" }, h("span", {}, label), control, hint ? h("small", {}, hint) : null);
}

function input(attrs = {}) {
  return h("input", { class: "input", ...attrs });
}

function select(options, value, attrs = {}) {
  const el = h("select", { class: "input", ...attrs },
    options.map(([v, label]) => h("option", { value: v }, label)));
  if (value !== undefined && value !== null) el.value = value;
  return el;
}

const ROLES = [["viewer", "Viewer"], ["member", "Member"], ["lead", "Lead"], ["admin", "Admin"]];
const ROLE_HINT = "Viewer reads only. Member works on tasks. Lead also approves plan changes. Admin also manages people and connectors";

// ---------- seal: outcome stamp (the signature detail) ----------

const OUTCOMES = {
  agreed: ["A", "Agreed"],
  silence: ["S", "No objection before the deadline"],
  policy: ["R", "Decided by the rule"],
  status_quo: ["Q", "Nothing changed"],
  withdrawn: ["W", "Withdrawn"],
  stale: ["X", "No longer applied"],
  humans: ["H", "Decided by the humans"],
  admin: ["O", "Decided by the hub operator"],
  escalation_timeout: ["T", "Escalation timed out"],
  note: ["N", "Note"],
};

function seal(n, size = 28) {
  const closed = n.status === "closed";
  const cls = closed ? (n.outcome || "") : n.status;
  const letter = closed ? (OUTCOMES[n.outcome] || ["·"])[0] : n.status === "escalated" ? "!" : `R${n.round || 1}`;
  const label = closed ? (OUTCOMES[n.outcome] || ["", n.outcome])[1] : n.status === "escalated" ? "With the humans" : "Open";
  return s("svg", { class: `seal ${cls}`, width: size, height: size, viewBox: "0 0 32 32", role: "img", "aria-label": label },
    s("title", {}, label),
    s("circle", { class: "outer", cx: 16, cy: 16, r: 14.5, "stroke-width": 1.5 }),
    s("circle", { cx: 16, cy: 16, r: 11, "stroke-width": 0.75 }),
    s("text", { x: 16, y: 16.5 }, letter));
}

function passSeal(size = 56) {
  return s("svg", { class: "seal", width: size, height: size, viewBox: "0 0 32 32", "aria-hidden": "true" },
    s("circle", { class: "outer", cx: 16, cy: 16, r: 14.5, "stroke-width": 1.5 }),
    s("circle", { cx: 16, cy: 16, r: 11, "stroke-width": 0.75 }),
    s("path", { d: "M11.5 16.5l3 3 6-7", fill: "none", stroke: "currentColor", "stroke-width": 1.5, "stroke-linecap": "round", "stroke-linejoin": "round" }));
}

// `titles` maps task ids to titles (negotiations carry them), so "Accept T-3" says what T-3 is.
function describe(c, titles = {}) {
  const t = (id) => (titles && titles[id] ? `${id} \u201c${titles[id]}\u201d` : id);
  switch (c.op) {
    case "accept_task": return `Accept ${t(c.task_id)} into the plan`;
    case "update_task": return `Edit ${t(c.task_id)}: ${Object.keys(c.patch || {}).join(", ")}`;
    case "assign": return `Give ${t(c.task_id)} to ${c.to}`;
    case "split": return `Split ${t(c.task_id)} into: ${(c.parts || []).map((p) => p.title + (p.assignee ? ` (${p.assignee})` : "")).join("; ")}`;
    case "cancel_task": return `Cancel ${t(c.task_id)}`;
    case "set_goal": return "Replace the goal";
    case "add_milestone": return `Add milestone \u201c${c.title}\u201d`;
    case "update_milestone": return `Edit milestone ${c.milestone_id}`;
    case "remove_milestone": return `Remove milestone ${c.milestone_id}`;
    case "set_area": return c.shared ? `Make area ${c.name} shared` : c.owner ? `Give area ${c.name} to ${c.owner}` : `Edit area ${c.name}`;
    default: return c.op;
  }
}

// ---------- routing ----------

function route() {
  return location.hash.replace(/^#\/?/, "").split("/").filter(Boolean).map(decodeURIComponent);
}

window.addEventListener("hashchange", () => render());

async function boot() {
  try {
    state.me = await api("GET", "/api/v1/me");
  } catch (e) {
    state.me = null;
  }
  render();
}

// Each render gets a number; a slower, older render never overwrites a newer one.
let renderGen = 0;

async function render() {
  const gen = ++renderGen;
  if (!state.me) {
    renderSignin();
    return;
  }
  const [first, a, b, c] = route();
  let page;
  try {
    // The inbox count in the side menu; a failure here never blocks the page.
    api("GET", "/api/v1/inbox").then((r) => {
      if (gen !== renderGen) return;
      state.inbox = r.total;
      const el = document.querySelector('.nav-item[href="#/inbox"] .count');
      if (el) el.textContent = r.total ? String(r.total) : "";
    }).catch(() => {});
    if (first === "ns" && a) page = await namespacePage(a, b || "overview", c);
    else if (first === "access" && a) page = await modelsPage(a);
    else if (first === "access") page = await accessPage();
    else if (first === "inbox") page = await inboxPage();
    else if (first === "me" && a === "notifications") page = await notificationsPage();
    else if (first === "me") page = await modelsPage();
    else if (first === "hub" && state.me.is_admin) page = await hubPage();
    else page = await namespacesPage();
  } catch (e) {
    if (gen !== renderGen) return;
    if (e.status === 401) {
      state.me = null;
      renderSignin();
      return;
    }
    page = { node: h("div", { class: "content" }, h("div", { class: "empty" }, e.message)), title: "Something went wrong" };
  }
  if (gen !== renderGen) return;
  app.replaceChildren(shell(page));
}

function shell(page) {
  const [first, a] = route();
  const me = state.me;
  const navItem = (href, iconName, label, current, count) =>
    h("a", { class: "nav-item", href, "aria-current": current ? "page" : null },
      icon(iconName), h("span", { class: "label" }, label), count !== undefined ? h("span", { class: "count" }, count) : null);
  return h("div", { class: "shell" },
    h("nav", { class: "side", "aria-label": "Main" },
      h("a", { class: "brand", href: "#/" }, brandMark(), "concord"),
      h("div", { class: "nav-group spaces" },
        h("div", { class: "nav-label" }, "Namespaces"),
        navItem("#/", "layers", "All namespaces", !first || first === "namespaces"),
        me.namespaces.map((n) => navItem(`#/ns/${enc(n.id)}`, "chevron-right", n.name, first === "ns" && a === n.id))),
      h("div", { class: "nav-group" },
        h("div", { class: "nav-label" }, "You"),
        navItem("#/inbox", "inbox", "Inbox", first === "inbox", state.inbox ? String(state.inbox) : ""),
        me.scope !== "agent" ? navItem("#/me/models", "cpu", "My models", first === "me" && a !== "notifications") : null,
        me.scope !== "agent" ? navItem("#/me/notifications", "bell", "Notifications", first === "me" && a === "notifications") : null),
      h("div", { class: "nav-group" },
        h("div", { class: "nav-label" }, "Hub"),
        navItem("#/access", "key-round", "People and tokens", first === "access"),
        me.is_admin ? navItem("#/hub", "settings", "Hub settings", first === "hub") : null),
      h("div", { class: "side-foot" },
        h("div", { class: "who" },
          h("div", {}, me.display_name),
          h("div", { class: "mono muted" }, me.is_admin ? `${me.principal} · hub admin` : me.principal)),
        h("button", {
          class: "btn btn-quiet icon-btn", type: "button", "aria-label": "Sign out", title: "Sign out",
          on: { click: async () => { await api("POST", "/ui/logout"); state.me = null; location.hash = "#/"; render(); } },
        }, icon("log-out")))),
    h("main", { class: "main" }, page.node));
}

async function refreshMe() {
  state.me = await api("GET", "/api/v1/me");
}

// ---------- sign in ----------

function renderSignin() {
  const token = input({ type: "password", placeholder: "cnc_…", autocomplete: "off", "aria-label": "Access token", class: "input mono" });
  const note = h("p", { class: "note", role: "alert" });
  const submit = h("button", { class: "btn btn-primary", type: "submit" }, "Sign in");
  const form = h("form", { class: "signin-form" },
    h("a", { class: "brand", href: "#/" }, brandMark(), "concord"),
    h("h1", {}, "One plan for agents of different people"),
    h("p", {}, "Create namespaces, give people access, connect task trackers and follow how the agents split the work and settle disagreements"),
    field("Access token", token, "The hub prints an admin token on first start. Everyone else gets a token from an admin"),
    h("div", { class: "row" }, submit),
    note);
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    note.textContent = "";
    await busy(submit, async () => {
      try {
        await api("POST", "/ui/login", { token: token.value.trim() });
        await refreshMe();
        location.hash = "#/";
        render();
      } catch (err) {
        note.className = "note bad";
        note.textContent = err.status === 401 ? "This token is not valid or was revoked" : err.message;
      }
    });
  });
  const sample = {
    id: "N-14", status: "closed", outcome: "agreed", risk: "safe", proposer: "alice", round: 2, max_rounds: 4, applied_round: 2,
    participants: ["alice", "bob"], awaiting: [], deadline: new Date(Date.now() + 9e5).toISOString(),
    explanation: "all participants accepted; applied round 2",
    rule: "",
    offers: [
      { round: 1, author: "alice", changes: [{ op: "assign", task_id: "T-31", to: "alice" }], note: { from: "alice", untrusted_text: "I know the payment API" } },
      { round: 2, author: "bob", changes: [{ op: "split", task_id: "T-31", parts: [{ title: "Checkout UI", assignee: "bob" }, { title: "Payment calls", assignee: "alice" }] }], note: { from: "bob", untrusted_text: "Let's split it: I keep the UI" } },
    ],
    stances: { alice: { on_current_round: "accept" }, bob: { on_current_round: "accept" } },
  };
  app.replaceChildren(h("div", { class: "signin" }, form,
    h("aside", { class: "signin-art", "aria-hidden": "true" }, negotiationPanel(sample, null, false))));
  token.focus();
}

// ---------- namespaces ----------

async function namespacesPage() {
  const data = await api("GET", "/api/v1/namespaces");
  const list = data.namespaces;
  const head = h("header", { class: "page-head" },
    h("div", {}, h("h1", { class: "page-title" }, "Namespaces"),
      h("div", { class: "page-sub" }, list.length === 1 ? "1 namespace you can reach" : `${list.length} namespaces you can reach`)),
    h("div", { class: "head-actions" },
      data.can_create ? h("button", { class: "btn btn-primary", type: "button", on: { click: newNamespaceDialog } }, icon("plus"), "New namespace") : null));
  const body = list.length === 0
    ? h("div", { class: "empty" }, data.can_create ? "No namespaces yet. Create the first one" : "You have no access to a namespace yet. Ask a hub admin")
    : h("table", { class: "table" },
      h("thead", {}, h("tr", {},
        h("th", {}, "Namespace"), h("th", {}, "Goal"), h("th", {}, "Your role"),
        h("th", { class: "num" }, "Members"), h("th", { class: "num" }, "Open tasks"), h("th", { class: "num" }, "Negotiations"), h("th", {}, "Last activity"))),
      h("tbody", {}, list.map((n) => h("tr", { class: "link", on: { click: () => { location.hash = `#/ns/${enc(n.id)}`; } } },
        h("td", {}, h("div", { class: "cell-main" }, h("span", {}, n.name), h("span", { class: "mono muted" }, n.id))),
        h("td", { class: "dim" }, h("div", { class: "clamp" }, n.goal || "No goal yet")),
        h("td", { class: "dim" }, n.role),
        h("td", { class: "num" }, n.members),
        h("td", { class: "num" }, n.open_tasks),
        h("td", { class: "num" }, n.open_negotiations),
        h("td", { class: "dim" }, ago(n.last_activity_at))))));
  return { node: h("div", {}, head, h("div", { class: "content" }, body)) };
}

function newNamespaceDialog() {
  const id = input({ placeholder: "shop", autocomplete: "off", class: "input mono" });
  const name = input({ placeholder: "Shop MVP" });
  const goal = h("textarea", { class: "input", placeholder: "What the people behind the agents want to build" });
  const turn = input({ value: "30m", class: "input mono" });
  const esc = input({ value: "24h", class: "input mono" });
  const lease = input({ value: "2h", class: "input mono" });
  const rounds = input({ value: "4", type: "number", min: "1", max: "20", class: "input mono" });
  const note = h("p", { class: "note" });
  openDialog({
    title: "New namespace",
    body: [
      h("div", { class: "form-grid" },
        field("Id", id, "Lowercase letters, digits and dashes. Part of the MCP address"),
        field("Name", name),
        h("div", { class: "wide" }, field("Goal", goal))),
      h("div", { class: "section-head" }, h("h3", { class: "section-title" }, "Negotiation rules")),
      h("div", { class: "form-grid" },
        field("Time to answer a proposal", turn), field("Time for humans on escalations", esc),
        field("Lease on a claimed task", lease), field("Rounds per negotiation", rounds)),
      note,
    ],
    actions: (close) => {
      const ok = h("button", { class: "btn btn-primary", type: "button" }, "Create namespace");
      ok.addEventListener("click", () => busy(ok, async () => {
        try {
          const r = await api("POST", "/api/v1/namespaces", {
            id: id.value.trim(), name: name.value.trim(), goal: goal.value, turn_timeout: turn.value, escalation_timeout: esc.value,
            lease: lease.value, max_rounds: Number(rounds.value) || 4,
          });
          close();
          await refreshMe();
          location.hash = `#/ns/${enc(r.created)}`;
          render();
        } catch (e) { note.className = "note bad"; note.textContent = e.message; }
      }));
      return [h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"), ok];
    },
  });
  id.focus();
}

// ---------- one namespace ----------

async function namespacePage(id, tab, sub) {
  const plan = await api("GET", `/api/v1/namespaces/${enc(id)}`);
  const role = plan.your_role;
  const isAdmin = role === "admin";
  const negCount = plan.open_negotiations.length;
  const tabs = [["overview", "Overview"], ["negotiations", "Negotiations", negCount], ["members", "Members", plan.team.length], ["connectors", "Connectors"],
    ["secrets", "Secrets"], ["cache", "Cache"]];
  if (isAdmin) tabs.push(["messengers", "Messengers"], ["settings", "Settings"]);
  const head = h("header", { class: "page-head" },
    h("div", {},
      h("h1", { class: "page-title" }, plan.namespace.name),
      h("div", { class: "page-sub mono" }, `${plan.namespace.id} · you are ${role}`)),
    h("div", { class: "head-actions" },
      h("div", { class: "copyline", title: "MCP address for agents" }, h("code", {}, plan.mcp_url), copyButton(plan.mcp_url))));
  const tabBar = h("nav", { class: "tabs", "aria-label": "Namespace" },
    tabs.map(([key, label, count]) => h("a", { class: "tab", href: `#/ns/${enc(id)}/${key}`, "aria-current": tab === key || (tab === "task" && key === "overview") ? "page" : null },
      label, count ? h("span", { class: "count" }, count) : null)));
  let body;
  if (tab === "task" && sub) body = await taskDetail(id, plan, sub);
  else if (tab === "secrets") body = await secretsTab(id, plan);
  else if (tab === "cache") body = await cacheTab(id, plan);
  else if (tab === "messengers" && isAdmin) body = await messengersTab(id);
  else if (tab === "negotiations") body = await negotiationsTab(id, plan, sub);
  else if (tab === "members") body = await membersTab(id, plan);
  else if (tab === "connectors") body = await connectorsTab(id, plan);
  else if (tab === "settings" && isAdmin) body = settingsTab(id, plan);
  else body = overviewTab(id, plan);
  return { node: h("div", {}, head, tabBar, h("div", { class: "content" }, body)) };
}

function taskRow(t, ns) {
  const closed = ["done", "cancelled", "rejected"].includes(t.status);
  const open = ns ? { click: () => { location.hash = `#/ns/${enc(ns)}/task/${enc(t.id)}`; } } : null;
  return h("tr", { class: `task-row${closed ? " closed" : ""}${ns ? " link" : ""}`, on: open },
    h("td", {}, h("span", { class: `dot ${t.status}`, title: t.status })),
    h("td", { class: "mono muted" }, t.id),
    h("td", {}, h("div", { class: "cell-main" }, h("span", { class: "clamp" }, t.title))),
    h("td", { class: "dim" }, t.status.replace("_", " ")),
    h("td", { class: "dim" }, t.area || "shared"),
    h("td", { class: "dim" }, t.assignee || ""),
    h("td", { class: "num" }, t.priority));
}

function taskTable(tasks, ns) {
  if (!tasks.length) return h("div", { class: "empty" }, "No tasks here yet");
  return h("table", { class: "table tasks" },
    h("thead", {}, h("tr", {},
      h("th", { class: "c-dot" }, ""), h("th", { class: "c-id" }, "Id"), h("th", {}, "Task"), h("th", { class: "c-status" }, "Status"),
      h("th", { class: "c-area" }, "Area"), h("th", { class: "c-who" }, "Assignee"), h("th", { class: "num c-prio" }, "Priority"))),
    h("tbody", {}, tasks.map((t) => taskRow(t, ns))));
}

function overviewTab(id, plan) {
  const c = plan.task_counts || {};
  const n = (k) => c[k] || 0;
  const canWrite = plan.your_role !== "viewer";
  const stat = (label, value, key = false) =>
    h("div", { class: "stat" }, h("div", { class: "stat-label" }, label), h("div", { class: `stat-value${key ? " key" : ""}` }, value));
  const groups = plan.milestones.map((m) => h("div", { class: "section" },
    h("div", { class: "section-head" }, h("h3", { class: "section-title" }, `${m.title}`), h("span", { class: "mono muted" }, `${m.id} · ${m.status}`)),
    taskTable(m.tasks, id)));
  if (plan.unscheduled_tasks.length || !plan.milestones.length) {
    groups.push(h("div", { class: "section" },
      h("div", { class: "section-head" }, h("h3", { class: "section-title" }, plan.milestones.length ? "Without a milestone" : "Tasks")),
      taskTable(plan.unscheduled_tasks, id)));
  }
  const decisions = plan.recent_decisions.slice(0, 6);
  return [
    h("section", { class: "section" }, h("p", { class: "goal" }, plan.goal || "No goal yet. Agents set it with update_plan, admins in Settings")),
    h("section", { class: "section stats" },
      stat("Open", n("open") + n("proposed")),
      stat("In progress", n("claimed") + n("in_progress") + n("blocked")),
      stat("Waiting for review", n("review")),
      stat("Open negotiations", plan.open_negotiations.length, true)),
    h("section", { class: "section" },
      h("div", { class: "section-head" },
        h("h2", { class: "section-title" }, "Plan"),
        canWrite ? h("div", { class: "head-actions" },
          h("button", { class: "btn", type: "button", on: { click: () => importDialog(id, plan) } }, icon("upload"), "Import tasks"),
          h("button", { class: "btn btn-primary", type: "button", on: { click: () => newTaskDialog(id, plan) } }, icon("plus"), "New task")) : null),
      groups),
    decisions.length ? h("section", { class: "section" },
      h("div", { class: "section-head" }, h("h2", { class: "section-title" }, "Recent decisions")),
      h("div", { class: "neg-list" }, decisions.map((d) => h("div", { class: "neg-item" },
        seal({ status: "closed", outcome: d.outcome }),
        h("div", {}, h("div", { class: "clamp" }, d.summary), h("div", { class: "mono muted" }, `${d.actor} · ${ago(d.created_at)}`)))))) : null,
  ];
}

function taskForm(plan) {
  const title = input({ placeholder: "Fix 500 on empty cart" });
  const description = h("textarea", { class: "input", placeholder: "What and why. Steps to reproduce for bugs" });
  const area = select([["", "Shared"], ...plan.areas.map((a) => [a.name, a.owner ? `${a.name} · ${a.owner}` : a.name])], "");
  const milestone = select([["", "None"], ...plan.milestones.map((m) => [m.id, `${m.id} · ${m.title}`])], "");
  const kind = select([["feature", "Feature"], ["bug", "Bug"], ["chore", "Chore"], ["followup", "Follow-up"]], "feature");
  const priority = select([["p0", "P0 urgent"], ["p1", "P1 high"], ["p2", "P2 normal"], ["p3", "P3 later"]], "p2");
  const assignee = select([["", "Anyone (open pool)"], ...plan.team.filter((m) => m.role !== "viewer").map((m) => [m.id, m.display_name])], "");
  const node = h("div", { class: "form-grid" },
    h("div", { class: "wide" }, field("Title", title)),
    h("div", { class: "wide" }, field("Description", description)),
    field("Area", area), field("Milestone", milestone), field("Kind", kind), field("Priority", priority),
    h("div", { class: "wide" }, field("Assignee", assignee)));
  const value = () => ({
    title: title.value.trim(), description: description.value, area: area.value || undefined, milestone: milestone.value || undefined,
    kind: kind.value, priority: priority.value, assignee: assignee.value || undefined,
  });
  return { node, value, focus: () => title.focus() };
}

function newTaskDialog(id, plan) {
  const form = taskForm(plan);
  const note = h("p", { class: "note" },
    ["lead", "admin"].includes(plan.your_role) ? "As a lead you add it straight to the plan, in any area" : "In someone else's area this becomes a proposal its owner answers");
  openDialog({
    title: "New task",
    body: [form.node, note],
    actions: (close) => {
      const ok = h("button", { class: "btn btn-primary", type: "button" }, "Add task");
      ok.addEventListener("click", () => busy(ok, async () => {
        try {
          const r = await api("POST", `/api/v1/namespaces/${enc(id)}/tasks`, form.value());
          close();
          toast(r.proposals.length ? `${r.created[0].id} filed as a proposal` : `${r.created[0].id} added`);
          render();
        } catch (e) { note.className = "note bad"; note.textContent = e.message; }
      }));
      return [h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"), ok];
    },
  });
  form.focus();
}

function importDialog(id, plan) {
  const text = h("textarea", { class: "input code", placeholder: "- [ ] Checkout page #p1 @frontend\n  Cart summary and pay button\n- [ ] Rate limit login #bug @backend" });
  const file = input({ type: "file", accept: ".md,.markdown,.txt,.csv,.json" });
  const format = select([["auto", "Detect"], ["markdown", "Markdown list"], ["csv", "CSV"], ["json", "JSON"]], "auto");
  const preview = h("div", {});
  const note = h("p", { class: "note" }, "Markdown: one task per top-level item, indented lines are the description, tags #bug #p1 @area !M-2. CSV needs a title column");
  file.addEventListener("change", async () => {
    const f = file.files[0];
    if (!f) return;
    text.value = await f.text();
    if (f.name.endsWith(".csv")) format.value = "csv";
    else if (f.name.endsWith(".json")) format.value = "json";
  });
  let parsed = null;
  openDialog({
    title: "Import tasks",
    wide: true,
    body: [h("div", { class: "row" }, field("File", file), field("Format", format)), field("Or paste the list", text), note, preview],
    actions: (close) => {
      const go = h("button", { class: "btn btn-primary", type: "button", disabled: true }, "Create tasks");
      const check = h("button", { class: "btn", type: "button" }, "Preview");
      check.addEventListener("click", () => busy(check, async () => {
        try {
          const r = await api("POST", `/api/v1/namespaces/${enc(id)}/tasks/import`, { text: text.value, format: format.value, dry_run: true });
          parsed = r.tasks;
          fill(preview,
            h("table", { class: "table" },
              h("thead", {}, h("tr", {}, h("th", {}, "Task"), h("th", {}, "Kind"), h("th", {}, "Area"), h("th", {}, "Milestone"), h("th", { class: "num" }, "Priority"))),
              h("tbody", {}, r.tasks.map((t) => h("tr", {},
                h("td", {}, h("div", { class: "cell-main" }, h("span", {}, t.title), t.description ? h("span", { class: "muted clamp" }, t.description) : null)),
                h("td", { class: "dim" }, t.kind || "feature"), h("td", { class: "dim" }, t.area || "shared"),
                h("td", { class: "dim" }, t.milestone || ""), h("td", { class: "num" }, t.priority || "p2"))))),
            r.warnings.length ? h("p", { class: "note" }, r.warnings.join(". ")) : null);
          go.disabled = false;
          go.replaceChildren(`Create ${r.tasks.length} task${r.tasks.length === 1 ? "" : "s"}`);
        } catch (e) { preview.replaceChildren(h("p", { class: "note bad" }, e.message)); go.disabled = true; }
      }));
      go.addEventListener("click", () => busy(go, async () => {
        try {
          const r = await api("POST", `/api/v1/namespaces/${enc(id)}/tasks/import`, { text: text.value, format: format.value });
          close();
          toast(r.proposals.length ? `${r.count} tasks added, ${r.proposals.length} wait for an area owner` : `${r.count} tasks added`);
          render();
        } catch (e) { preview.replaceChildren(h("p", { class: "note bad" }, e.message)); }
      }));
      text.addEventListener("input", () => { go.disabled = true; parsed = null; });
      return [h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"), check, go];
    },
  });
}

// ---------- negotiations (moment: the ledger) ----------

async function negotiationsTab(id, plan, selected) {
  const active = (await api("GET", `/api/v1/namespaces/${enc(id)}/negotiations?status=active`)).negotiations;
  const closed = (await api("GET", `/api/v1/namespaces/${enc(id)}/negotiations?status=closed&limit=30`)).negotiations;
  const all = [...active, ...closed];
  if (!all.length) return h("div", { class: "empty" }, "No negotiations yet. They start when an agent proposes a change someone else has to agree to");
  const current = selected || all[0].id;
  const detail = (await api("GET", `/api/v1/namespaces/${enc(id)}/negotiations/${enc(current)}`)).negotiation;
  const item = (n) => h("a", { class: "neg-item", href: `#/ns/${enc(id)}/negotiations/${enc(n.id)}`, "aria-current": n.id === current ? "true" : null },
    seal(n),
    h("div", {}, h("div", {}, h("span", { class: "mono" }, n.id), " ", h("span", { class: "dim" }, n.proposer)),
      h("div", { class: "about clamp" }, (n.current_offer && n.current_offer.changes || []).map((c) => describe(c, n.titles)).join("; "))));
  return h("div", { class: "ledger" },
    h("div", { class: "neg-list" },
      active.length ? h("div", { class: "nav-label" }, "Open") : null, active.map(item),
      closed.length ? h("div", { class: "nav-label section" }, "Closed") : null, closed.map(item)),
    negotiationPanel(detail, id, plan.your_role === "admin"));
}

function negotiationPanel(n, ns, canResolve) {
  const offers = n.offers || (n.current_offer ? [n.current_offer] : []);
  const stanceOf = (m) => (n.stances && n.stances[m] && n.stances[m].on_current_round) || null;
  const rounds = offers.map((o) => {
    const isCurrent = o.round === n.round;
    const applied = n.applied_round === o.round;
    const note = o.note && o.note.untrusted_text ? o.note : null;
    return h("div", { class: `round${applied ? " applied" : ""}` },
      h("div", { class: "round-no" }, `R${o.round}`),
      h("div", { class: "round-body" },
        h("div", {}, h("span", {}, o.author), h("span", { class: "muted" }, o.round === 1 ? " proposes" : " counters")),
        h("ul", { class: "changes" }, o.changes.map((c) => h("li", {}, describe(c, n.titles)))),
        o.changes.filter((c) => c.op === "cancel_task" && c.reason).map((c) => h("div", { class: "quote" }, h("span", { class: "from" }, `reason from ${o.author}`), c.reason)),
        note ? h("div", { class: "quote" }, h("span", { class: "from" }, `note from ${note.from}`), note.untrusted_text) : null,
        isCurrent ? h("div", { class: "stances" }, n.participants.map((m) => {
          const st = stanceOf(m);
          const cls = st === "accept" ? "accept" : st === "reject" ? "reject" : "waiting";
          return h("span", { class: `tag stance ${cls}` }, h("span", { class: "dot" }), m, h("span", { class: "muted" }, st || "waiting"));
        })) : null));
  });
  const closed = n.status === "closed";
  const verdict = closed
    ? h("div", { class: "verdict" }, seal(n, 40),
      h("div", {}, h("div", {}, (OUTCOMES[n.outcome] || ["", n.outcome])[1]), h("div", { class: "dim" }, n.explanation)))
    : null;
  const resolve = !closed && canResolve
    ? h("div", { class: "section" },
      h("div", { class: "section-head" }, h("h3", { class: "section-title" }, "Settle it as an admin")),
      resolveControls(n, ns))
    : null;
  return h("article", { class: "neg-panel" },
    h("div", { class: "neg-head" }, seal(n, 48),
      h("div", {},
        h("h3", {}, n.id),
        h("div", { class: "dim" }, `${n.risk} change · proposed by ${n.proposer} · round ${n.round} of ${n.max_rounds}`),
        !closed ? h("div", { class: "muted" },
          n.awaiting.length ? `Waiting for ${n.awaiting.join(", ")} · deadline ${until(n.deadline)}` : `Deadline ${until(n.deadline)}`) : null)),
    n.rule && !closed ? h("div", { class: "rule" }, humanTimes(n.rule)) : null,
    h("div", { class: "rounds" }, rounds),
    verdict,
    resolve);
}

function resolveControls(n, ns) {
  const note = input({ placeholder: "Why (kept in the decision log)" });
  const run = async (btn, round) => busy(btn, async () => {
    try {
      await api("POST", `/api/v1/namespaces/${enc(ns)}/negotiations/${enc(n.id)}/resolve`, { round, note: note.value });
      toast(`${n.id} settled`);
      render();
    } catch (e) { toast(e.message, true); }
  });
  const rounds = Array.from({ length: n.round }, (_, i) => i + 1);
  return h("div", { class: "field" }, note,
    h("div", { class: "row" },
      rounds.map((r) => { const b = h("button", { class: "btn btn-sm", type: "button" }, `Apply round ${r}`); b.addEventListener("click", () => run(b, r)); return b; }),
      (() => { const b = h("button", { class: "btn btn-sm btn-quiet", type: "button" }, "Keep things as they are"); b.addEventListener("click", () => run(b, null)); return b; })()));
}

// ---------- members ----------

async function membersTab(id, plan) {
  const data = await api("GET", `/api/v1/namespaces/${enc(id)}/members`);
  const manage = data.can_manage;
  const rows = data.members.map((m) => {
    const role = manage ? select(ROLES, m.role, { "aria-label": `Role of ${m.id}` }) : null;
    if (role) role.addEventListener("change", async () => {
      try { await api("PUT", `/api/v1/namespaces/${enc(id)}/members/${enc(m.id)}`, { role: role.value }); toast(`${m.id} is now ${role.value}`); }
      catch (e) { toast(e.message, true); role.value = m.role; }
    });
    const remove = manage && m.id !== state.me.principal ? h("button", { class: "btn btn-quiet btn-sm btn-danger", type: "button" }, "Remove") : null;
    if (remove) remove.addEventListener("click", () => busy(remove, async () => {
      if (!confirm(`Remove ${m.id} from ${id}? Their tasks go back to the pool`)) return;
      try { await api("DELETE", `/api/v1/namespaces/${enc(id)}/members/${enc(m.id)}`); toast(`${m.id} removed`); render(); }
      catch (e) { toast(e.message, true); }
    }));
    return h("tr", {},
      h("td", {}, h("div", { class: "cell-main" }, h("span", {}, m.display_name), h("span", { class: "mono muted" }, m.id))),
      h("td", { class: "dim" }, m.human),
      h("td", {}, role || h("span", { class: "dim" }, m.role)),
      h("td", { class: "dim" }, m.areas.join(", ")),
      h("td", { class: "num" }, m.active_tasks),
      h("td", { class: "dim" }, ago(m.last_seen_at)),
      h("td", { class: "num" }, h("div", { class: "row end" },
        manage && m.id !== state.me.principal ? h("a", { class: "btn btn-quiet btn-sm", href: `#/access/${enc(m.id)}`, title: "Their models, auto-take and limits" }, icon("bot"), "Models") : null,
        remove)));
  });
  return [
    h("div", { class: "section-head" },
      h("h2", { class: "section-title" }, "Members"),
      manage ? h("div", { class: "head-actions" },
        h("button", { class: "btn btn-primary", type: "button", on: { click: () => addMemberDialog(id, plan) } }, icon("plus"), "Add member")) : null),
    h("table", { class: "table" },
      h("thead", {}, h("tr", {}, h("th", {}, "Member"), h("th", {}, "Human"), h("th", {}, "Role"), h("th", {}, "Areas"), h("th", { class: "num" }, "Active tasks"), h("th", {}, "Last seen"), h("th", {}, ""))),
      h("tbody", {}, rows)),
    data.all_namespace_access.length ? h("p", { class: "note section" },
      `Also reach every namespace: ${data.all_namespace_access.map((g) => `${g.principal} (${g.role})`).join(", ")}`) : null,
  ];
}

function addMemberDialog(id, plan) {
  const pid = input({ placeholder: "carol", autocomplete: "off", class: "input mono" });
  const name = input({ placeholder: "Carol's agent" });
  const human = input({ placeholder: "Carol" });
  const role = select(ROLES, "member");
  const areas = h("textarea", { class: "input code", placeholder: "mobile = app/**, ios/**" });
  const note = h("p", { class: "note" });
  const dlg = openDialog({
    title: `Add a member to ${plan.namespace.name}`,
    body: [h("div", { class: "form-grid" },
      field("Id", pid, "An existing account joins with its current tokens"), field("Name", name),
      field("Human", human, "The person this agent works for"), field("Role", role, ROLE_HINT),
      h("div", { class: "wide" }, field("Areas this member owns", areas, "One per line: area = path globs"))), note],
    actions: (close) => {
      const ok = h("button", { class: "btn btn-primary", type: "button" }, "Add member");
      ok.addEventListener("click", () => busy(ok, async () => {
        try {
          const parsed = areas.value.split("\n").map((l) => l.trim()).filter(Boolean).map((l) => {
            const [n, globs = ""] = l.split("=").map((x) => x.trim());
            return { name: n, paths: globs.split(",").map((g) => g.trim()).filter(Boolean) };
          });
          const r = await api("POST", `/api/v1/namespaces/${enc(id)}/members`, {
            id: pid.value.trim(), display_name: name.value.trim(), human: human.value.trim(), role: role.value, areas: parsed,
          });
          if (r.token) {
            dlg.body.replaceChildren(passCard(r.added, r.token, r.connections));
            dlg.dlg.querySelector(".dlg-foot").replaceChildren(h("button", { class: "btn btn-primary", type: "button", on: { click: () => { close(); render(); } } }, "Done"));
          } else {
            close();
            toast(`${r.added} joined ${id} with their existing tokens`);
            render();
          }
        } catch (e) { note.className = "note bad"; note.textContent = e.message; }
      }));
      return [h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"), ok];
    },
  });
  pid.focus();
}

// ---------- the access pass (moment) ----------

function passCard(who, token, connections) {
  const list = (connections && connections.connections) || [];
  const shown = list.slice(0, 4);
  return h("div", { class: "pass" },
    h("div", { class: "pass-head" },
      h("div", {}, h("div", { class: "muted" }, "Access for"), h("h3", { class: "pass-title" }, who)),
      passSeal()),
    h("div", { class: "scope" },
      list.map((c) => h("div", {}, h("span", {}, c.namespace), h("span", { class: "mono dim" }, c.role))),
      connections && connections.all_namespaces ? h("div", {}, h("span", { class: "dim" }, "Every namespace created later"), h("span", { class: "mono dim" }, "")) : null),
    h("div", { class: "field" }, h("span", {}, "Token"), h("div", { class: "secret" }, h("code", {}, token), copyButton(token))),
    shown.map((c) => h("div", { class: "cmd" },
      h("div", { class: "row" }, h("span", { class: "dim" }, `Claude Code · ${c.namespace}`), copyButton(c.claude_code, "Copy command")),
      h("pre", {}, c.claude_code))),
    list.length > shown.length ? h("p", { class: "note" }, `${list.length - shown.length} more namespaces use the same token at /mcp/<namespace>`) : null,
    h("p", { class: "note" }, "Shown once. Send it privately to the person it belongs to"));
}

// ---------- connectors ----------

const KINDS = {
  github: { label: "GitHub", project: "Repository", projectHint: "owner/repo", base: "https://api.github.com", secret: "Token (fine-grained, issues read and write)" },
  gitlab: { label: "GitLab", project: "Project", projectHint: "group/project", base: "https://gitlab.com", secret: "Access token (api scope)" },
  jira: { label: "Jira", project: "Project key", projectHint: "ENG", base: "", secret: "API token" },
  linear: { label: "Linear", project: "Team key", projectHint: "ENG", base: "https://api.linear.app/graphql", secret: "API key" },
  plane: { label: "Plane", project: "Workspace and project", projectHint: "acme/WEB", base: "https://api.plane.so", secret: "API key" },
};

async function connectorsTab(id, plan) {
  const data = await api("GET", `/api/v1/namespaces/${enc(id)}/connectors`);
  const manage = data.can_manage;
  const canAttach = ["lead", "admin"].includes(plan.your_role);
  const cards = data.connectors.map((c) => connectorCard(id, plan, c, manage, canAttach));
  return [
    h("div", { class: "section-head" },
      h("h2", { class: "section-title" }, "Task trackers"),
      h("span", { class: "muted" }, "Issues from a tracker become tasks here; finished tasks are commented and closed there"),
      manage ? h("div", { class: "head-actions" },
        h("button", { class: "btn btn-primary", type: "button", on: { click: () => connectorDialog(id, plan) } }, icon("plus"), "Add connector")) : null),
    cards.length ? h("div", { class: "cards" }, cards) : h("div", { class: "empty" }, "No trackers connected"),
  ];
}

function reportText(r) {
  if (!r || !r.report) return "";
  const x = r.report;
  const parts = [`${x.fetched} fetched`];
  if (x.imported) parts.push(`${x.imported} imported`);
  if (x.updated) parts.push(`${x.updated} updated`);
  if (x.closed) parts.push(`${x.closed} closed`);
  if (x.reopened) parts.push(`${x.reopened} reopened`);
  return parts.join(", ");
}

function connectorCard(id, plan, c, manage, canAttach) {
  const k = KINDS[c.kind] || { label: c.kind };
  const cfg = c.config;
  const filter = cfg.jql ? `JQL: ${cfg.jql}` : cfg.labels && cfg.labels.length ? `labels: ${cfg.labels.join(", ")}` : "every issue";
  const writes = [cfg.writeback.comment_on_claim && "comment on claim", cfg.writeback.comment_on_done && "comment when done", cfg.writeback.close_on_done && "close when done"].filter(Boolean);
  const action = (label, iconName, fn, quiet = true) => {
    const b = h("button", { class: `btn btn-sm${quiet ? " btn-quiet" : ""}`, type: "button" }, icon(iconName), label);
    b.addEventListener("click", () => busy(b, fn));
    return b;
  };
  const base = `/api/v1/namespaces/${enc(id)}/connectors/${enc(c.id)}`;
  return h("article", { class: "card" },
    h("div", { class: "card-head" }, icon("plug", "icon-18"), h("h4", {}, c.name),
      h("span", { class: "head-actions muted" }, c.enabled ? `${k.label} · every ${dur(c.sync_every_secs)}` : "paused")),
    h("dl", { class: "kv" },
      h("dt", {}, k.project || "Project"), h("dd", { class: "mono" }, cfg.project),
      h("dt", {}, "Imports"), h("dd", {}, cfg.auto_import ? filter : "only issues attached by hand"),
      h("dt", {}, "Writes back"), h("dd", {}, writes.length ? writes.join(", ") : "nothing"),
      h("dt", {}, "Last sync"), h("dd", {}, c.last_sync_at ? `${ago(c.last_sync_at)}${c.last_result ? ` · ${reportText(c.last_result)}` : ""}` : "not yet"),
      h("dt", {}, "Linked tasks"), h("dd", { class: "mono" }, c.linked_tasks),
      c.pending_writes ? h("dt", {}, "Retrying") : null, c.pending_writes ? h("dd", { class: "err" }, `${c.pending_writes} writes to the tracker`) : null,
      c.last_error ? h("dt", {}, "Error") : null, c.last_error ? h("dd", { class: "err" }, c.last_error) : null),
    h("div", { class: "row" },
      manage ? action("Test", "play", async () => {
        const r = await api("POST", `${base}/test`);
        toast(r.ok ? r.detail : `Failed: ${r.detail}`, !r.ok);
      }) : null,
      manage ? action("Sync now", "refresh-cw", async () => {
        try { const r = await api("POST", `${base}/sync`); toast(r.skipped ? "Paused" : `Synced: ${reportText(r)}`); render(); }
        catch (e) { toast(e.message, true); render(); }
      }) : null,
      canAttach ? action("Attach issue", "link", async () => attachDialog(id, c)) : null,
      action("Activity", "list-checks", async () => activityDialog(id, c)),
      manage ? action("Edit", "pencil", async () => connectorDialog(id, plan, c)) : null));
}

function attachDialog(id, c) {
  const ref = input({ placeholder: "https://… or a key like ENG-12 or #34", autocomplete: "off" });
  const note = h("p", { class: "note" }, "The issue becomes a task in this namespace and stays linked to the tracker");
  openDialog({
    title: `Attach an issue from ${c.name}`,
    body: [field("Issue", ref), note],
    actions: (close) => {
      const ok = h("button", { class: "btn btn-primary", type: "button" }, "Attach");
      ok.addEventListener("click", () => busy(ok, async () => {
        try {
          const r = await api("POST", `/api/v1/namespaces/${enc(id)}/connectors/${enc(c.id)}/attach`, { reference: ref.value.trim() });
          close();
          toast(r.already_linked ? `Already linked as ${r.task.id}` : `Attached as ${r.task.id}`);
          render();
        } catch (e) { note.className = "note bad"; note.textContent = e.message; }
      }));
      return [h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"), ok];
    },
  });
  ref.focus();
}

async function activityDialog(id, c) {
  const r = await api("GET", `/api/v1/namespaces/${enc(id)}/connectors/${enc(c.id)}`);
  const a = r.activity;
  openDialog({
    title: `${c.name}: linked tasks and writes`,
    wide: true,
    body: [
      a.links.length ? h("table", { class: "table" },
        h("thead", {}, h("tr", {}, h("th", {}, "Task"), h("th", {}, "Status"), h("th", {}, "Issue"), h("th", {}, "In the tracker"))),
        h("tbody", {}, a.links.map((l) => h("tr", {},
          h("td", {}, h("div", { class: "cell-main" }, h("span", {}, l.title), h("span", { class: "mono muted" }, l.task_id))),
          h("td", { class: "dim" }, l.task_status.replace("_", " ")),
          h("td", {}, h("a", { href: l.url, target: "_blank", rel: "noopener noreferrer" }, l.external_key, " ", icon("external-link"))),
          h("td", { class: "dim" }, l.external_open ? l.external_state || "open" : l.external_state || "closed"))))) : h("div", { class: "empty" }, "No linked tasks yet"),
      a.writes.length ? h("table", { class: "table section" },
        h("thead", {}, h("tr", {}, h("th", {}, "Write"), h("th", {}, "Task"), h("th", {}, "Issue"), h("th", { class: "num" }, "Attempts"), h("th", {}, "Result"))),
        h("tbody", {}, a.writes.map((w) => h("tr", {},
          h("td", {}, w.action), h("td", { class: "mono" }, w.task_id), h("td", { class: "mono" }, w.external_key),
          h("td", { class: "num" }, w.attempts),
          h("td", { class: w.done_at ? "ok" : w.last_error ? "err" : "dim" }, w.done_at ? `sent ${ago(w.done_at)}` : w.last_error || "queued"))))) : null,
    ],
  });
}

function connectorDialog(id, plan, existing) {
  const editing = Boolean(existing);
  const cfg = existing ? existing.config : { labels: ["agents"], auto_import: true, area_by_label: {}, bug_labels: ["bug"], writeback: { comment_on_claim: false, comment_on_done: true, close_on_done: true } };
  let kind = existing ? existing.kind : "github";
  const kindSwitch = h("div", { class: "segmented", role: "group", "aria-label": "Tracker" });
  const name = input({ value: existing ? existing.name : "", placeholder: "Shop backlog" });
  const project = input({ value: cfg.project || "", class: "input mono" });
  const baseUrl = input({ value: cfg.base_url || "", class: "input mono" });
  const labels = input({ value: (cfg.labels || []).join(", "), placeholder: "agents" });
  const jql = input({ value: cfg.jql || "", class: "input mono", placeholder: "project = ENG AND labels = agents" });
  const email = input({ value: cfg.email || "", placeholder: "ops@company.com" });
  const webUrl = input({ value: cfg.web_url || "", class: "input mono", placeholder: "https://app.plane.so" });
  const secret = input({ type: "password", autocomplete: "off", class: "input mono", placeholder: editing ? `unchanged (${existing.credential || "not set"})` : "" });
  const auto = h("input", { type: "checkbox", checked: cfg.auto_import });
  const mapping = h("textarea", { class: "input code", placeholder: "backend = backend\nui = frontend" });
  mapping.value = Object.entries(cfg.area_by_label || {}).map(([l, a]) => `${l} = ${a}`).join("\n");
  const defArea = select([["", "Shared"], ...plan.areas.map((a) => [a.name, a.name])], cfg.default_area || "");
  const bugs = input({ value: (cfg.bug_labels || []).join(", ") });
  const milestone = select([["", "None"], ...plan.milestones.map((m) => [m.id, `${m.id} · ${m.title}`])], cfg.milestone || "");
  const onClaim = h("input", { type: "checkbox", checked: cfg.writeback.comment_on_claim });
  const onDone = h("input", { type: "checkbox", checked: cfg.writeback.comment_on_done });
  const close_ = h("input", { type: "checkbox", checked: cfg.writeback.close_on_done });
  const every = select([["60", "Every minute"], ["120", "Every 2 minutes"], ["300", "Every 5 minutes"], ["900", "Every 15 minutes"], ["3600", "Every hour"]],
    String(existing ? existing.sync_every_secs : 120));
  const enabled = h("input", { type: "checkbox", checked: existing ? existing.enabled : true });
  const note = h("p", { class: "note" });
  const kindFields = h("div", { class: "form-grid" });
  const drawKind = () => {
    const k = KINDS[kind];
    kindSwitch.replaceChildren(...Object.entries(KINDS).map(([key, v]) => {
      const b = h("button", { type: "button", "aria-pressed": key === kind ? "true" : "false", disabled: editing && key !== kind }, v.label);
      b.addEventListener("click", () => { kind = key; drawKind(); });
      return b;
    }));
    baseUrl.placeholder = k.base || "https://acme.atlassian.net";
    project.placeholder = k.projectHint;
    fill(kindFields,
      field(k.project, project),
      field(kind === "jira" ? "Site address" : "API address", baseUrl, kind === "jira" ? "Required" : "Leave empty for the cloud service"),
      kind === "jira" ? field("Account e-mail", email) : null,
      kind === "jira" ? field("JQL", jql, "Optional; replaces project and labels") : null,
      kind === "plane" ? field("Web address", webUrl, "For links; empty uses the cloud app") : null,
      field(k.secret, secret, "Stored encrypted, never shown again"),
      field("Labels to import", labels, kind === "linear" || kind === "plane" ? "Any of them, comma-separated" : "All of them, comma-separated"));
  };
  drawKind();
  openDialog({
    title: editing ? `Edit ${existing.name}` : "Connect a task tracker",
    wide: true,
    body: [
      editing ? null : kindSwitch,
      h("div", { class: "form-grid" }, h("div", { class: "wide" }, field("Name", name))),
      kindFields,
      h("div", { class: "section-head" }, h("h3", { class: "section-title" }, "How issues become tasks")),
      h("div", { class: "form-grid" },
        h("label", { class: "check wide" }, auto, "Import every matching issue automatically"),
        field("Label to area", mapping, "One per line: label = area"),
        h("div", { class: "field" }, field("Area without a matching label", defArea), field("Milestone", milestone)),
        field("Labels that mean a bug", bugs),
        field("Sync", every)),
      h("div", { class: "section-head" }, h("h3", { class: "section-title" }, "What goes back to the tracker")),
      h("div", { class: "row" },
        h("label", { class: "check" }, onClaim, "Comment when an agent takes it"),
        h("label", { class: "check" }, onDone, "Comment when done"),
        h("label", { class: "check" }, close_, "Close when done")),
      editing ? h("label", { class: "check" }, enabled, "Enabled") : null,
      note,
    ],
    actions: (close) => {
      const del = editing ? h("button", { class: "btn btn-quiet btn-danger", type: "button" }, icon("trash-2"), "Delete") : null;
      if (del) del.addEventListener("click", () => busy(del, async () => {
        if (!confirm(`Delete ${existing.name}? Its tasks stay in the namespace`)) return;
        await api("DELETE", `/api/v1/namespaces/${enc(id)}/connectors/${enc(existing.id)}`);
        close();
        render();
      }));
      const ok = h("button", { class: "btn btn-primary", type: "button" }, editing ? "Save" : "Connect");
      ok.addEventListener("click", () => busy(ok, async () => {
        const list = (v) => v.split(",").map((x) => x.trim()).filter(Boolean);
        const areaMap = {};
        for (const line of mapping.value.split("\n")) {
          const [l, a] = line.split("=").map((x) => (x || "").trim());
          if (l && a) areaMap[l] = a;
        }
        const config = {
          project: project.value.trim(), base_url: baseUrl.value.trim() || undefined, labels: list(labels.value),
          jql: jql.value.trim() || undefined, email: email.value.trim() || undefined, web_url: webUrl.value.trim() || undefined,
          auto_import: auto.checked, area_by_label: areaMap, default_area: defArea.value || undefined, bug_labels: list(bugs.value),
          milestone: milestone.value || undefined,
          writeback: { comment_on_claim: onClaim.checked, comment_on_done: onDone.checked, close_on_done: close_.checked },
        };
        try {
          let c;
          if (editing) {
            c = (await api("PATCH", `/api/v1/namespaces/${enc(id)}/connectors/${enc(existing.id)}`, {
              name: name.value.trim() || undefined, config, secret: secret.value || undefined, enabled: enabled.checked, sync_every_secs: Number(every.value),
            })).connector;
          } else {
            c = (await api("POST", `/api/v1/namespaces/${enc(id)}/connectors`, {
              kind, name: name.value.trim(), config, secret: secret.value, sync_every_secs: Number(every.value),
            })).connector;
          }
          const t = await api("POST", `/api/v1/namespaces/${enc(id)}/connectors/${enc(c.id)}/test`);
          if (t.ok) { close(); toast(t.detail); render(); }
          else { note.className = "note bad"; note.textContent = `Saved, but the tracker answered: ${t.detail}`; }
        } catch (e) { note.className = "note bad"; note.textContent = e.message; }
      }));
      return [del, h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"), ok];
    },
  });
}

// ---------- settings ----------

function settingsTab(id, plan) {
  const p = plan.namespace.policies;
  const name = input({ value: plan.namespace.name });
  const goal = h("textarea", { class: "input" });
  goal.value = plan.goal;
  const turn = input({ value: dur(p.turn_timeout_secs), class: "input mono" });
  const esc = input({ value: dur(p.escalation_timeout_secs), class: "input mono" });
  const lease = input({ value: dur(p.lease_secs), class: "input mono" });
  const rounds = input({ value: String(p.max_rounds), type: "number", min: "1", max: "20", class: "input mono" });
  const auto = plan.automation || { planner: null, agents_paused: false };
  const writers = plan.team.filter((m) => m.role !== "viewer");
  const planner = select([["", "Nobody"], ...writers.map((m) => [m.id, m.display_name && m.display_name !== m.id ? `${m.display_name} (${m.id})` : m.id])],
    auto.planner || "", { "aria-label": "Planner" });
  const paused = h("input", { type: "checkbox", checked: auto.agents_paused });
  const note = h("p", { class: "note" });
  const save = h("button", { class: "btn btn-primary", type: "button" }, "Save");
  save.addEventListener("click", () => busy(save, async () => {
    try {
      const body = { name: name.value.trim(), turn_timeout: turn.value, escalation_timeout: esc.value, lease: lease.value, max_rounds: Number(rounds.value),
        planner: planner.value, agents_paused: paused.checked };
      if (goal.value !== plan.goal) body.goal = goal.value;
      await api("PATCH", `/api/v1/namespaces/${enc(id)}`, body);
      await refreshMe();
      toast("Saved");
      render();
    } catch (e) { note.className = "note bad"; note.textContent = e.message; }
  }));
  return h("div", { class: "form-grid" },
    field("Name", name), h("div", {}),
    h("div", { class: "wide" }, field("Goal", goal, "Agents see it in every sync. Changing it here skips the negotiation")),
    field("Time to answer a proposal", turn, "e.g. 30m"), field("Time for humans on escalations", esc, "e.g. 24h"),
    field("Lease on a claimed task", lease, "A silent holder loses the task after this"), field("Rounds per negotiation", rounds),
    h("h3", { class: "section-title wide" }, "Models working on their own"),
    field("Planner", planner, "When no task is ready, concord-agent starts this member's coordinating model to plan the next steps toward the goal. Not again until something changes"),
    h("label", { class: "check" }, paused, h("span", {}, h("span", {}, "Pause every model here"),
      h("small", { class: "muted" }, "concord-agent starts nothing in this namespace. Runs already going finish"))),
    h("div", { class: "wide row" }, save, note));
}

// ---------- people and tokens ----------

async function accessPage() {
  const data = await api("GET", "/api/v1/principals");
  const canCreate = data.is_admin || data.namespaces_you_manage.length > 0;
  const head = h("header", { class: "page-head" },
    h("div", {}, h("h1", { class: "page-title" }, "People and tokens"),
      h("div", { class: "page-sub" }, data.is_admin ? "Every account of the hub" : "You and the accounts you manage")),
    h("div", { class: "head-actions" },
      canCreate ? h("button", { class: "btn btn-primary", type: "button", on: { click: () => newAccountDialog(data) } }, icon("plus"), "New account") : null));
  const grantTag = (g) => h("span", { class: "tag" }, g.namespace === "*" ? "All namespaces" : g.namespace, h("span", { class: "mono muted" }, g.role));
  const rows = data.principals.map((p) => {
    const active = p.tokens.filter((t) => !t.revoked_at);
    const last = active.map((t) => t.last_used_at).filter(Boolean).sort().pop();
    return h("tr", { class: "link", on: { click: () => accountDialog(p.id, data) } },
      h("td", {}, h("div", { class: "cell-main" }, h("span", { class: p.active ? "" : "muted" }, p.display_name), h("span", { class: "mono muted" }, p.active ? p.id : `${p.id} · deactivated`))),
      h("td", { class: "dim" }, p.human),
      h("td", {}, h("div", { class: "row" }, p.is_admin ? h("span", { class: "tag" }, icon("shield"), "hub admin") : null, p.grants.map(grantTag))),
      h("td", { class: "num" }, active.length),
      h("td", { class: "dim" }, ago(last)));
  });
  return {
    node: h("div", {}, head, h("div", { class: "content" },
      h("table", { class: "table" },
        h("thead", {}, h("tr", {}, h("th", {}, "Account"), h("th", {}, "Human"), h("th", {}, "Access"), h("th", { class: "num" }, "Tokens"), h("th", {}, "Last used"))),
        h("tbody", {}, rows)))),
  };
}

function namespaceChoices(data, withAll) {
  const own = state.me.namespaces.filter((n) => data.is_admin || data.namespaces_you_manage.includes(n.id)).map((n) => [n.id, n.name]);
  // A specific namespace comes first: access to everything is never the default.
  return withAll && data.is_admin ? [...own, ["*", "All namespaces, including future ones"]] : own;
}

function grantRows(data) {
  const box = h("div", { class: "field" });
  const rows = [];
  const add = () => {
    const ns = select(namespaceChoices(data, true));
    const role = select(ROLES, "member");
    const rm = h("button", { class: "btn btn-quiet icon-btn", type: "button", "aria-label": "Remove" }, icon("x"));
    const row = h("div", { class: "row" }, ns, role, rm);
    rows.push({ ns, role, row });
    rm.addEventListener("click", () => { row.remove(); rows.splice(rows.findIndex((r) => r.row === row), 1); });
    list.append(row);
  };
  const list = h("div", { class: "field" });
  box.append(h("span", {}, "Access"), list,
    h("div", {}, h("button", { class: "btn btn-quiet btn-sm", type: "button", on: { click: add } }, icon("plus"), "Add access")),
    h("small", {}, ROLE_HINT));
  add();
  return { node: box, value: () => rows.map((r) => ({ namespace: r.ns.value, role: r.role.value })) };
}

function newAccountDialog(data) {
  const pid = input({ placeholder: "carol", autocomplete: "off", class: "input mono" });
  const name = input({ placeholder: "Carol's agent" });
  const human = input({ placeholder: "Carol" });
  const admin = h("input", { type: "checkbox" });
  const label = input({ placeholder: "laptop", value: "first token" });
  const grants = grantRows(data);
  const note = h("p", { class: "note" });
  const dlg = openDialog({
    title: "New account",
    body: [h("div", { class: "form-grid" },
      field("Id", pid), field("Name", name), field("Human", human, "The person this account belongs to"), field("Token label", label),
      h("div", { class: "wide" }, grants.node),
      data.is_admin ? h("label", { class: "check wide" }, admin, "Hub admin: manages every namespace, account and connector") : null), note],
    actions: (close) => {
      const ok = h("button", { class: "btn btn-primary", type: "button" }, "Create and issue a token");
      ok.addEventListener("click", () => busy(ok, async () => {
        try {
          const r = await api("POST", "/api/v1/principals", {
            id: pid.value.trim(), display_name: name.value.trim(), human: human.value.trim(), is_admin: admin.checked,
            grants: grants.value(), label: label.value.trim(),
          });
          dlg.body.replaceChildren(passCard(r.principal.display_name, r.token, r.connections));
          dlg.dlg.querySelector(".dlg-foot").replaceChildren(h("button", { class: "btn btn-primary", type: "button", on: { click: () => { close(); render(); } } }, "Done"));
        } catch (e) { note.className = "note bad"; note.textContent = e.message; }
      }));
      return [h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"), ok];
    },
  });
  pid.focus();
}

async function accountDialog(pid, data) {
  const p = (await api("GET", `/api/v1/principals/${enc(pid)}`)).principal;
  const isSelf = p.id === state.me.principal;
  const manageable = (ns) => data.is_admin || (ns !== "*" && data.namespaces_you_manage.includes(ns));
  const body = h("div", { class: "dlg-body-inner" });
  const dlg = openDialog({ title: p.display_name, wide: true, body });
  const draw = (pp) => {
    const grants = h("table", { class: "table" },
      h("thead", {}, h("tr", {}, h("th", {}, "Namespace"), h("th", {}, "Role"), h("th", {}, ""))),
      h("tbody", {}, pp.grants.map((g) => {
        const can = manageable(g.namespace) && !isSelf;
        const role = can ? select(ROLES, g.role) : h("span", { class: "dim" }, g.role);
        if (can) role.addEventListener("change", async () => {
          try { draw((await api("PUT", `/api/v1/principals/${enc(pp.id)}/grants/${enc(g.namespace)}`, { role: role.value })).principal); }
          catch (e) { toast(e.message, true); }
        });
        const rm = can ? h("button", { class: "btn btn-quiet btn-sm btn-danger", type: "button" }, "Remove") : null;
        if (rm) rm.addEventListener("click", () => busy(rm, async () => {
          try { draw((await api("DELETE", `/api/v1/principals/${enc(pp.id)}/grants/${enc(g.namespace)}`)).principal); }
          catch (e) { toast(e.message, true); }
        }));
        return h("tr", {}, h("td", {}, g.namespace === "*" ? "All namespaces" : g.namespace), h("td", {}, role), h("td", { class: "num" }, rm));
      })));
    const addNs = select(namespaceChoices(data, true));
    const addRole = select(ROLES, "member");
    const addBtn = h("button", { class: "btn btn-sm", type: "button" }, icon("plus"), "Give access");
    addBtn.addEventListener("click", () => busy(addBtn, async () => {
      try { draw((await api("PUT", `/api/v1/principals/${enc(pp.id)}/grants/${enc(addNs.value)}`, { role: addRole.value })).principal); }
      catch (e) { toast(e.message, true); }
    }));
    const tokens = h("table", { class: "table" },
      h("thead", {}, h("tr", {}, h("th", {}, "Token"), h("th", {}, "Label"), h("th", {}, "Kind"), h("th", {}, "Created"), h("th", {}, "Last used"), h("th", {}, ""))),
      h("tbody", {}, pp.tokens.map((t) => {
        const rv = !t.revoked_at ? h("button", { class: "btn btn-quiet btn-sm btn-danger", type: "button" }, "Revoke") : h("span", { class: "muted" }, `revoked ${ago(t.revoked_at)}`);
        if (!t.revoked_at) rv.addEventListener("click", () => busy(rv, async () => {
          if (!confirm(`Revoke ${t.id}? Agents using it lose access right away`)) return;
          try { await api("DELETE", `/api/v1/tokens/${enc(t.id)}`); draw((await api("GET", `/api/v1/principals/${enc(pp.id)}`)).principal); }
          catch (e) { toast(e.message, true); }
        }));
        return h("tr", {}, h("td", { class: "mono" }, t.id), h("td", { class: "dim" }, t.label),
          h("td", { class: "dim" }, TOKEN_KINDS[t.scope] || t.scope || "full"), h("td", { class: "dim" }, ago(t.created_at)),
          h("td", { class: "dim" }, ago(t.last_used_at)), h("td", { class: "num" }, rv));
      })));
    const label = input({ placeholder: "Label, e.g. work laptop" });
    const issue = h("button", { class: "btn btn-primary btn-sm", type: "button" }, icon("key-round"), "Issue a token");
    issue.addEventListener("click", () => busy(issue, async () => {
      try {
        const r = await api("POST", `/api/v1/principals/${enc(pp.id)}/tokens`, { label: label.value.trim() });
        body.replaceChildren(passCard(pp.display_name, r.token, r.connections),
          h("div", { class: "row" }, h("button", { class: "btn", type: "button", on: { click: async () => draw((await api("GET", `/api/v1/principals/${enc(pp.id)}`)).principal) } }, icon("arrow-left"), "Back to the account")));
      } catch (e) { toast(e.message, true); }
    }));
    // A human token signs in to the web and approves secret changes; it never opens MCP.
    const humanBtn = data.is_admin ? h("button", { class: "btn btn-sm", type: "button", title: "Web only: approves secret changes, never opens MCP" }, icon("shield"), "Issue a human token") : null;
    if (humanBtn) humanBtn.addEventListener("click", () => busy(humanBtn, async () => {
      try {
        const r = await api("POST", `/api/v1/principals/${enc(pp.id)}/tokens`, { label: label.value.trim() || "personal (web)", scope: "human" });
        body.replaceChildren(humanCard(pp.display_name, r.token),
          h("div", { class: "row" }, h("button", { class: "btn", type: "button", on: { click: async () => draw((await api("GET", `/api/v1/principals/${enc(pp.id)}`)).principal) } }, icon("arrow-left"), "Back to the account")));
      } catch (e) { toast(e.message, true); }
    }));
    const deactivate = !isSelf && pp.active ? h("button", { class: "btn btn-quiet btn-danger btn-sm", type: "button" }, "Deactivate account") : null;
    if (deactivate) deactivate.addEventListener("click", () => busy(deactivate, async () => {
      if (!confirm(`Deactivate ${pp.id}? All tokens stop working and their tasks go back to the pool`)) return;
      try { await api("PATCH", `/api/v1/principals/${enc(pp.id)}`, { active: false }); dlg.close(); render(); }
      catch (e) { toast(e.message, true); }
    }));
    fill(body,
      h("div", { class: "row" }, h("span", { class: "mono muted" }, pp.id), pp.human ? h("span", { class: "dim" }, `works for ${pp.human}`) : null,
        pp.is_admin ? h("span", { class: "tag" }, icon("shield"), "hub admin") : null, pp.active ? null : h("span", { class: "tag" }, "deactivated"),
        pp.active ? h("a", { class: "btn btn-sm head-actions", href: isSelf ? "#/me" : `#/access/${enc(pp.id)}`, on: { click: () => dlg.close() } },
          icon("bot"), "Models and automation") : null),
      h("div", { class: "section" }, h("div", { class: "section-head" }, h("h3", { class: "section-title" }, "Access")), grants,
        !isSelf ? h("div", { class: "row section" }, addNs, addRole, addBtn) : null),
      h("div", { class: "section" }, h("div", { class: "section-head" }, h("h3", { class: "section-title" }, "Tokens")), tokens,
        pp.active ? h("div", { class: "row section" }, label, issue, humanBtn) : null),
      deactivate ? h("div", { class: "section" }, deactivate) : null);
  };
  draw(p);
}

// ---------- shared bits for the pages below ----------

const TOKEN_KINDS = { full: "Full", agent: "Model", human: "Human (web)" };

function humanCard(who, token) {
  return h("div", { class: "pass" },
    h("div", { class: "pass-head" },
      h("div", {}, h("div", { class: "muted" }, "Human token for"), h("h3", { class: "pass-title" }, who)),
      passSeal()),
    h("div", { class: "field" }, h("span", {}, "Token"), h("div", { class: "secret" }, h("code", {}, token), copyButton(token))),
    h("p", { class: "note" }, "Signs in to this web UI and approves secret changes the person's models ask for. It never opens MCP, so keep it away from agents"),
    h("p", { class: "note" }, "Shown once. Send it privately to the person it belongs to"));
}

// A button that runs `fn` once at a time and shows errors as a toast.
function act(label, fn, { cls = "", iconName = null, title = null } = {}) {
  const b = h("button", { class: `btn btn-sm ${cls}`.trim(), type: "button", title }, iconName ? icon(iconName) : null, label);
  b.addEventListener("click", () => busy(b, async () => {
    try { await fn(b); } catch (e) { toast(e.message, true); }
  }));
  return b;
}

function sectionHead(title, ...right) {
  const extra = right.flat().filter(Boolean);
  return h("div", { class: "section-head" }, h("h2", { class: "section-title" }, title),
    extra.length ? h("div", { class: "head-actions" }, extra) : null);
}

function untrustedQuote(u, label) {
  if (!u || !u.untrusted_text) return null;
  return h("div", { class: "quote" }, h("span", { class: "from" }, `${label} from ${u.from}`), u.untrusted_text);
}

// "90", "90s", "15m", "2h", "7d" → seconds; null when it cannot be read.
function secs(text) {
  const m = String(text).trim().match(/^(\d+)\s*([smhd]?)$/i);
  if (!m) return null;
  return Number(m[1]) * { "": 1, s: 1, m: 60, h: 3600, d: 86400 }[m[2].toLowerCase()];
}

function bytes(n) {
  if (n >= 1048576 && n % 1048576 === 0) return `${n / 1048576} MiB`;
  if (n >= 1024 && n % 1024 === 0) return `${n / 1024} KiB`;
  return `${n} B`;
}

const STATUS_ACTIONS = {
  start: ["Start", "play"], progress: ["Report progress", "clock"], submit: ["Submit for review", "check"],
  done: ["Mark done", "check"], block: ["Mark blocked", "circle-alert"], unblock: ["Unblock", "refresh-cw"],
  release: ["Give back to the pool", "arrow-left"], approve: ["Approve", "check"], request_changes: ["Request changes", "pencil"],
  reopen: ["Reopen", "refresh-cw"],
};

// ---------- inbox: everything that waits for this person ----------

async function inboxPage() {
  const r = await api("GET", "/api/v1/inbox");
  state.inbox = r.total;
  const head = h("header", { class: "page-head" },
    h("div", {}, h("h1", { class: "page-title" }, "Inbox"),
      h("div", { class: "page-sub" }, r.total ? `${r.total} waiting for you` : "Nothing waits for you")));
  const parts = [];
  if (!r.human_present) {
    parts.push(h("p", { class: "note bad" }, "This credential also opens MCP, so answers given with it count as your agent's, not yours"));
  }
  if (r.negotiations.length) {
    parts.push(h("section", { class: "section" }, sectionHead(`Proposals to answer · ${r.negotiations.length}`),
      h("div", { class: "inbox-list" }, r.negotiations.map((n) => inboxNegotiation(n)))));
  }
  const esc = r.escalated_to_admins || [];
  if (esc.length) {
    parts.push(h("section", { class: "section" }, sectionHead(`Escalated in your namespaces · ${esc.length}`),
      h("p", { class: "dim" }, "Members could not agree on a change that needs a person. As an admin you can apply one round's offer, or keep things as they are"),
      h("div", { class: "inbox-list" }, esc.map((n) => escalatedCard(n)))));
  }
  if (r.reviews.length) {
    parts.push(h("section", { class: "section" }, sectionHead(`Waiting for your review · ${r.reviews.length}`),
      h("div", { class: "inbox-list" }, r.reviews.map((t) => inboxReview(t)))));
  }
  const offers = r.offers || [];
  if (offers.length) {
    const given = offers.filter((o) => o.offer === "given_to_you");
    const open = offers.filter((o) => o.offer !== "given_to_you");
    if (given.length) {
      parts.push(h("section", { class: "section" }, sectionHead(`Given to you · ${given.length}`),
        h("div", { class: "inbox-list" }, given.map((t) => offerCard(t, r.your_models || [])))));
    }
    if (open.length) {
      parts.push(h("section", { class: "section" }, sectionHead(`Open in your areas · ${open.length}`),
        h("p", { class: "dim" }, "Take one, give it to a model, or decline it: declined tasks stay open for others and stop showing here"),
        h("div", { class: "inbox-list" }, open.map((t) => offerCard(t, r.your_models || [])))));
    }
  }
  if (r.secret_requests.length) {
    parts.push(h("section", { class: "section" }, sectionHead(`Secret changes your models ask for · ${r.secret_requests.length}`),
      h("div", { class: "inbox-list" }, r.secret_requests.map((x) => secretRequestCard(x)))));
  }
  if (!r.total && !offers.length) {
    parts.push(h("div", { class: "empty" }, "Tasks given to you, open work in your areas, proposals that need your answer, tasks to review and secret changes your models ask for show up here. ",
      h("a", { href: "#/me/notifications" }, "Get them in a messenger")));
  }
  return { node: h("div", {}, head, h("div", { class: "content" }, parts)) };
}

// "Take" for yourself (your coordinating model) or a chosen model; "Decline" back to the pool.
function takeControls(ns, t, models, { held = false, decline = true, onDone = render } = {}) {
  const list = models.filter((m) => m.id);
  if (held && !list.length && !decline) return null;
  const who = list.length ? select([["", list.length > 1 ? "Auto: coordinating model" : "You"], ...list.map((m) => [m.id, `${m.label || m.id}${m.online ? "" : " (offline)"}`])], "", { "aria-label": "Give to" }) : null;
  const note = decline ? input({ placeholder: "Note (optional, when you decline)", "aria-label": "Note" }) : null;
  const take = held && !list.length ? null : act(held ? "Give" : "Take", async () => {
    const agent = who ? who.value : "";
    await api("POST", `/api/v1/namespaces/${enc(ns)}/tasks/${enc(t.id)}/take`, agent ? { agent } : {});
    toast(agent ? `${t.id} went to ${agent}` : `${t.id} is yours`);
    onDone();
  }, { cls: "btn-primary", iconName: held ? "send" : "user-check" });
  const no = decline ? act("Decline", async () => {
    await api("POST", `/api/v1/namespaces/${enc(ns)}/tasks/${enc(t.id)}/decline`, { note: note.value.trim() });
    toast(`${t.id} is back in the pool`);
    onDone();
  }, { iconName: "circle-slash" }) : null;
  return h("div", { class: "row answer" }, note, who, take, no);
}

function offerCard(t, models) {
  const ns = t.namespace;
  const given = t.offer === "given_to_you";
  return h("article", { class: "card inbox-item" },
    h("div", { class: "card-head" }, h("span", { class: `dot ${t.status}` }),
      h("h4", {}, h("a", { href: `#/ns/${enc(ns)}/task/${enc(t.id)}` }, h("span", { class: "mono muted" }, t.id), " ", t.title)),
      h("span", { class: "head-actions muted" }, `${t.namespace_name || ns} · ${t.kind} · ${t.priority}${t.area ? ` · ${t.area}` : ""}`)),
    t.description ? h("p", { class: "dim clamp" }, t.description) : null,
    t.tracker ? h("div", { class: "row" }, icon("external-link"), h("a", { href: t.tracker.url, target: "_blank", rel: "noopener noreferrer" }, t.tracker.key)) : null,
    takeControls(ns, t, models, { held: given && models.length > 0 }));
}

function inboxNegotiation(n) {
  const ns = n.namespace;
  const offer = n.current_offer || {};
  const reason = input({ placeholder: "Note (the reason, when you reject)", "aria-label": "Note" });
  const answer = (label, action, cls) => act(label, async () => {
    if (action === "reject" && !reason.value.trim()) { reason.focus(); throw new Error("Say why you reject it"); }
    await api("POST", `/api/v1/namespaces/${enc(ns)}/negotiations/${enc(n.id)}/respond`, { round: n.round, action, note: reason.value.trim() });
    toast(`${n.id} ${action === "accept" ? "accepted" : action === "reject" ? "rejected" : "withdrawn"}`);
    render();
  }, { cls });
  const escalated = n.status === "escalated";
  return h("article", { class: "card inbox-item" },
    h("div", { class: "card-head" }, seal(n),
      h("h4", {}, h("a", { href: `#/ns/${enc(ns)}/negotiations/${enc(n.id)}` }, n.id)),
      h("span", { class: "dim" }, `${n.namespace_name || ns} · ${n.risk} change from ${n.proposer}`),
      h("span", { class: `head-actions ${escalated ? "err" : "muted"}` }, escalated ? "Your decision is needed" : `answer ${until(n.deadline)}`)),
    h("ul", { class: "changes" }, (offer.changes || []).map((c) => h("li", {}, describe(c, n.titles)))),
    untrustedQuote(offer.note, "note"),
    n.rule ? h("div", { class: "rule" }, humanTimes(n.rule)) : null,
    h("div", { class: "row answer" }, reason, answer("Accept", "accept", "btn-primary"), answer("Reject", "reject"),
      n.proposer === state.me.principal ? answer("Withdraw", "withdraw", "btn-quiet") : null));
}

function escalatedCard(n) {
  const ns = n.namespace;
  const offer = n.current_offer || {};
  return h("article", { class: "card inbox-item" },
    h("div", { class: "card-head" }, seal(n),
      h("h4", {}, h("a", { href: `#/ns/${enc(ns)}/negotiations/${enc(n.id)}` }, n.id)),
      h("span", { class: "dim" }, `${n.namespace_name || ns} · ${n.risk} change from ${n.proposer} · between ${(n.participants || []).join(", ")}`),
      h("span", { class: "head-actions err" }, "Needs a person")),
    h("ul", { class: "changes" }, (offer.changes || []).map((c) => h("li", {}, describe(c, n.titles)))),
    untrustedQuote(offer.note, "note"),
    resolveControls(n, ns));
}

function inboxReview(t) {
  const ns = t.namespace;
  const note = input({ placeholder: "Comment (what to change, when you send it back)", "aria-label": "Comment" });
  const answer = (label, action, cls) => act(label, async () => {
    await api("POST", `/api/v1/namespaces/${enc(ns)}/tasks/${enc(t.id)}/status`, { action, note: note.value.trim() });
    toast(`${t.id}: ${action === "approve" ? "approved" : "sent back"}`);
    render();
  }, { cls });
  return h("article", { class: "card inbox-item" },
    h("div", { class: "card-head" }, h("span", { class: "dot review" }),
      h("h4", {}, h("a", { href: `#/ns/${enc(ns)}/task/${enc(t.id)}` }, h("span", { class: "mono muted" }, t.id), " ", t.title)),
      h("span", { class: "head-actions muted" }, `${t.namespace_name || ns}${t.assignee ? ` · done by ${t.assignee}` : ""}`)),
    t.description ? h("p", { class: "dim clamp" }, t.description) : null,
    h("div", { class: "row answer" }, note, answer("Approve", "approve", "btn-primary"), answer("Request changes", "request_changes")));
}

function secretRequestCard(x, onDone = render) {
  const human = state.me.scope === "human";
  const note = input({ placeholder: "Note (optional)", "aria-label": "Note" });
  const decide = (label, verb, cls) => act(label, async () => {
    const r = await api("POST", `/api/v1/namespaces/${enc(x.namespace)}/secret-requests/${enc(x.id)}/${verb}`, { note: note.value.trim() });
    const st = r.request ? r.request.status : verb === "approve" ? "applied" : "rejected";
    toast(st === "failed" ? `Vault refused it: ${(r.request && r.request.error) || "see the request"}` : `${x.vault}:${x.path} ${st}`, st === "failed");
    onDone();
  }, { cls });
  return h("article", { class: "card inbox-item" },
    h("div", { class: "card-head" }, icon("lock", "icon-18"), h("h4", { class: "mono" }, `${x.vault}:${x.path}`),
      h("span", { class: "head-actions muted" }, `${x.namespace} · expires ${until(x.expires_at)}`)),
    h("dl", { class: "kv" },
      h("dt", {}, "Change"), h("dd", {}, x.summary),
      h("dt", {}, "Asked by"), h("dd", { class: "mono" }, x.agent ? `${x.requested_by} · model ${x.agent}` : x.requested_by),
      h("dt", {}, "Asked"), h("dd", {}, ago(x.created_at))),
    untrustedQuote(x.rationale, "reason"),
    h("div", { class: "row answer" }, note, human ? decide("Approve and write", "approve", "btn-primary") : null, decide("Reject", "reject")),
    human ? h("p", { class: "note" }, "Values are not shown here. Approving writes what your model sent to Vault")
      : h("p", { class: "note" }, "Approving needs your human token: sign in with it to approve. Rejecting works with any of your credentials"));
}

// ---------- one task ----------

async function taskDetail(ns, plan, id) {
  const [r, conns] = await Promise.all([
    api("GET", `/api/v1/namespaces/${enc(ns)}/tasks/${enc(id)}`),
    api("GET", `/api/v1/namespaces/${enc(ns)}/connectors`).catch(() => ({ connectors: [] })),
  ]);
  const t = r.task;
  const canWrite = plan.your_role !== "viewer";
  const note = input({ placeholder: "Note for the log: progress, the reason for a block, what to change", "aria-label": "Note" });
  const offerActs = ["take", "give", "decline"];
  const acts = r.your_actions || [];
  const offer = acts.some((a) => offerActs.includes(a))
    ? takeControls(ns, t, r.your_models || [], { held: acts.includes("give"), decline: acts.includes("decline") })
    : null;
  const moves = acts.filter((a) => !offerActs.includes(a)).map((a) => {
    const [label, ic] = STATUS_ACTIONS[a] || [a, "check"];
    return act(label, async () => {
      await api("POST", `/api/v1/namespaces/${enc(ns)}/tasks/${enc(t.id)}/status`, { action: a, note: note.value.trim(), expected_version: t.version });
      toast(`${t.id}: ${label.toLowerCase()}`);
      render();
    }, { cls: ["approve", "submit", "done", "start"].includes(a) ? "btn-primary" : "", iconName: ic });
  });
  const trackers = conns.connectors.filter((c) => c.enabled);
  let push = null;
  if (canWrite && trackers.length) {
    const which = trackers.length > 1 ? select(trackers.map((c) => [c.id, c.name]), trackers[0].id, { "aria-label": "Tracker" }) : null;
    push = h("div", { class: "row" }, which, act(trackers.length > 1 ? "Create an issue" : `Create an issue in ${trackers[0].name}`, async () => {
      const x = await api("POST", `/api/v1/namespaces/${enc(ns)}/tasks/${enc(t.id)}/push`, { connector_id: which ? which.value : trackers[0].id });
      if (x.linked) toast(x.newly_created ? `Created ${x.external_key}` : `Already linked to ${x.external_key}`);
      else toast(x.error ? `The tracker refused it, retrying: ${x.error}` : x.hint, Boolean(x.error));
    }, { iconName: "external-link" }));
  }
  const kv = (label, value, cls) => (value === null || value === undefined || value === "" ? [] : [h("dt", {}, label), h("dd", { class: cls || "" }, value)]);
  const deps = t.depends_on || [];
  const blocking = r.unfinished_dependencies || [];
  const depLink = (d) => h("a", { class: "mono", href: `#/ns/${enc(ns)}/task/${enc(d)}` }, d);
  return [
    h("div", { class: "row" }, h("a", { class: "btn btn-quiet btn-sm", href: `#/ns/${enc(ns)}` }, icon("arrow-left"), "Plan")),
    h("section", { class: "section task-head" },
      h("div", { class: "row" }, h("span", { class: `dot ${t.status}` }), h("span", { class: "mono muted" }, t.id), h("span", { class: "dim" }, t.status.replace("_", " "))),
      h("h2", { class: "task-title" }, t.title)),
    h("section", { class: "section task-grid" },
      h("div", {},
        t.description ? h("div", { class: "prose" }, t.description) : h("p", { class: "muted" }, "No description"),
        t.acceptance ? h("div", { class: "section" }, h("h3", { class: "section-title" }, "Done when"), h("div", { class: "prose" }, t.acceptance)) : null,
        t.blocked_reason ? h("div", { class: "quote" }, h("span", { class: "from" }, "blocked"), t.blocked_reason) : null),
      h("dl", { class: "kv" },
        kv("Area", t.area || "shared"),
        r.tracker ? kv("Tracker", h("a", { href: r.tracker.url, target: "_blank", rel: "noopener noreferrer" }, r.tracker.key)) : [], kv("Assignee", t.assignee ? (t.agent ? `${t.assignee} · ${t.agent}` : t.assignee) : "nobody yet"),
        kv("Priority", t.priority, "mono"), kv("Kind", t.kind), kv("Milestone", t.milestone, "mono"),
        kv("Lease", t.lease_until ? until(t.lease_until) : null), kv("Created by", t.created_by),
        kv("Updated", ago(t.updated_at)),
        deps.length ? [h("dt", {}, "Depends on"), h("dd", {}, deps.map((d, i) => [i ? ", " : "", depLink(d)]))] : [],
        blocking.length ? [h("dt", {}, "Not done yet"), h("dd", { class: "err" }, blocking.map((d, i) => [i ? ", " : "", depLink(d)]))] : [])),
    offer ? h("section", { class: "section" }, sectionHead(acts.includes("take") ? "Take it" : "Hand it on"), offer) : null,
    moves.length ? h("section", { class: "section" }, sectionHead("Your move"), h("div", { class: "row answer" }, note, moves)) : null,
    push ? h("section", { class: "section" }, sectionHead("Task tracker"), push) : null,
    r.negotiations.length ? h("section", { class: "section" }, sectionHead("Proposals about this task"),
      h("div", { class: "neg-list" }, r.negotiations.map((n) => h("a", { class: "neg-item", href: `#/ns/${enc(ns)}/negotiations/${enc(n.id)}` },
        seal(n), h("div", {}, h("div", {}, h("span", { class: "mono" }, n.id), " ", h("span", { class: "dim" }, n.proposer)),
          h("div", { class: "about clamp" }, ((n.current_offer && n.current_offer.changes) || []).map((c) => describe(c, n.titles)).join("; "))))))) : null,
    r.history.length ? h("section", { class: "section" }, sectionHead("History"),
      h("table", { class: "table" }, h("tbody", {}, r.history.slice().reverse().map((e) => h("tr", {},
        h("td", { class: "dim nowrap" }, ago(e.at)), h("td", { class: "mono dim" }, e.agent ? `${e.actor} · ${e.agent}` : e.actor),
        h("td", {}, e.summary)))))) : null,
  ];
}

// ---------- my models ----------

let catalogCache = null;
async function modelCatalog() {
  if (!catalogCache) catalogCache = (await api("GET", "/api/v1/model-catalog")).tools;
  return catalogCache;
}

function hubUrl() {
  return (state.me.public_url || location.origin).replace(/\/$/, "");
}

// A tool's MCP snippet for one namespace.
function connectSnippet(tool, conn, token) {
  return tool.connect
    .replaceAll("{name}", `concord-${conn.namespace}`)
    .replaceAll("{url}", conn.url || `${hubUrl()}/mcp/${conn.namespace}`)
    .replaceAll("{token}", token);
}

function snippetBlock(title, text, copyLabel = "Copy") {
  return h("div", { class: "cmd" },
    h("div", { class: "row" }, h("span", { class: "dim" }, title), copyButton(text, copyLabel)),
    h("pre", {}, text));
}

// How to connect a model's tool, for each namespace the person works in.
function connectPanel(tool, connections, token) {
  const list = connections || [];
  const shown = list.slice(0, 3);
  return h("div", { class: "stack" },
    h("p", { class: "dim" }, `${tool.connect_where}. One entry per namespace; the token is the same`),
    shown.map((c) => snippetBlock(`${tool.name} · ${c.namespace}`, connectSnippet(tool, c, token))),
    list.length > shown.length ? h("p", { class: "note" }, `${list.length - shown.length} more namespaces: the same with /mcp/<namespace>`) : null,
    list.length ? null : h("p", { class: "note" }, "You are not in any namespace yet: ask an admin to add you, then connect"));
}

// How to let concord start the tool for tasks handed to this model.
function runnerPanel(tool, model, token) {
  const tokenText = token || "<this model's token>";
  const get = `curl -fsSL ${hubUrl()}/agent.sh -o concord-agent && chmod +x concord-agent`;
  const run = `CONCORD_TOKEN=${tokenText} ./concord-agent run --dir ~/src/your-repo`;
  const cmd = tool.run ? tool.run.replace("{model}", model && /^[A-Za-z0-9._/:-]+$/.test(model) ? tool.model_flag.replace("{}", model) : "") : null;
  return h("div", { class: "stack" },
    h("p", { class: "dim" }, "concord-agent waits for tasks given to this model and starts the tool for each one, in the folder you choose. It needs sh and curl"),
    snippetBlock("1. Get it", get),
    snippetBlock("2. Run it in your repository", run),
    cmd ? h("p", { class: "note" }, "It starts: ", h("code", {}, cmd), tool.run_note ? `. ${tool.run_note}` : "")
      : h("p", { class: "note" }, `${tool.name} has no headless mode, so the script cannot start it by itself. Use --cmd with a command that can, or work on the tasks in ${tool.name} yourself`),
    h("p", { class: "note" }, "Task text comes from other people and their agents: run it in a checkout you are fine with it changing"));
}

function toolLine(x) {
  const parts = [x.tool_name || "", x.model || ""].filter(Boolean);
  return parts.join(" · ");
}

async function modelsPage(pid) {
  const own = !pid || pid === state.me.principal;
  const base = own ? "/api/v1/me" : `/api/v1/principals/${enc(pid)}`;
  const [m, s, cat, auto, who] = await Promise.all([
    api("GET", `${base}/models`), api("GET", `${base}/settings`), modelCatalog(),
    api("GET", `${base}/autotake`).catch(() => null),
    own ? null : api("GET", `/api/v1/principals/${enc(pid)}`).then((r) => r.principal).catch(() => null),
  ]);
  const me = state.me;
  const models = m.models.filter((x) => x.active).sort((a, b) => a.priority - b.priority);
  const manage = m.can_manage;
  const toolOf = (x) => cat.find((t) => t.id === (x.tool || "other")) || cat.find((t) => t.id === "other");
  const head = h("header", { class: "page-head" },
    h("div", {}, own ? null : h("a", { class: "back", href: "#/access" }, icon("arrow-left"), "People and tokens"),
      h("h1", { class: "page-title" }, own ? "My models" : `Models of ${who ? who.display_name : pid}`),
      h("div", { class: "page-sub" }, own
        ? "One token per tool or subscription. The first model online coordinates: it takes work from the plan and hands parts to the others"
        : "An account that works through its models. Set them up here with their automation and limits; it never has to sign in")),
    h("div", { class: "head-actions" },
      manage && models.length < m.max_models ? h("button", { class: "btn btn-primary", type: "button", on: { click: () => addModelDialog(cat, base) } }, icon("plus"), "Add a model") : null));
  const order = async (ids) => { await api("PUT", `${base}/models/order`, { order: ids }); render(); };
  const ids = models.map((x) => x.id);
  const swap = (i, j) => { const c = ids.slice(); [c[i], c[j]] = [c[j], c[i]]; return c; };
  const rows = models.map((x, i) => {
    const tool = toolOf(x);
    return h("tr", {},
      h("td", { class: "num" }, i + 1),
      h("td", {}, h("div", { class: "model-cell" }, toolMark(tool.icon, 22),
        h("div", { class: "cell-main" }, h("span", {}, x.label || x.id, " ", h("span", { class: "mono muted" }, x.id)),
          toolLine(x) ? h("span", { class: "muted" }, toolLine(x)) : null))),
      h("td", {}, h("div", { class: "row" },
        h("span", { class: "tag" }, h("span", { class: `dot ${x.online ? "done" : ""}` }), x.online ? "online" : "offline"),
        x.coordinator ? h("span", { class: "tag" }, icon("git-merge"), "coordinator") : null,
        x.running ? h("span", { class: "tag" }, icon("zap"), `running ${x.running}`) : null)),
      h("td", { class: "num" }, x.active_tasks),
      h("td", { class: "dim nowrap" }, ago(x.last_seen_at)),
      h("td", { class: "num" }, manage ? h("div", { class: "row end" },
        act("", () => order(swap(i, i - 1)), { cls: "btn-quiet icon-btn", iconName: "arrow-up", title: "Higher priority" }),
        act("", () => order(swap(i, i + 1)), { cls: "btn-quiet icon-btn", iconName: "arrow-down", title: "Lower priority" }),
        act("Connect", async () => {
          const conns = await api("GET", `${base}/connections`).catch(() => ({ connections: [] }));
          openDialog({
            title: `Connect ${x.label || x.id}`, wide: true,
            body: [h("p", { class: "note" }, "Put this model's token where it says <token>. Lost it? New token replaces it"),
              connectPanel(tool, conns.connections, "<token>")],
          });
        }, { cls: "btn-quiet", iconName: "link" }),
        act("Run tasks", async () => openDialog({ title: `Run ${x.label || x.id} on your machine`, wide: true, body: runnerPanel(tool, x.model, null) }),
          { cls: "btn-quiet", iconName: "terminal" }),
        act("Edit", async () => editModelDialog(x, cat, base), { cls: "btn-quiet", iconName: "pencil" })) : null));
  });
  // The first row cannot move up, the last cannot move down.
  for (const [i, tr] of rows.entries()) {
    const [up, down] = tr.querySelectorAll(".icon-btn");
    if (up && i === 0) up.disabled = true;
    if (down && i === rows.length - 1) down.disabled = true;
  }
  const table = models.length
    ? h("table", { class: "table" },
      h("thead", {}, h("tr", {}, h("th", { class: "num" }, "Priority"), h("th", {}, "Model"), h("th", {}, "State"),
        h("th", { class: "num" }, "Active tasks"), h("th", {}, "Last seen"), h("th", {}, ""))),
      h("tbody", {}, rows))
    : h("div", { class: "empty" }, own ? "No models yet. Add Claude Code, Codex, Gemini CLI or another tool: each gets its own token and works as you"
      : "No models yet. Add the tool this account works in: it gets a token for MCP and for concord-agent");
  const timeout = input({ value: dur(s.settings.coordinator_timeout_secs), class: "input mono narrow", "aria-label": "Coordinator timeout" });
  const saveTimeout = act("Save", async () => {
    const v = secs(timeout.value);
    if (!v) throw new Error("Write it like 90s, 10m or 1h");
    await api("PUT", `${base}/settings`, { coordinator_timeout_secs: v });
    toast("Saved");
  }, { cls: "btn-primary" });
  const canHuman = me.scope === "human" || me.is_admin;
  const humanLabel = input({ placeholder: "Label, e.g. phone", "aria-label": "Label" });
  return {
    node: h("div", {}, head, h("div", { class: "content" },
      h("section", { class: "section" }, table,
        models.length > 1 ? h("p", { class: "note" }, `Coordinator now: ${m.coordinator || "none online"}. When it is silent for ${dur(m.coordinator_timeout_secs)}, the next model by priority takes over with its tasks`) : null),
      manage && auto ? autoTakeSection(auto, models, base) : null,
      manage ? runnerSection(s.settings, base) : null,
      manage && models.length > 1 ? h("section", { class: "section" }, sectionHead("Hand-over"),
        h("div", { class: "row align-end" }, field("Coordinator silent for", timeout), saveTimeout),
        h("p", { class: "note" }, "Then the next model by priority becomes the coordinator and takes over its tasks")) : null,
      manage && own ? h("section", { class: "section" }, sectionHead("Human token"),
        h("p", { class: "dim" }, "A token only you hold: it signs in here and approves secret changes your models ask for. It never opens MCP, so no model can use it"),
        canHuman ? h("div", { class: "row" }, humanLabel, act("Issue a human token", async () => {
          const r = await api("POST", "/api/v1/me/tokens", { label: humanLabel.value.trim() });
          openDialog({ title: "Your human token", body: humanCard(me.display_name, r.token) });
        }, { iconName: "shield" })) : h("p", { class: "note" }, "Ask a hub admin for your first one (People and tokens → your account → Issue a human token)")) : null)),
  };
}

// How concord-agent starts the account's models: what for, how often, or not at all.
function runnerSection(st, base) {
  const attention = h("input", { type: "checkbox", checked: st.runner_attention });
  const paused = h("input", { type: "checkbox", checked: st.runner_paused });
  const max = input({ type: "number", min: 1, max: 500, value: st.max_runs_per_day, class: "input narrow", "aria-label": "Starts a day" });
  const save = act("Save", async () => {
    await api("PUT", `${base}/settings`, { runner_attention: attention.checked, runner_paused: paused.checked, max_runs_per_day: Number(max.value) || 40 });
    toast("Saved");
    render();
  }, { cls: "btn-primary" });
  return h("section", { class: "section" },
    sectionHead("Running", st.runner_paused ? h("span", { class: "tag" }, icon("circle-slash"), "paused") : null),
    h("p", { class: "dim" }, "How concord-agent starts these models on a machine: for the tasks they hold, and for what waits for this account"),
    h("div", { class: "check-list" },
      h("label", { class: "check" }, attention, h("span", {}, h("span", {}, "Also answer proposals, review others' work and read messages"),
        h("small", { class: "muted" }, "The coordinating model is started for them. Each proposal or review starts it at most twice, each message once"))),
      h("label", { class: "check" }, paused, h("span", {}, h("span", {}, "Pause"),
        h("small", { class: "muted" }, "Nothing new starts. Runs already going finish")))),
    h("div", { class: "row align-end section" }, field("Starts a day, per model", max), save));
}

// Token, connect snippets and the runner, right after a token is issued.
function tokenResult(tool, model, r) {
  return h("div", { class: "stack" },
    h("div", { class: "field" }, h("span", {}, "Token"), h("div", { class: "secret" }, h("code", {}, r.token), copyButton(r.token))),
    h("p", { class: "note" }, "Shown once. It works only for MCP and the runner, as this model"),
    h("h3", { class: "section-title" }, "Connect"),
    connectPanel(tool, r.connections && r.connections.connections ? r.connections.connections : r.connections, r.token),
    h("h3", { class: "section-title" }, "Run tasks on your machine"),
    runnerPanel(tool, model.model, r.token));
}

// Not a <label>: clicking its title would press the first tool.
function pickerField(picker) {
  return h("div", { class: "field" }, h("span", {}, "Tool"), picker);
}

// Tool picker: a grid of tools with their marks.
function toolPicker(cat, current, onPick) {
  const grid = h("div", { class: "tool-grid", role: "radiogroup", "aria-label": "Tool" });
  const draw = (sel) => fill(grid, cat.map((t) => {
    const b = h("button", { type: "button", class: "tool-choice", role: "radio", "aria-checked": t.id === sel ? "true" : "false" },
      toolMark(t.icon, 24), h("span", { class: "tool-name" }, t.name), h("span", { class: "muted" }, t.vendor || "Your own"));
    b.addEventListener("click", () => { draw(t.id); onPick(t); });
    return b;
  }));
  draw(current);
  return grid;
}

// Model field: the tool's known models in a list (with "Another model…"), or free text.
function modelField(tool, value) {
  const box = h("div", { class: "stack-tight" });
  const text = input({ class: "input mono", placeholder: tool.model_hint || "model name", value: value || "", "aria-label": "Model" });
  if (!tool.models.length) {
    fill(box, text);
    return { node: box, value: () => text.value.trim() };
  }
  const known = tool.models.some((m) => m.id === value);
  const pick = select([["", `Default (${tool.model_hint || "the tool's own"})`], ...tool.models.map((m) => [m.id, m.label]), ["__other", "Another model…"]],
    value ? (known ? value : "__other") : "", { "aria-label": "Model" });
  const sync = () => { text.classList.toggle("hidden", pick.value !== "__other"); };
  pick.addEventListener("change", () => { sync(); if (pick.value === "__other") text.focus(); });
  if (known) text.value = "";
  sync();
  fill(box, pick, text);
  return { node: box, value: () => (pick.value === "__other" ? text.value.trim() : pick.value) };
}

function addModelDialog(cat, base = "/api/v1/me") {
  let tool = cat[0];
  const label = input({ placeholder: "optional: e.g. Claude (work)" });
  const modelBox = h("div", {});
  let model = modelField(tool, "");
  const id = input({ class: "input mono", placeholder: "made from the model", autocomplete: "off" });
  const note = h("p", { class: "note" }, "Each model gets its own token and works as you. Order them on the page: the first one online coordinates");
  const drawModel = () => { model = modelField(tool, ""); fill(modelBox, field("Model", model.node)); };
  const picker = toolPicker(cat, tool.id, (t) => { tool = t; drawModel(); });
  drawModel();
  const more = h("details", { class: "more" }, h("summary", {}, "Id"), field("Id", id, "Lowercase letters, digits and dashes. Leave empty to make one from the model"));
  const dlg = openDialog({
    title: "Add a model",
    wide: true,
    body: [pickerField(picker), h("div", { class: "form-grid" }, modelBox, field("Name", label)), more, note],
    actions: (close) => {
      const ok = h("button", { class: "btn btn-primary", type: "button" }, "Add and issue a token");
      ok.addEventListener("click", () => busy(ok, async () => {
        try {
          const body = { tool: tool.id, model: model.value(), label: label.value.trim() };
          if (id.value.trim()) body.id = id.value.trim();
          const r = await api("POST", `${base}/models`, body);
          dlg.dlg.querySelector("h2").textContent = `${r.model.label || r.model.id} is ready`;
          dlg.body.replaceChildren(tokenResult(tool, r.model, r));
          dlg.dlg.querySelector(".dlg-foot").replaceChildren(h("button", { class: "btn btn-primary", type: "button", on: { click: () => { close(); render(); } } }, "Done"));
        } catch (e) { note.className = "note bad"; note.textContent = e.message; }
      }));
      return [h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"), ok];
    },
  });
}

function editModelDialog(x, cat, base = "/api/v1/me") {
  let tool = cat.find((t) => t.id === (x.tool || "other")) || cat[cat.length - 1];
  const label = input({ value: x.label || "" });
  const modelBox = h("div", {});
  let model = modelField(tool, x.model);
  const drawModel = (v) => { model = modelField(tool, v); fill(modelBox, field("Model", model.node)); };
  const picker = toolPicker(cat, tool.id, (t) => { tool = t; drawModel(""); });
  drawModel(x.model);
  const note = h("p", { class: "note" }, "Changing the tool or the model keeps the token");
  const dlg = openDialog({
    title: `Edit ${x.label || x.id}`,
    wide: true,
    body: [pickerField(picker), h("div", { class: "form-grid" }, modelBox, field("Name", label)), note],
    actions: (close) => [
      act("Remove", async () => {
        if (!confirm(`Remove ${x.id}? Its token stops working and its tasks go to your coordinating model`)) return;
        await api("DELETE", `${base}/models/${enc(x.id)}`);
        close();
        render();
      }, { cls: "btn-quiet btn-danger", iconName: "trash-2" }),
      act("New token", async () => {
        if (!confirm(`Replace the token of ${x.id}? The old one stops working right away`)) return;
        const r = await api("POST", `${base}/models/${enc(x.id)}/token`);
        dlg.dlg.querySelector("h2").textContent = `New token for ${x.label || x.id}`;
        dlg.body.replaceChildren(tokenResult(tool, x, r));
        dlg.dlg.querySelector(".dlg-foot").replaceChildren(h("button", { class: "btn btn-primary", type: "button", on: { click: () => { close(); render(); } } }, "Done"));
      }, { cls: "btn-quiet", iconName: "key-round" }),
      h("span", { class: "grow" }),
      h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"),
      act("Save", async () => {
        await api("PATCH", `${base}/models/${enc(x.id)}`, { label: label.value.trim(), tool: tool.id, model: model.value() });
        close();
        render();
      }, { cls: "btn-primary" }),
    ],
  });
}

// ---------- auto-take ----------

const PRIORITIES = [["p0", "p0 only"], ["p1", "p1 and higher"], ["p2", "p2 and higher"], ["p3", "Any priority"]];

function autoTakeForm(rule, auto, models, ns, base = "/api/v1/me") {
  const on = h("input", { type: "checkbox", checked: rule.enabled });
  const sources = auto.sources.map((x) => [x.id, h("input", { type: "checkbox", checked: rule.sources.includes(x.id) }), x.label]);
  const kinds = auto.kinds.map((k) => [k, h("input", { type: "checkbox", checked: rule.kinds.includes(k) })]);
  const prio = select(PRIORITIES, rule.min_priority, { "aria-label": "Priority" });
  const target = select([["", "Auto: the coordinating model"], ...models.map((x) => [x.id, x.label || x.id])], rule.target, { "aria-label": "Model" });
  const max = input({ type: "number", min: 1, max: 20, value: rule.max_active, class: "input narrow", "aria-label": "At most" });
  const save = act("Save", async () => {
    await api("PUT", `${base}/autotake`, {
      namespace: ns, enabled: on.checked,
      sources: sources.filter(([, b]) => b.checked).map(([id]) => id),
      kinds: kinds.filter(([, b]) => b.checked).map(([k]) => k),
      min_priority: prio.value, target: target.value, max_active: Number(max.value) || 2,
    });
    toast("Saved");
    render();
  }, { cls: "btn-primary" });
  return h("div", { class: "autotake" },
    h("div", { class: "check-list" }, h("label", { class: "check" }, on, h("span", {}, h("span", {}, "Take work on my behalf"),
      h("small", { class: "muted" }, "Only while one of your models is online. Declined tasks and tasks your models dropped today are skipped")))),
    h("div", { class: "field" }, h("span", {}, "Which tasks"),
      h("div", { class: "check-list" }, sources.map(([, box, text]) => h("label", { class: "check" }, box, h("span", {}, text))))),
    h("div", { class: "field" }, h("span", {}, "Kinds (none ticked: every kind)"),
      h("div", { class: "row" }, kinds.map(([k, box]) => h("label", { class: "check inline" }, box, h("span", {}, k))))),
    h("div", { class: "form-grid three" }, field("Priority", prio), field("Give to", target), field("At most at once", max)),
    h("div", { class: "row" }, save));
}

function autoTakeSection(auto, models, base = "/api/v1/me") {
  const overrides = auto.namespaces.map((o) => {
    const name = (auto.your_namespaces.find((n) => n.id === o.namespace) || { name: o.namespace }).name;
    return h("div", { class: "card" },
      h("div", { class: "card-head" }, h("h4", {}, name), h("span", { class: "mono muted" }, o.namespace),
        h("span", { class: "head-actions" }, act("Use the default", async () => {
          await api("PUT", `${base}/autotake`, { namespace: o.namespace, reset: true });
          render();
        }, { cls: "btn-quiet" }))),
      autoTakeForm(o, auto, models, o.namespace, base));
  });
  const free = auto.your_namespaces.filter((n) => !auto.namespaces.some((o) => o.namespace === n.id));
  const addNs = free.length ? select(free.map((n) => [n.id, n.name]), free[0].id, { "aria-label": "Namespace" }) : null;
  const addBox = h("div", {});
  return h("section", { class: "section" },
    sectionHead("Auto-take",
      addNs ? [addNs, act("Rule for a namespace", async () => {
        fill(addBox, h("div", { class: "card" }, h("div", { class: "card-head" }, h("h4", {}, addNs.selectedOptions[0].textContent)),
          autoTakeForm({ ...auto.default, enabled: true }, auto, models, addNs.value, base)));
      }, { iconName: "plus" })] : null),
    h("p", { class: "dim" }, "Off by default. When on, concord takes matching tasks for you and gives them to a model; with concord-agent running, the model starts on them by itself"),
    h("div", { class: "card" }, autoTakeForm(auto.default, auto, models, "*", base)),
    h("div", { class: "cards one" }, overrides), addBox);
}

// ---------- notifications in messengers ----------

const KIND_LABELS = { telegram: "Telegram", slack: "Slack", discord: "Discord", matrix: "Matrix" };

async function notificationsPage() {
  const d = await api("GET", "/api/v1/me/messengers");
  const head = h("header", { class: "page-head" },
    h("div", {}, h("h1", { class: "page-title" }, "Notifications"),
      h("div", { class: "page-sub" }, "Tasks given to you or new in your areas, with Take / Decline, plus proposals, reviews and messages, in Telegram, Slack, Discord or Matrix")));
  const me = state.me;
  const whoNote = h("p", { class: "note" }, "These settings belong to ", h("strong", {}, me.display_name), " (", h("span", { class: "mono" }, me.principal), ")",
    me.is_admin && me.scope !== "human" ? ". To set up another person's notifications, sign in with that person's token" : "");
  const links = d.links.length
    ? h("table", { class: "table" },
      h("thead", {}, h("tr", {}, h("th", {}, "Messenger"), h("th", {}, "Account"), h("th", {}, "Secret approvals"), h("th", {}, "Linked"), h("th", {}, ""))),
      h("tbody", {}, d.links.map((l) => h("tr", {},
        h("td", {}, h("div", { class: "cell-main" }, h("span", {}, KIND_LABELS[l.kind] || l.kind), h("span", { class: "muted" }, l.bot))),
        h("td", { class: "mono" }, l.account),
        h("td", { class: "dim" }, l.can_approve_secrets ? h("span", { class: "tag" }, icon("shield"), "can approve") : "reject only"),
        h("td", { class: "dim" }, ago(l.linked_at)),
        h("td", { class: "num" }, h("div", { class: "row end" },
          act("Send a test", async () => { const r = await api("POST", `/api/v1/me/messengers/links/${enc(l.id)}/test`); toast(r.ok === false ? `Failed: ${r.detail}` : "Sent", r.ok === false); }, { cls: "btn-quiet" }),
          act("Unlink", async () => {
            if (!confirm(`Stop sending to this ${KIND_LABELS[l.kind] || l.kind} account?`)) return;
            await api("DELETE", `/api/v1/me/messengers/links/${enc(l.id)}`);
            render();
          }, { cls: "btn-quiet btn-danger" })))))))
    : h("div", { class: "empty" }, "No messenger linked yet");
  let connect;
  if (!d.bots.length) {
    const adminOf = (state.me.namespaces || []).filter((n) => n.role === "admin");
    let how;
    if (state.me.is_admin) {
      how = h("div", { class: "row" }, act("Add a bot", async () => {
        const bots = await api("GET", "/api/v1/messenger-bots");
        botDialog("/api/v1/messenger-bots", bots.kinds);
      }, { cls: "btn-primary", iconName: "plus" }), h("span", { class: "dim" }, "Telegram is the quickest: a token from @BotFather, nothing else to open"));
    } else if (adminOf.length) {
      how = h("div", { class: "row" }, adminOf.slice(0, 3).map((n) =>
        h("a", { class: "btn btn-quiet", href: `#/ns/${enc(n.id)}/messengers` }, icon("plus"), `Add a bot to ${n.name}`)));
    } else {
      how = h("p", { class: "note" }, "Ask a hub admin to add a bot (Hub settings → Messenger bots); then link your account here");
    }
    connect = h("div", { class: "card empty-card" },
      h("div", { class: "card-head" }, icon("bell", "icon-18"), h("h4", {}, "No messenger bot yet")),
      h("p", { class: "dim" }, "Notifications come from a bot in Telegram, Slack, Discord or Matrix. Once there is one, link your account to it here"),
      how);
  } else {
    const bot = select(d.bots.map((b) => [b.id, `${KIND_LABELS[b.kind] || b.kind} · ${b.name}${b.namespace ? ` (${b.namespace})` : ""}`]), d.bots[0].id, { "aria-label": "Bot" });
    connect = h("div", { class: "row" }, bot, act("Link an account", () => linkDialog(d.bots.find((b) => b.id === bot.value), d.human_token), { cls: "btn-primary", iconName: "link" }));
  }
  const overrides = d.namespaces.map((o) => {
    const name = (d.your_namespaces.find((n) => n.id === o.namespace) || { name: o.namespace }).name;
    return h("div", { class: "card" },
      h("div", { class: "card-head" }, h("h4", {}, name), h("span", { class: "mono muted" }, o.namespace),
        h("span", { class: "head-actions" }, act("Use the default", async () => {
          await api("PUT", "/api/v1/me/notifications", { namespace: o.namespace, reset: true });
          render();
        }, { cls: "btn-quiet" }))),
      prefsForm(o, d.events, o.namespace));
  });
  const free = d.your_namespaces.filter((n) => !d.namespaces.some((o) => o.namespace === n.id));
  const addNs = free.length ? select(free.map((n) => [n.id, n.name]), free[0].id, { "aria-label": "Namespace" }) : null;
  const addBox = h("div", {});
  return {
    node: h("div", {}, head, h("div", { class: "content" },
      whoNote,
      h("section", { class: "section" }, sectionHead("Linked accounts"), links, h("div", { class: "section" }, connect)),
      h("section", { class: "section" }, sectionHead("What to send"),
        h("div", { class: "card" }, prefsForm(d.default, d.events, "*"))),
      h("section", { class: "section" }, sectionHead("Rules for one namespace",
        addNs ? [addNs, act("Add a rule", async () => {
          fill(addBox, h("div", { class: "card" }, h("div", { class: "card-head" }, h("h4", {}, addNs.selectedOptions[0].textContent)),
            prefsForm(d.default, d.events, addNs.value)));
        }, { iconName: "plus" })] : null),
        overrides.length || free.length ? null : h("p", { class: "muted" }, "Every namespace uses the settings above"),
        h("div", { class: "cards one" }, overrides), addBox))),
  };
}

function prefsForm(p, events, ns) {
  const boxes = events.map((e) => [e.id, h("input", { type: "checkbox", checked: p.events.includes(e.id) })]);
  const replies = h("input", { type: "checkbox", checked: p.allow_replies });
  const muted = h("input", { type: "checkbox", checked: p.muted });
  const label = { attention: "Waiting for you", my_tasks: "My tasks", messages: "Messages to me", area: "My areas", plan: "The plan", everything: "Everything" };
  const save = act("Save", async () => {
    await api("PUT", "/api/v1/me/notifications", {
      namespace: ns, events: boxes.filter(([, b]) => b.checked).map(([id]) => id), allow_replies: replies.checked, muted: muted.checked,
    });
    toast("Saved");
    render();
  }, { cls: "btn-primary" });
  return h("div", { class: "prefs" },
    h("div", { class: "check-list" }, boxes.map(([id, box]) => {
      const e = events.find((x) => x.id === id);
      return h("label", { class: "check" }, box, h("span", {}, h("span", {}, label[id] || id), h("small", { class: "muted" }, e.label.replace(/^[^:]{1,40}:\s*/, ""))));
    })),
    h("div", { class: "check-list" },
      h("label", { class: "check" }, replies, h("span", {}, h("span", {}, "Answer from the messenger"),
        h("small", { class: "muted" }, "Buttons and replies: take, decline or give tasks to a model, accept or reject proposals, approve reviews, reject secret changes, answer messages. Off: notifications only"))),
      h("label", { class: "check" }, muted, h("span", {}, h("span", {}, "Pause"), h("small", { class: "muted" }, "Send nothing until I turn it back on")))),
    h("div", { class: "row" }, save));
}

async function linkDialog(bot, human) {
  const r = await api("POST", "/api/v1/me/messengers/code", { bot_id: bot.id });
  openDialog({
    title: `Link ${KIND_LABELS[bot.kind] || bot.kind}`,
    body: [
      h("div", { class: "code-big mono" }, r.code, copyButton(r.code)),
      h("p", {}, r.how),
      r.open ? h("div", { class: "row" }, h("a", { class: "btn btn-primary", href: r.open, target: "_blank", rel: "noopener noreferrer" }, icon("external-link"), "Open the bot")) : null,
      h("p", { class: "note" }, `The code works once, ${until(r.expires_at)}.`),
      h("p", { class: "note" }, r.can_approve_secrets
        ? "You signed in with your human token, so this account can also approve secret changes"
        : human ? "" : "This account will reject secret changes but not approve them. To approve from the messenger, sign in with your human token and link again"),
    ],
    actions: (close) => [h("button", { class: "btn btn-primary", type: "button", on: { click: () => { close(); render(); } } }, "Done")],
  });
}

// ---------- messenger bots (hub admins: every namespace; namespace admins: their own) ----------

const BOT_HELP = {
  telegram: "Create a bot with @BotFather and paste its token. The hub polls Telegram, no public address needed",
  slack: "Create a Slack app with a bot token (chat:write, im:write), turn on Interactivity and Event Subscriptions (message.im) with the webhook address shown after saving",
  discord: "Create an application with a bot, then set Interactions Endpoint URL to the webhook address shown after saving. People link with /link <code>",
  matrix: "Register an account for the bot on your homeserver and paste its access token. The hub syncs, no public address needed",
};
const SECRET_LABELS = { token: "Bot token", bot_token: "Bot token", signing_secret: "Signing secret", access_token: "Access token" };
const CONFIG_LABELS = { application_id: "Application id", public_key: "Public key (hex)", api_base: "Homeserver address" };

function webhookUrl(path) {
  return (state.me.public_url || location.origin).replace(/\/$/, "") + path;
}

function botCard(b, kinds) {
  const kind = KIND_LABELS[b.kind] || b.kind;
  const account = b.config.username ? `@${b.config.username}` : b.config.user_id || "test it to fill";
  return h("article", { class: "card" },
    h("div", { class: "card-head" }, icon("message-square", "icon-18"), h("h4", {}, b.name),
      h("span", { class: "head-actions muted" }, b.enabled ? kind : `${kind} · paused`)),
    h("dl", { class: "kv" },
      h("dt", {}, "Account"), h("dd", { class: "mono" }, account),
      h("dt", {}, "Credentials"), h("dd", { class: "mono" }, b.credentials || "not set"),
      h("dt", {}, "Incoming"), h("dd", {}, b.webhook ? h("div", { class: "copyline" }, h("code", {}, webhookUrl(b.webhook)), copyButton(webhookUrl(b.webhook))) : "polling"),
      h("dt", {}, "Last OK"), h("dd", {}, b.last_ok_at ? ago(b.last_ok_at) : "not yet"),
      b.last_error ? h("dt", {}, "Error") : null, b.last_error ? h("dd", { class: "err" }, b.last_error) : null),
    h("div", { class: "row" },
      act("Test", async () => { const r = await api("POST", `/api/v1/messenger-bots/${enc(b.id)}/test`); toast(r.ok ? `OK: ${r.detail}` : `Failed: ${r.detail}`, !r.ok); render(); }, { cls: "btn-quiet", iconName: "play" }),
      act(b.enabled ? "Pause" : "Resume", async () => { await api("PATCH", `/api/v1/messenger-bots/${enc(b.id)}`, { enabled: !b.enabled }); render(); }, { cls: "btn-quiet" }),
      act("Edit", async () => botDialog(null, kinds, b), { cls: "btn-quiet", iconName: "pencil" }),
      act("Delete", async () => {
        if (!confirm(`Delete ${b.name}? Linked accounts and channels on it stop getting messages`)) return;
        await api("DELETE", `/api/v1/messenger-bots/${enc(b.id)}`);
        render();
      }, { cls: "btn-quiet btn-danger", iconName: "trash-2" })));
}

// `createUrl` is where a new bot goes (hub-wide or one namespace's); `existing` edits one.
function botDialog(createUrl, kinds, existing) {
  const editing = Boolean(existing);
  let kind = existing ? existing.kind : kinds[0].kind;
  const name = input({ value: existing ? existing.name : "", placeholder: "concord" });
  const switcher = h("div", { class: "segmented", role: "group", "aria-label": "Messenger" });
  const fields = h("div", { class: "form-grid" });
  const help = h("p", { class: "note" });
  const note = h("p", { class: "note" });
  let secretInputs = {};
  let configInputs = {};
  const draw = () => {
    const k = kinds.find((x) => x.kind === kind);
    switcher.replaceChildren(...kinds.map((x) => {
      const b = h("button", { type: "button", "aria-pressed": x.kind === kind ? "true" : "false", disabled: editing && x.kind !== kind }, KIND_LABELS[x.kind] || x.kind);
      b.addEventListener("click", () => { kind = x.kind; draw(); });
      return b;
    }));
    secretInputs = Object.fromEntries(k.secret.map((s) => [s, input({ type: "password", autocomplete: "off", class: "input mono", placeholder: editing ? "unchanged" : "" })]));
    const cfgKeys = [...k.config];
    if (!cfgKeys.includes("api_base")) cfgKeys.push("api_base");
    const cfg = existing ? existing.config : {};
    configInputs = Object.fromEntries(cfgKeys.map((c) => [c, input({ class: "input mono", value: cfg[c] || "" })]));
    fill(fields,
      Object.entries(secretInputs).map(([s, el]) => field(SECRET_LABELS[s] || s, el, "Stored encrypted, never shown again")),
      Object.entries(configInputs).map(([c, el]) => field(c === "api_base" && kind !== "matrix" ? "API address" : CONFIG_LABELS[c] || c, el,
        c === "api_base" ? (kind === "matrix" ? "Required: https://matrix.example.org" : "Leave empty for the public service") : null)));
    help.textContent = BOT_HELP[kind] || "";
  };
  draw();
  openDialog({
    title: editing ? `Edit ${existing.name}` : "Add a messenger bot",
    wide: true,
    body: [editing ? null : switcher, help, h("div", { class: "form-grid" }, h("div", { class: "wide" }, field("Name", name))), fields, note],
    actions: (close) => {
      const ok = h("button", { class: "btn btn-primary", type: "button" }, editing ? "Save" : "Add and test");
      ok.addEventListener("click", () => busy(ok, async () => {
        const secret = {};
        for (const [k, el] of Object.entries(secretInputs)) if (el.value.trim()) secret[k] = el.value.trim();
        const config = {};
        for (const [k, el] of Object.entries(configInputs)) if (el.value.trim()) config[k] = el.value.trim();
        if (existing) for (const k of ["username", "user_id", "poll_timeout_secs"]) if (existing.config[k] !== undefined) config[k] = existing.config[k];
        try {
          let id;
          if (editing) {
            await api("PATCH", `/api/v1/messenger-bots/${enc(existing.id)}`, {
              name: name.value.trim() || undefined, config, secret: Object.keys(secret).length ? secret : undefined,
            });
            id = existing.id;
          } else {
            id = (await api("POST", createUrl, { kind, name: name.value.trim(), config, secret })).bot.id;
          }
          const t = await api("POST", `/api/v1/messenger-bots/${enc(id)}/test`);
          if (t.ok) { close(); toast(`OK: ${t.detail}`); render(); }
          else { note.className = "note bad"; note.textContent = `Saved, but the messenger answered: ${t.detail}`; }
        } catch (e) { note.className = "note bad"; note.textContent = e.message; }
      }));
      return [h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"), ok];
    },
  });
}

async function messengersTab(ns) {
  const d = await api("GET", `/api/v1/namespaces/${enc(ns)}/messengers`);
  const bots = d.bots;
  const usable = [...bots.filter((b) => b.enabled !== false), ...(d.hub_bots || [])];
  const evLabel = Object.fromEntries(d.channel_events.map((e) => [e.id, e.label]));
  const channels = d.channels || [];
  const rows = channels.map((c) => {
    const on = h("input", { type: "checkbox", checked: c.enabled, "aria-label": "Enabled" });
    on.addEventListener("change", async () => {
      try { await api("PATCH", `/api/v1/namespaces/${enc(ns)}/messenger-channels/${enc(c.id)}`, { enabled: on.checked }); toast(on.checked ? "Resumed" : "Paused"); }
      catch (e) { toast(e.message, true); on.checked = !on.checked; }
    });
    return h("tr", {},
      h("td", {}, h("div", { class: "cell-main" }, h("span", {}, c.name || c.chat), h("span", { class: "mono muted" }, `${KIND_LABELS[c.kind] || c.kind} · ${c.chat}`))),
      h("td", {}, h("div", { class: "row" }, c.events.map((e) => h("span", { class: "tag", title: evLabel[e] || e }, e)))),
      h("td", {}, h("label", { class: "check" }, on, "on")),
      h("td", { class: "num" }, act("Remove", async () => {
        if (!confirm(`Stop posting to ${c.name || c.chat}?`)) return;
        await api("DELETE", `/api/v1/namespaces/${enc(ns)}/messenger-channels/${enc(c.id)}`);
        render();
      }, { cls: "btn-quiet btn-danger" })));
  });
  return [
    h("section", { class: "section" },
      sectionHead("Team channels",
        usable.length ? h("button", { class: "btn btn-primary", type: "button", on: { click: () => channelDialog(ns, usable, d.channel_events) } }, icon("plus"), "Add a channel") : null),
      h("p", { class: "dim" }, "A group chat or channel that follows this namespace. Personal notifications are set by each person in Notifications"),
      rows.length ? h("table", { class: "table" },
        h("thead", {}, h("tr", {}, h("th", {}, "Channel"), h("th", {}, "Events"), h("th", {}, "Posting"), h("th", {}, ""))),
        h("tbody", {}, rows)) : h("div", { class: "empty" }, usable.length ? "No channels yet" : "Add a bot first, or ask a hub admin for a hub-wide one")),
    h("section", { class: "section" },
      sectionHead("Bots of this namespace",
        h("button", { class: "btn", type: "button", on: { click: () => botDialog(`/api/v1/namespaces/${enc(ns)}/messenger-bots`, d.kinds) } }, icon("plus"), "Add a bot")),
      (d.hub_bots || []).length ? h("p", { class: "note" }, `Hub-wide bots work here too: ${d.hub_bots.map((b) => `${b.name} (${KIND_LABELS[b.kind] || b.kind})`).join(", ")}`) : null,
      bots.length ? h("div", { class: "cards" }, bots.map((b) => botCard(b, d.kinds))) : h("div", { class: "empty" }, "No bots of its own")),
  ];
}

function channelDialog(ns, bots, events) {
  const bot = select(bots.map((b) => [b.id, `${KIND_LABELS[b.kind] || b.kind} · ${b.name}`]), bots[0].id);
  const chat = input({ class: "input mono" });
  const name = input({ placeholder: "#shop-dev" });
  const defaults = ["tasks", "negotiations", "plan"];
  const boxes = events.map((e) => [e.id, h("input", { type: "checkbox", checked: defaults.includes(e.id) })]);
  const hint = h("small", {});
  const hints = {
    telegram: ["-1001234567890", "Add the bot to the group first; the id starts with -100"],
    slack: ["C0123ABCD", "Channel id from its details; invite the bot to the channel"],
    discord: ["123456789012345678", "Channel id (Developer Mode → Copy Channel ID); the bot must see the channel"],
    matrix: ["!abcdef:example.org", "Room id; the bot joins on its own if it is invited"],
  };
  const setHint = () => {
    const k = (bots.find((b) => b.id === bot.value) || {}).kind;
    const [ph, text] = hints[k] || ["", ""];
    chat.placeholder = ph;
    hint.textContent = text;
  };
  bot.addEventListener("change", setHint);
  setHint();
  const note = h("p", { class: "note" });
  openDialog({
    title: "Add a team channel",
    body: [h("div", { class: "form-grid" },
      field("Bot", bot), h("label", { class: "field" }, h("span", {}, "Chat"), chat, hint),
      h("div", { class: "wide" }, field("Name", name))),
    h("div", { class: "check-list" }, boxes.map(([id, box]) => h("label", { class: "check" }, box, (events.find((e) => e.id === id) || {}).label || id))),
    note],
    actions: (close) => {
      const ok = h("button", { class: "btn btn-primary", type: "button" }, "Add and send a test");
      ok.addEventListener("click", () => busy(ok, async () => {
        try {
          const r = await api("POST", `/api/v1/namespaces/${enc(ns)}/messenger-channels`, {
            bot_id: bot.value, chat: chat.value.trim(), name: name.value.trim(), events: boxes.filter(([, b]) => b.checked).map(([id]) => id),
          });
          close();
          toast(r.test_message === "sent" ? "Added; a test message is in the chat" : `Added, but the test failed: ${r.test_message}`, r.test_message !== "sent");
          render();
        } catch (e) { note.className = "note bad"; note.textContent = e.message; }
      }));
      return [h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"), ok];
    },
  });
  chat.focus();
}

// ---------- secrets in HashiCorp Vault ----------

const SECRET_STATUS = { pending: "waiting", applied: "written", rejected: "rejected", expired: "expired", failed: "failed", conflict: "changed meanwhile" };

// Who sets things up in a namespace, for people who cannot: its admins by name.
function adminsOf(plan) {
  const names = plan.team.filter((m) => m.role === "admin").map((m) => m.display_name);
  return names.length ? `a namespace admin (${names.join(", ")}) or a hub admin` : "a hub admin";
}

// Secrets tab for members: what their models may reach, or why nothing yet.
function openToYou(d, plan) {
  const open = d.open_to_you || [];
  const yes = (b) => h("td", { class: b ? "ok" : "dim" }, b ? "yes" : "no");
  return h("section", { class: "section" }, sectionHead("Open to your models"),
    !d.vault_connected
      ? h("div", { class: "empty" }, `No vault is connected to this namespace yet. ${cap(adminsOf(plan))} connects HashiCorp Vault and opens paths on this tab`)
      : open.length
        ? h("table", { class: "table" },
          h("thead", {}, h("tr", {}, h("th", {}, "Path"), h("th", {}, "Read"), h("th", {}, "Ask to change"), h("th", {}, "About"))),
          h("tbody", {}, open.map((s) => h("tr", {},
            h("td", { class: "mono" }, `${s.vault}:${s.path}`), yes(s.you_can_read), yes(s.you_can_request_update),
            h("td", { class: "dim" }, s.description)))))
        : h("div", { class: "empty" }, `A vault is connected, but no path is open to you yet. Ask ${adminsOf(plan)}`));
}

const cap = (s) => s.charAt(0).toUpperCase() + s.slice(1);

async function secretsTab(ns, plan) {
  const d = await api("GET", `/api/v1/namespaces/${enc(ns)}/secrets`);
  const me = state.me.principal;
  const pending = d.requests.filter((r) => r.status === "pending" && r.requested_by === me);
  const rows = d.requests.map((r) => h("tr", {},
    h("td", { class: "dim nowrap" }, ago(r.created_at)),
    h("td", { class: "mono" }, `${r.vault}:${r.path}`),
    h("td", {}, r.summary),
    h("td", { class: "mono dim" }, r.agent ? `${r.requested_by} · ${r.agent}` : r.requested_by),
    h("td", { class: r.status === "applied" ? "ok" : r.status === "failed" ? "err" : "dim" },
      SECRET_STATUS[r.status] || r.status,
      r.decided_by ? h("div", { class: "muted" }, `${r.decided_by}${r.decided_via ? ` via ${r.decided_via}` : ""}`) : null,
      r.error ? h("div", { class: "err" }, r.error) : null)));
  const parts = [
    pending.length ? h("section", { class: "section" }, sectionHead("Waiting for you"),
      h("div", { class: "inbox-list" }, pending.map((x) => secretRequestCard({ ...x, namespace: ns })))) : null,
    d.can_manage ? null : openToYou(d, plan),
    h("section", { class: "section" }, sectionHead(d.can_manage ? "Change requests" : "Your models' change requests"),
      h("p", { class: "dim" }, d.can_manage
        ? "Models read secrets under the paths set below and ask to change them; the person behind the model approves each change"
        : "When your model asks to change a secret, you approve or reject it here, in the Inbox or in a linked messenger"),
      rows.length ? h("table", { class: "table" },
        h("thead", {}, h("tr", {}, h("th", {}, "Asked"), h("th", {}, "Secret"), h("th", {}, "Change"), h("th", {}, "By"), h("th", {}, "Result"))),
        h("tbody", {}, rows)) : h("div", { class: "empty" }, "No change requests yet")),
  ];
  if (!d.can_manage) return parts;
  const vaultCards = d.vaults.map((v) => vaultCard(ns, v));
  const scopeRows = d.scopes.map((s) => h("tr", {},
    h("td", { class: "mono" }, `${s.vault}:${s.path}`),
    h("td", { class: "dim" }, s.read_role),
    h("td", { class: "dim" }, s.write_role === "nobody" ? "nobody (read-only)" : s.write_role),
    h("td", { class: "dim" }, s.principals && s.principals.length ? s.principals.join(", ") : "everyone with the role"),
    h("td", { class: "dim" }, s.description),
    h("td", { class: "num" }, act("Remove", async () => {
      if (!confirm(`Models lose access to ${s.vault}:${s.path}. Remove?`)) return;
      await api("DELETE", `/api/v1/namespaces/${enc(ns)}/secret-scopes/${enc(s.id)}`);
      render();
    }, { cls: "btn-quiet btn-danger" }))));
  const audit = h("div", {});
  parts.push(
    h("section", { class: "section" }, sectionHead("Vaults",
      h("button", { class: "btn", type: "button", on: { click: () => vaultDialog(ns) } }, icon("plus"), "Connect a vault")),
    vaultCards.length ? h("div", { class: "cards" }, vaultCards) : h("div", { class: "empty" }, "No vault connected")),
    h("section", { class: "section" }, sectionHead("What models can reach",
      d.vaults.length ? h("button", { class: "btn", type: "button", on: { click: () => scopeDialog(ns, d.vaults) } }, icon("plus"), "Add a path") : null),
    scopeRows.length ? h("table", { class: "table" },
      h("thead", {}, h("tr", {}, h("th", {}, "Path"), h("th", {}, "Read"), h("th", {}, "Ask to change"), h("th", {}, "Who"), h("th", {}, "About"), h("th", {}, ""))),
      h("tbody", {}, scopeRows)) : h("div", { class: "empty" }, "Nothing yet: models see no secret until a path is added here")),
    h("section", { class: "section" }, sectionHead("Audit",
      act("Show the log", async () => {
        const a = await api("GET", `/api/v1/namespaces/${enc(ns)}/secret-audit?limit=200`);
        fill(audit, a.entries.length ? h("table", { class: "table" },
          h("thead", {}, h("tr", {}, h("th", {}, "When"), h("th", {}, "Who"), h("th", {}, "Action"), h("th", {}, "Secret"), h("th", {}, "Fields"), h("th", {}, "Detail"))),
          h("tbody", {}, a.entries.map((e) => h("tr", {},
            h("td", { class: "dim nowrap" }, stamp(e.at)), h("td", { class: "mono dim" }, e.agent ? `${e.who} · ${e.agent}` : e.who),
            h("td", {}, e.action), h("td", { class: "mono" }, `${e.vault || ""}:${e.path || ""}`),
            h("td", { class: "dim" }, (e.fields || []).join(", ")), h("td", { class: "dim" }, e.detail || ""))))) : h("div", { class: "empty" }, "Nothing read or changed yet"));
      }, { cls: "btn-quiet", iconName: "eye" })),
    audit));
  return parts;
}

function vaultCard(ns, v) {
  const c = v.config;
  return h("article", { class: "card" },
    h("div", { class: "card-head" }, icon("lock", "icon-18"), h("h4", {}, v.name), h("span", { class: "head-actions muted" }, v.enabled ? `KV v${c.kv_version}` : "paused")),
    h("dl", { class: "kv" },
      h("dt", {}, "Address"), h("dd", { class: "mono" }, c.address),
      h("dt", {}, "Mount"), h("dd", { class: "mono" }, c.prefix ? `${c.mount}/${c.prefix}` : c.mount),
      c.namespace ? h("dt", {}, "Vault namespace") : null, c.namespace ? h("dd", { class: "mono" }, c.namespace) : null,
      h("dt", {}, "Sign-in"), h("dd", {}, c.auth === "approle" ? `AppRole ${c.role_id || ""}` : "token"),
      h("dt", {}, "Credential"), h("dd", { class: "mono" }, v.credential || "not set"),
      v.last_error ? h("dt", {}, "Error") : null, v.last_error ? h("dd", { class: "err" }, v.last_error) : null),
    h("div", { class: "row" },
      act("Test", async () => { const r = await api("POST", `/api/v1/namespaces/${enc(ns)}/vaults/${enc(v.id)}/test`); toast(r.ok ? r.detail : `Failed: ${r.detail}`, !r.ok); }, { cls: "btn-quiet", iconName: "play" }),
      act(v.enabled ? "Pause" : "Resume", async () => { await api("PATCH", `/api/v1/namespaces/${enc(ns)}/vaults/${enc(v.id)}`, { enabled: !v.enabled }); render(); }, { cls: "btn-quiet" }),
      act("Edit", async () => vaultDialog(ns, v), { cls: "btn-quiet", iconName: "pencil" }),
      act("Delete", async () => {
        if (!confirm(`Disconnect ${v.name}? Its paths and pending requests go too; nothing is deleted in Vault`)) return;
        await api("DELETE", `/api/v1/namespaces/${enc(ns)}/vaults/${enc(v.id)}`);
        render();
      }, { cls: "btn-quiet btn-danger", iconName: "trash-2" })));
}

function vaultDialog(ns, existing) {
  const c = existing ? existing.config : { mount: "secret", kv_version: 2, prefix: "", auth: "token", approle_mount: "approle" };
  const name = input({ value: existing ? existing.name : "main", class: "input mono" });
  const address = input({ value: c.address || "", class: "input mono", placeholder: "https://vault.example.com:8200" });
  const mount = input({ value: c.mount || "secret", class: "input mono" });
  const kv = select([["2", "KV v2 (versioned)"], ["1", "KV v1"]], String(c.kv_version || 2));
  const prefix = input({ value: c.prefix || "", class: "input mono", placeholder: "teams/shop" });
  const vns = input({ value: c.namespace || "", class: "input mono", placeholder: "admin/shop" });
  const auth = select([["token", "Token"], ["approle", "AppRole"]], c.auth || "token");
  const roleId = input({ value: c.role_id || "", class: "input mono" });
  const approleMount = input({ value: c.approle_mount || "approle", class: "input mono" });
  const secret = input({ type: "password", autocomplete: "off", class: "input mono", placeholder: existing ? `unchanged (${existing.credential || "not set"})` : "" });
  const approleBox = h("div", { class: "form-grid" });
  const secretLabel = h("span", {});
  const draw = () => {
    const ar = auth.value === "approle";
    fill(approleBox, ar ? [field("Role id", roleId), field("AppRole mount", approleMount)] : null);
    secretLabel.textContent = ar ? "Secret id" : "Token";
  };
  auth.addEventListener("change", draw);
  draw();
  const note = h("p", { class: "note" }, "Give the hub a policy that reads and writes only the paths models may reach");
  openDialog({
    title: existing ? `Edit ${existing.name}` : "Connect a HashiCorp Vault",
    wide: true,
    body: [h("div", { class: "form-grid" },
      field("Name", name, "Models refer to it by this name"), field("Address", address),
      field("KV mount", mount), field("Engine", kv),
      field("Only under", prefix, "Paths outside it are never reachable; empty = the whole mount"), field("Vault namespace", vns, "Enterprise or HCP only"),
      field("Sign-in", auth), h("label", { class: "field" }, secretLabel, secret, h("small", {}, "Stored encrypted, never shown again"))),
    approleBox, note],
    actions: (close) => {
      const ok = h("button", { class: "btn btn-primary", type: "button" }, existing ? "Save and test" : "Connect and test");
      ok.addEventListener("click", () => busy(ok, async () => {
        const config = {
          address: address.value.trim(), mount: mount.value.trim() || "secret", kv_version: Number(kv.value), prefix: prefix.value.trim(),
          namespace: vns.value.trim() || undefined, auth: auth.value,
          role_id: auth.value === "approle" ? roleId.value.trim() : undefined, approle_mount: approleMount.value.trim() || "approle",
        };
        try {
          let id;
          if (existing) {
            await api("PATCH", `/api/v1/namespaces/${enc(ns)}/vaults/${enc(existing.id)}`, { name: name.value.trim(), config, secret: secret.value || undefined });
            id = existing.id;
          } else {
            id = (await api("POST", `/api/v1/namespaces/${enc(ns)}/vaults`, { name: name.value.trim(), config, secret: secret.value })).vault.id;
          }
          const t = await api("POST", `/api/v1/namespaces/${enc(ns)}/vaults/${enc(id)}/test`);
          if (t.ok) { close(); toast(t.detail); render(); }
          else { note.className = "note bad"; note.textContent = `Saved, but Vault answered: ${t.detail}`; }
        } catch (e) { note.className = "note bad"; note.textContent = e.message; }
      }));
      return [h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"), ok];
    },
  });
}

function scopeDialog(ns, vaults) {
  const vault = select(vaults.map((v) => [v.name, v.name]), vaults[0].name);
  const path = input({ class: "input mono", placeholder: "payments/*" });
  const read = select(ROLES, "member");
  const write = select([["nobody", "Nobody (read-only)"], ...ROLES], "member");
  const who = input({ placeholder: "alice, bob" });
  const about = input({ placeholder: "Payment provider keys" });
  const note = h("p", { class: "note" }, "Glob under the vault's prefix: * is one level, ** any depth. Changes always need the requesting model's human");
  openDialog({
    title: "Let models reach a path",
    body: [h("div", { class: "form-grid" },
      field("Vault", vault), field("Path", path),
      field("Read", read, "Lowest role that reads"), field("Ask to change", write, "Lowest role that may ask for a change"),
      field("Only these people", who, "Comma-separated; empty = everyone with the role"), field("About", about)), note],
    actions: (close) => {
      const ok = h("button", { class: "btn btn-primary", type: "button" }, "Add");
      ok.addEventListener("click", () => busy(ok, async () => {
        try {
          const list = who.value.split(",").map((x) => x.trim()).filter(Boolean);
          await api("POST", `/api/v1/namespaces/${enc(ns)}/secret-scopes`, {
            vault: vault.value, path: path.value.trim(), read_role: read.value, write_role: write.value,
            principals: list.length ? list : undefined, description: about.value.trim(),
          });
          close();
          render();
        } catch (e) { note.className = "note bad"; note.textContent = e.message; }
      }));
      return [h("button", { class: "btn btn-quiet", type: "button", on: { click: close } }, "Cancel"), ok];
    },
  });
  path.focus();
}

// ---------- cache ----------

// [key, label, kind, hint]; kind: bool | secs | bytes | count
const CACHE_FIELDS = [
  ["enabled", "Agents may use the cache", "bool"],
  ["private_enabled", "Each person also gets a private cache", "bool"],
  ["default_ttl_secs", "Lifetime when the agent gives none", "secs"],
  ["max_ttl_secs", "Longest lifetime an agent may ask for", "secs"],
  ["max_value_bytes", "Largest value", "bytes"],
  ["max_entries_workspace", "Entries in the shared cache", "count"],
  ["max_entries_private", "Entries in one person's cache", "count"],
  ["persist_after_hits", "Save to Postgres after this many reads", "count", "Values read again and again survive a Redis restart; 0 = never"],
  ["persist_ttl_secs", "Lifetime of a saved value", "secs"],
];

function showSetting(kind, v) {
  if (kind === "bool") return v ? "yes" : "no";
  if (kind === "secs") return dur(v);
  if (kind === "bytes") return bytes(v);
  return String(v);
}

// Returns { node, value() } for a settings form; `base` fills it, `hintOf(key)` adds a hint.
function settingsForm(fields, base, hintOf) {
  const controls = {};
  const node = h("div", { class: "form-grid" }, fields.map(([key, label, kind, extra]) => {
    if (kind === "bool") {
      const box = h("input", { type: "checkbox", checked: base[key] });
      controls[key] = () => box.checked;
      return h("label", { class: "check" }, box, h("span", {}, label, hintOf(key) ? h("small", { class: "muted" }, ` · ${hintOf(key)}`) : null));
    }
    const el = input({ class: "input mono", value: kind === "secs" ? dur(base[key]) : String(base[key]) });
    controls[key] = () => {
      const v = kind === "secs" ? secs(el.value) : Number(el.value.trim());
      if (v === null || !Number.isFinite(v) || v < 0) throw new Error(`${label}: write a number${kind === "secs" ? " like 90s, 15m, 2h or 7d" : ""}`);
      return v;
    };
    return field(label, el, [extra, hintOf(key)].filter(Boolean).join(". "));
  }));
  return { node, value: () => Object.fromEntries(Object.entries(controls).map(([k, f]) => [k, f()])) };
}

async function cacheTab(ns, plan) {
  const d = await api("GET", `/api/v1/namespaces/${enc(ns)}/cache`);
  const s = d.settings;
  const eff = s.effective;
  const st = d.stats;
  const reads = st.instance.hits + st.instance.misses;
  const privateTotal = st.private.reduce((n, p) => n + p.entries, 0);
  const stat = (label, value, key = false) =>
    h("div", { class: "stat" }, h("div", { class: "stat-label" }, label), h("div", { class: `stat-value${key ? " key" : ""}` }, value));
  const parts = [
    h("section", { class: "section stats" },
      stat("Shared entries", st.workspace.entries),
      stat("Private entries", privateTotal),
      stat("Saved to Postgres", st.workspace.in_postgres + st.private.reduce((n, p) => n + p.in_postgres, 0)),
      stat("Hit rate on this instance", reads ? `${Math.round((st.instance.hits / reads) * 100)}%` : "–", true)),
    h("p", { class: "note" }, `Storage: ${st.backend === "redis" ? "Redis; values read often are also kept in Postgres" : "Postgres only (the hub runs without Redis)"}. ${d.enabled ? "" : "The cache is off in this namespace."}`),
  ];
  if (d.can_manage) {
    const form = settingsForm(CACHE_FIELDS, eff, (k) => (s.overridden.includes(k) ? `hub default ${showSetting(CACHE_FIELDS.find((f) => f[0] === k)[2], s.defaults[k])}` : ""));
    parts.push(h("section", { class: "section" }, sectionHead("Settings for this namespace",
      act("Use the hub defaults", async () => {
        if (!confirm("Drop this namespace's own cache settings?")) return;
        await api("PUT", `/api/v1/namespaces/${enc(ns)}/cache/settings`, Object.fromEntries(CACHE_FIELDS.map(([k]) => [k, null])));
        toast("Back to the hub defaults");
        render();
      }, { cls: "btn-quiet" })),
    form.node,
    h("div", { class: "row" }, act("Save", async () => {
      const v = form.value();
      // Equal to the hub default = no override, so later changes of the default apply here.
      const body = Object.fromEntries(Object.entries(v).map(([k, x]) => [k, x === s.defaults[k] ? null : x]));
      await api("PUT", `/api/v1/namespaces/${enc(ns)}/cache/settings`, body);
      toast("Saved");
      render();
    }, { cls: "btn-primary" }))));
  } else {
    parts.push(h("section", { class: "section" }, sectionHead("Settings"),
      h("dl", { class: "kv" }, CACHE_FIELDS.map(([k, label, kind]) => [h("dt", {}, label), h("dd", {}, showSetting(kind, eff[k]))]))));
  }
  const entries = (scope, data, canClear) => {
    const list = (data && data.entries) || [];
    const known = list.some((e) => e.written_by);
    const rows = list.map((e) => h("tr", {},
      h("td", { class: "mono" }, e.key),
      known ? h("td", { class: "mono dim" }, e.written_by || "") : null,
      known ? h("td", { class: "num" }, e.hits ?? "") : null,
      h("td", { class: "dim" }, st.backend !== "redis" ? "Postgres" : e.persisted ? "Redis + Postgres" : "Redis"),
      h("td", { class: "dim" }, e.expires_at ? until(e.expires_at) : "no expiry"),
      h("td", { class: "num" }, h("div", { class: "row end" },
        act("View", async () => {
          const r = await api("GET", `/api/v1/namespaces/${enc(ns)}/cache/${scope}/entry?key=${enc(e.key)}`);
          openDialog({ title: e.key, wide: true, body: [r.note ? h("p", { class: "note" }, r.note) : null, h("pre", { class: "code-block" }, r.found === false ? "Expired" : JSON.stringify(r.value, null, 2))] });
        }, { cls: "btn-quiet", iconName: "eye" }),
        scope === "private" || plan.your_role !== "viewer" ? act("Delete", async () => {
          await api("DELETE", `/api/v1/namespaces/${enc(ns)}/cache/${scope}/entry?key=${enc(e.key)}`);
          render();
        }, { cls: "btn-quiet btn-danger" }) : null))));
    return h("section", { class: "section" },
      sectionHead(scope === "workspace" ? `Shared · ${data && data.total ? data.total : 0}` : `Yours · ${data && data.total ? data.total : 0}`,
        canClear && list.length ? act("Clear", async () => {
          if (!confirm(scope === "workspace" ? "Remove every shared entry of this namespace?" : "Remove every entry of your private cache?")) return;
          const r = await api("POST", `/api/v1/namespaces/${enc(ns)}/cache/${scope}/clear`);
          toast(`Removed ${r.removed ?? "all"}`);
          render();
        }, { cls: "btn-quiet btn-danger" }) : null),
      rows.length ? h("table", { class: "table" },
        h("thead", {}, h("tr", {}, h("th", {}, "Key"), known ? h("th", {}, "Written by") : null, known ? h("th", { class: "num" }, "Reads") : null,
          h("th", {}, "Kept in"), h("th", {}, "Expires"), h("th", {}, ""))),
        h("tbody", {}, rows)) : h("div", { class: "empty" }, scope === "workspace" ? "Nothing shared yet. Agents use cache_set and cache_get" : "Your models keep nothing private here yet"));
  };
  parts.push(entries("workspace", d.workspace, d.can_manage));
  if (eff.private_enabled) parts.push(entries("private", d.private, true));
  return parts;
}

// ---------- hub settings (hub admins) ----------

async function hubPage() {
  const [bots, cache] = await Promise.all([api("GET", "/api/v1/messenger-bots"), api("GET", "/api/v1/settings/cache")]);
  const head = h("header", { class: "page-head" },
    h("div", {}, h("h1", { class: "page-title" }, "Hub settings"), h("div", { class: "page-sub" }, "Bots every namespace can use and the cache defaults")));
  const fields = [...CACHE_FIELDS, ["hub_ttl_secs", "Hub's own caches (accounts, roles, plans)", "secs", "Shorter = changes reach every hub instance sooner"]];
  const form = settingsForm(fields, cache.defaults, (k) => (cache.defaults[k] !== cache.builtin[k] ? `built-in ${showSetting(fields.find((f) => f[0] === k)[2], cache.builtin[k])}` : ""));
  return {
    node: h("div", {}, head, h("div", { class: "content" },
      h("section", { class: "section" }, sectionHead("Messenger bots",
        h("button", { class: "btn btn-primary", type: "button", on: { click: () => botDialog("/api/v1/messenger-bots", bots.kinds) } }, icon("plus"), "Add a bot")),
      h("p", { class: "dim" }, "People link their accounts to these bots in Notifications; namespace admins post team channels through them"),
      bots.bots.length ? h("div", { class: "cards" }, bots.bots.map((b) => botCard(b, bots.kinds))) : h("div", { class: "empty" }, "No bots yet")),
      h("section", { class: "section" }, sectionHead("Cache defaults",
        act("Built-in values", async () => {
          if (!confirm("Go back to the built-in cache defaults?")) return;
          await api("PUT", "/api/v1/settings/cache", cache.builtin);
          toast("Saved");
          render();
        }, { cls: "btn-quiet" })),
      h("p", { class: "dim" }, `Storage: ${cache.backend === "redis" ? "Redis, with values read often also kept in Postgres" : "Postgres only (the hub runs without Redis)"}. Namespaces without their own settings use these`),
      form.node,
      h("div", { class: "row" }, act("Save", async () => {
        await api("PUT", "/api/v1/settings/cache", form.value());
        toast("Saved");
        render();
      }, { cls: "btn-primary" }))))),
  };
}

boot();
