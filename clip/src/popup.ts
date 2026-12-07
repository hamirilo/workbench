import { listen } from "@tauri-apps/api/event";
import { api, el, HistoryItem, matches, MOD, oneLine, relativeTime, Snippet, Status } from "./shared";

/** One choosable line of the list. */
type Row = { kind: "snippet"; snippet: Snippet } | { kind: "history"; item: HistoryItem };
type Tab = Row["kind"];

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const queryEl = $<HTMLInputElement>("query");
const listEl = $<HTMLUListElement>("list");
const emptyEl = $("empty");
const bodyEl = $("body");
const previewEl = $("preview");
const previewInfoEl = $("preview-info");
const previewTextEl = $("preview-text");
const splitterEl = $("splitter");
const hintsEl = $("hints");
const noticeEl = $("notice");

let snippets: Snippet[] = [];
let history: HistoryItem[] = [];
let status: Status | null = null;
let rows: Row[] = [];
/** The other tab's matches, for the counts on the tabs. */
let counts: Record<Tab, number> = { snippet: 0, history: 0 };
/** Null until the first load picks one; kept while Clip runs. */
let tab: Tab | null = null;
let selected = 0;
let toastTimer: number | undefined;
/** Where the mouse last was, so a list scrolling under a still mouse doesn't move the selection. */
let lastMouse = { x: -1, y: -1 };

// macOS draws the popup's rounded corners in CSS (see styles.css).
if (navigator.userAgent.includes("Mac")) document.documentElement.classList.add("rounded");

const keyOf = (row: Row) => (row.kind === "snippet" ? `s${row.snippet.id}` : `h${row.item.id}`);
const textOf = (row: Row) => (row.kind === "snippet" ? row.snippet.text : row.item.text);

async function load() {
  try {
    const entries = await api.entries();
    snippets = entries.snippets;
    history = entries.history;
    status = await api.status();
  } catch (e) {
    console.error("load", e);
  }
  // Start on the snippets, the main use, unless there are none yet.
  tab ??= snippets.some((s) => s.text !== "") ? "snippet" : "history";
  render();
}

// ---------------------------------------------------------------------------
// Rendering

function filtered(kind: Tab): Row[] {
  const q = queryEl.value;
  if (kind === "snippet") {
    return snippets
      .filter((s) => s.text !== "" && matches(q, `${s.label}\n${s.text}`))
      .map((snippet): Row => ({ kind: "snippet", snippet }));
  }
  return history.filter((h) => matches(q, h.text)).map((item): Row => ({ kind: "history", item }));
}

/** Rebuilds the list. The selected entry stays selected if it is still there. */
function render(resetSelection = false) {
  const keep = !resetSelection && rows[selected] ? keyOf(rows[selected]) : null;
  const current = tab ?? "snippet";
  rows = filtered(current);
  const other: Tab = current === "snippet" ? "history" : "snippet";
  counts = { [current]: rows.length, [other]: filtered(other).length } as Record<Tab, number>;
  const kept = keep ? rows.findIndex((r) => keyOf(r) === keep) : -1;
  selected = kept >= 0 ? kept : 0;

  listEl.replaceChildren(...rows.map(rowElement));
  renderTabs();
  renderEmpty();
  renderSelection();
  renderNotice();
}

function rowElement(row: Row, i: number) {
  const li = el("li", `row ${row.kind}`);
  li.dataset.index = String(i);

  const main = el("div", "row-main");
  if (row.kind === "snippet") {
    main.append(el("span", "row-label", row.snippet.label || "（名前なし）"));
    main.append(el("span", "row-text", oneLine(row.snippet.text)));
  } else {
    main.append(el("span", "row-text history-text", oneLine(row.item.text)));
  }
  li.append(main);

  if (row.kind === "history") {
    li.append(el("span", "row-time", relativeTime(row.item.copiedAt)));
    const pin = actionButton("スニペットにする", `<path d="M3.5 2.5h9v11L8 10.5l-4.5 3z"/>`, () => pinRow(i));
    const remove = actionButton("履歴から消す", `<path d="M4.5 4.5l7 7M11.5 4.5l-7 7"/>`, () => removeRow(i));
    li.append(pin, remove);
  }
  if (i < 9) li.append(el("span", "row-key", `${MOD}${i + 1}`));

  li.addEventListener("mousemove", (e) => {
    if (e.clientX === lastMouse.x && e.clientY === lastMouse.y) return;
    lastMouse = { x: e.clientX, y: e.clientY };
    if (selected !== i) {
      selected = i;
      renderSelection(false);
    }
  });
  li.addEventListener("click", () => choose(i, true));
  return li;
}

function actionButton(title: string, path: string, onClick: () => void) {
  const button = el("button", "row-action");
  button.title = title;
  button.innerHTML = `<svg viewBox="0 0 16 16">${path}</svg>`;
  button.addEventListener("click", (e) => {
    e.stopPropagation();
    onClick();
  });
  return button;
}

const TAB_NAMES: Record<Tab, string> = { snippet: "スニペット", history: "履歴" };

function renderTabs() {
  for (const button of document.querySelectorAll<HTMLElement>(".segment")) {
    const kind = button.dataset.tab as Tab;
    const on = kind === tab;
    button.classList.toggle("active", on);
    button.setAttribute("aria-selected", String(on));
  }
  $("count-snippet").textContent = String(counts.snippet);
  $("count-history").textContent = String(counts.history);
}

function switchTab(to?: Tab) {
  tab = to ?? (tab === "snippet" ? "history" : "snippet");
  render(true);
  listEl.scrollTop = 0;
}

function renderEmpty() {
  emptyEl.hidden = rows.length > 0;
  if (rows.length > 0) return;
  emptyEl.replaceChildren();
  const other: Tab = tab === "snippet" ? "history" : "snippet";
  if (queryEl.value) {
    emptyEl.append(el("p", undefined, `「${queryEl.value}」に一致する${TAB_NAMES[tab ?? "snippet"]}はありません`));
    if (counts[other] > 0) {
      const button = el("button", "link", `${TAB_NAMES[other]}に ${counts[other]} 件あります（Tab で切り替え）`);
      button.addEventListener("click", () => switchTab(other));
      emptyEl.append(button);
    }
    return;
  }
  if (tab === "snippet") {
    emptyEl.append(
      el("p", "empty-title", "スニペットはまだありません"),
      el("p", undefined, "メールアドレスや電話番号、署名などを登録すると、ここからすぐ入力できます。"),
    );
    const button = el("button", "button primary", "スニペットを登録する…");
    button.addEventListener("click", () => api.openManager());
    emptyEl.append(button);
  } else {
    emptyEl.append(
      el("p", "empty-title", "履歴はまだありません"),
      el("p", undefined, "Clip が起動しているあいだにコピーしたものが、ここに新しい順で並びます。"),
    );
  }
}

function renderSelection(scroll = true) {
  for (const li of listEl.querySelectorAll<HTMLElement>(".row")) {
    const on = Number(li.dataset.index) === selected;
    li.classList.toggle("selected", on);
    if (on && scroll) li.scrollIntoView({ block: "nearest" });
  }
  const row = rows[selected];
  previewEl.hidden = !row;
  splitterEl.hidden = !row;
  previewInfoEl.textContent = row ? previewInfo(row) : "";
  previewTextEl.textContent = row ? textOf(row) : "";
  previewTextEl.scrollTop = 0;
  renderHints();
}

/** What the preview says above the text: where it is from, and how long it is. */
function previewInfo(row: Row) {
  const text = textOf(row);
  const from =
    row.kind === "snippet"
      ? `スニペット「${row.snippet.label || "（名前なし）"}」`
      : `履歴 · ${relativeTime(row.item.copiedAt)}`;
  return [from, `${[...text].length}文字`, `${text.split("\n").length}行`].join(" · ");
}

function renderHints() {
  if (toastTimer !== undefined) return;
  const auto = status?.autoPaste ?? true;
  const hints = ["↑↓ 選ぶ", "Tab 切り替え", auto ? "Enter 入力" : "Enter コピー"];
  if (auto) hints.push(`${MOD}Enter コピーだけ`);
  if (rows[selected]?.kind === "history") hints.push(`${MOD}S スニペットにする`);
  hints.push("Esc 閉じる");
  hintsEl.replaceChildren(...hints.map((h) => el("span", undefined, h)));
}

function renderNotice() {
  noticeEl.hidden = !status || status.autoPaste;
}

function toast(message: string) {
  window.clearTimeout(toastTimer);
  hintsEl.replaceChildren(el("span", "toast", message));
  toastTimer = window.setTimeout(() => {
    toastTimer = undefined;
    renderHints();
  }, 1800);
}

// ---------------------------------------------------------------------------
// Actions

async function choose(i: number, paste: boolean) {
  const row = rows[i];
  if (!row) return;
  try {
    await api.choose(textOf(row), row.kind === "history" ? row.item.id : null, paste);
  } catch (e) {
    toast(String(e));
  }
}

async function pinRow(i: number) {
  const row = rows[i];
  if (row?.kind !== "history") return;
  try {
    const snippet = await api.snippetFromHistory(row.item.id);
    if (snippet) toast(`スニペット「${snippet.label}」にしました`);
  } catch (e) {
    toast(String(e));
  }
}

async function removeRow(i: number) {
  const row = rows[i];
  if (row?.kind !== "history") return;
  try {
    await api.removeHistory(row.item.id);
  } catch (e) {
    toast(String(e));
  }
}

function move(by: number) {
  if (rows.length === 0) return;
  selected = Math.min(rows.length - 1, Math.max(0, selected + by));
  renderSelection();
}

document.addEventListener("keydown", (e) => {
  // Enter that confirms a Japanese IME conversion is not a choice.
  if (e.isComposing || e.keyCode === 229) return;
  const mod = e.metaKey || e.ctrlKey;
  let handled = true;
  if (e.key === "ArrowDown") move(1);
  else if (e.key === "ArrowUp") move(-1);
  else if (e.key === "PageDown") move(8);
  else if (e.key === "PageUp") move(-8);
  else if (e.key === "Tab") switchTab();
  else if (e.key === "Enter") choose(selected, !mod);
  else if (e.key === "Escape") {
    if (queryEl.value) {
      queryEl.value = "";
      render(true);
    } else {
      api.closePopup();
    }
  } else if (mod && /^[1-9]$/.test(e.key)) choose(Number(e.key) - 1, true);
  else if (mod && e.key.toLowerCase() === "s") pinRow(selected);
  else if (mod && (e.key === "Backspace" || e.key === "Delete") && rows[selected]?.kind === "history") removeRow(selected);
  else if (mod && e.key === ",") api.openManager();
  else handled = false;
  if (handled) e.preventDefault();
});

queryEl.addEventListener("input", () => render(true));
for (const button of document.querySelectorAll<HTMLElement>(".segment")) {
  button.addEventListener("mousedown", (e) => e.preventDefault()); // keep the focus in the search box
  button.addEventListener("click", () => switchTab(button.dataset.tab as Tab));
}
$("manage").addEventListener("click", () => api.openManager());
$("allow").addEventListener("click", () => api.requestAccessibility());

// ---------------------------------------------------------------------------
// Preview width: the splitter between the list and the preview can be dragged.
// The width is this window's own setting, so it is kept in localStorage.

const PREVIEW_WIDTH_KEY = "previewWidth";
const DEFAULT_PREVIEW_WIDTH = 340;
const MIN_PREVIEW_WIDTH = 200;
const MIN_LIST_WIDTH = 280;

function setPreviewWidth(width: number) {
  const max = bodyEl.clientWidth - MIN_LIST_WIDTH;
  const clamped = Math.round(Math.max(MIN_PREVIEW_WIDTH, Math.min(max, width)));
  bodyEl.style.setProperty("--preview-width", `${clamped}px`);
  return clamped;
}

const savedWidth = Number(localStorage.getItem(PREVIEW_WIDTH_KEY));
if (savedWidth > 0) bodyEl.style.setProperty("--preview-width", `${savedWidth}px`);

splitterEl.addEventListener("pointerdown", (e) => {
  if (e.button !== 0) return;
  e.preventDefault();
  splitterEl.setPointerCapture(e.pointerId);
  splitterEl.classList.add("dragging");
  document.body.classList.add("resizing");
  // The preview's right edge stays put; its left edge follows the pointer.
  const right = previewEl.getBoundingClientRect().right;
  const offset = previewEl.getBoundingClientRect().left - e.clientX;
  const onMove = (ev: PointerEvent) => setPreviewWidth(right - ev.clientX - offset);
  const onUp = () => {
    splitterEl.removeEventListener("pointermove", onMove);
    splitterEl.removeEventListener("pointerup", onUp);
    splitterEl.removeEventListener("pointercancel", onUp);
    splitterEl.classList.remove("dragging");
    document.body.classList.remove("resizing");
    localStorage.setItem(PREVIEW_WIDTH_KEY, String(previewEl.getBoundingClientRect().width));
    queryEl.focus();
  };
  splitterEl.addEventListener("pointermove", onMove);
  splitterEl.addEventListener("pointerup", onUp);
  splitterEl.addEventListener("pointercancel", onUp);
});

splitterEl.addEventListener("dblclick", () => {
  localStorage.removeItem(PREVIEW_WIDTH_KEY);
  setPreviewWidth(DEFAULT_PREVIEW_WIDTH);
  queryEl.focus();
});

// The window is reused: start fresh each time the shortcut brings it up.
listen("popup-shown", () => {
  queryEl.value = "";
  render(true);
  listEl.scrollTop = 0;
  queryEl.focus();
  load();
});
listen("entries-changed", load);
window.addEventListener("focus", () => queryEl.focus());

load();
