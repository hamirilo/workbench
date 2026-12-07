import { listen } from "@tauri-apps/api/event";
import { api, isMac, UpdateState } from "./shared";

// Clip's own window for update results, in place of the OS's message box
// (src-tauri/src/update.rs). It shows the same state as the settings'
// "アップデート" section, and follows it while it is open (the download's
// progress, a failure).

const APP_NAME = "Clip";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const sheetEl = $("sheet");
const titleEl = $("title");
const subEl = $("sub");
const progressEl = $("progress");
const barEl = $("bar");
const detailEl = $("detail");
const notesEl = $<HTMLButtonElement>("notes");
const primaryEl = $<HTMLButtonElement>("primary");
const secondaryEl = $<HTMLButtonElement>("secondary");

// macOS draws the window's rounded corners in CSS, as the popup does.
if (isMac) document.documentElement.classList.add("rounded", "mac");

type Action = { label: string; run: () => void };
type View = {
  title: string;
  sub: string;
  detail?: string;
  /** A bar under the title: a number fills it, `null` shows it moving. */
  progress?: number | null;
  notes?: Action;
  primary?: Action;
  secondary?: Action;
};

let current = "";
/** The version being offered, for the title while it installs. */
let offered = "";

const close = () => api.closeUpdateWindow();

function view(state: UpdateState): View {
  switch (state.state) {
    case "available":
      offered = state.version;
      return {
        title: `${APP_NAME} v${state.version} があります`,
        sub: `いまのバージョンは v${current} です。更新すると ${APP_NAME} が再起動します`,
        notes: { label: "更新内容を見る ↗", run: () => api.openReleasePage(state.version) },
        secondary: { label: "あとで", run: close },
        primary: { label: "更新して再起動", run: () => api.installUpdate() },
      };
    case "installing":
      return {
        title: offered ? `v${offered} に更新しています` : "アップデートしています",
        sub:
          state.percent === null
            ? "インストールしています…（終わると再起動します）"
            : `ダウンロードしています… ${state.percent}%`,
        progress: state.percent,
      };
    case "latest":
      return {
        title: `${APP_NAME} は最新版です`,
        sub: `バージョン v${current}`,
        notes: { label: "このバージョンの更新内容 ↗", run: () => api.openReleasePage() },
        primary: { label: "OK", run: close },
      };
    case "error":
      return {
        title: "アップデートを確認できませんでした",
        sub: "ネットワークにつながっているか確かめて、もう一度お試しください",
        detail: state.message,
        secondary: { label: "閉じる", run: close },
        primary: { label: "もう一度確認", run: () => api.retryUpdateCheck() },
      };
    case "failed":
      offered = state.version;
      return {
        title: "アップデートに失敗しました",
        sub: "もう一度試すか、GitHub から新しい版を入れてください",
        detail: state.message,
        notes: { label: "更新内容を見る ↗", run: () => api.openReleasePage(state.version) },
        secondary: { label: "閉じる", run: close },
        primary: { label: "もう一度試す", run: () => api.installUpdate() },
      };
    default:
      return {
        title: "アップデートを確認しています…",
        sub: `いまのバージョンは v${current} です`,
        progress: null,
        secondary: { label: "閉じる", run: close },
      };
  }
}

function setButton(button: HTMLButtonElement, action?: Action) {
  button.hidden = !action;
  button.textContent = action?.label ?? "";
  button.onclick = action ? () => action.run() : null;
}

function render(state: UpdateState) {
  const v = view(state);
  titleEl.textContent = v.title;
  subEl.textContent = v.sub;
  detailEl.hidden = !v.detail;
  detailEl.textContent = v.detail ?? "";
  progressEl.hidden = v.progress === undefined;
  progressEl.classList.toggle("moving", v.progress === null);
  barEl.style.width = typeof v.progress === "number" ? `${v.progress}%` : "";
  setButton(notesEl, v.notes);
  setButton(primaryEl, v.primary);
  setButton(secondaryEl, v.secondary);
}

/** Sizes the window to what it shows; with `show`, brings it up. */
function fit(show: boolean) {
  const height = Math.ceil(sheetEl.getBoundingClientRect().height);
  api.fitUpdateWindow(height, show).catch((e) => console.error("fit", e));
}

async function open() {
  try {
    current ||= (await api.status()).version;
    render(await api.updateState());
  } catch (e) {
    console.error("update window", e);
  }
  fit(true);
  primaryEl.focus();
}

document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    e.preventDefault();
    // "あとで" and "閉じる" both just close; nothing else is lost.
    close();
  } else if (e.key === "Enter" && !primaryEl.hidden && document.activeElement?.tagName !== "BUTTON") {
    e.preventDefault();
    primaryEl.click();
  }
});

listen("update-window", open);
listen<UpdateState>("update-state", (e) => {
  render(e.payload);
  fit(false);
});
