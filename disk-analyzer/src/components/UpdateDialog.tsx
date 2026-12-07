// The update dialog (src/lib/update.ts `useUpdatePrompt`). The same file is in
// every tool. It replaces the OS alert, which showed a generic icon: this one
// has the app's own icon and colors, the download's progress, and why an
// install failed. What changed is on the GitHub release page (Platform
// Distribution §4), one click away.
import { ExternalLink } from "lucide-react";
import { useEffect, useRef } from "react";
import appIcon from "../../src-tauri/icons/128x128@2x.png";
import { isMac } from "../lib/keys";
import { APP_NAME, appVersion, closeUpdatePrompt, installUpdate, openReleaseNotes, useUpdatePrompt } from "../lib/update";
import { useStore } from "../store";

export function UpdateDialog() {
  const prompt = useUpdatePrompt((s) => s.prompt);
  const updating = useStore((s) => s.updating);
  const primary = useRef<HTMLButtonElement>(null);
  const open = prompt !== null;
  const busy = updating !== null;

  useEffect(() => {
    if (!open) return;
    primary.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      // "あとで" and "閉じる" only close: the settings (and the next check) offer it again.
      if (e.key === "Escape" && !e.isComposing && !busy) {
        e.preventDefault();
        closeUpdatePrompt();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, busy]);

  if (!prompt) return null;
  const current = appVersion();
  const failed = prompt.kind === "failed";
  const title = busy
    ? `v${prompt.version} に更新しています`
    : failed
      ? "アップデートに失敗しました"
      : `${APP_NAME} v${prompt.version} があります`;
  const sub = busy
    ? updating.installing
      ? "インストールしています…（終わると再起動します）"
      : updating.total
        ? `ダウンロードしています… ${Math.floor((updating.done / updating.total) * 100)}%`
        : "ダウンロードしています…"
    : failed
      ? "もう一度試すか、GitHub から入れ直してください"
      : `${current ? `いまのバージョンは ${current} です。` : ""}更新すると ${APP_NAME} が再起動します`;
  const ratio = busy && !updating.installing && updating.total ? updating.done / updating.total : null;

  const later = (
    <button
      key="later"
      type="button"
      onClick={closeUpdatePrompt}
      className="h-8 rounded-md border border-line px-3.5 text-[13px] whitespace-nowrap outline-none hover:bg-raised focus-visible:ring-2 focus-visible:ring-accent/45"
    >
      {failed ? "閉じる" : "あとで"}
    </button>
  );
  const install = (
    <button
      key="install"
      ref={primary}
      type="button"
      onClick={() => void installUpdate()}
      className="h-8 rounded-md bg-accent px-3.5 text-[13px] font-medium whitespace-nowrap text-white outline-none hover:brightness-110 focus-visible:ring-2 focus-visible:ring-accent/45 focus-visible:ring-offset-2 focus-visible:ring-offset-panel"
    >
      {failed ? "もう一度試す" : "更新して再起動"}
    </button>
  );

  return (
    <div
      data-modal
      className="fixed inset-0 z-[60] flex animate-fade-in items-center justify-center bg-black/50"
      onMouseDown={(e) => e.target === e.currentTarget && !busy && closeUpdatePrompt()}
    >
      <div
        role="alertdialog"
        aria-labelledby="update-title"
        aria-describedby="update-sub"
        className="w-[440px] max-w-[calc(100vw-2rem)] animate-zoom-in rounded-xl border border-line bg-panel p-5 shadow-2xl shadow-black/60"
      >
        <div className="flex items-center gap-4">
          <img src={appIcon} alt="" className="size-14 shrink-0" draggable={false} />
          <div className="min-w-0">
            <h2 id="update-title" className="text-[15px] leading-snug font-semibold">
              {title}
            </h2>
            <p id="update-sub" className="mt-1 text-[13px] leading-relaxed text-dim tabular-nums">
              {sub}
            </p>
          </div>
        </div>
        {busy && (
          <div className="mt-4 h-1.5 overflow-hidden rounded-full bg-raised">
            {ratio === null ? (
              <div className="h-full w-1/4 animate-indeterminate rounded-full bg-accent" />
            ) : (
              <div
                className="h-full rounded-full bg-accent transition-[width] duration-200 ease-linear"
                style={{ width: `${Math.min(100, ratio * 100)}%` }}
              />
            )}
          </div>
        )}
        {failed && !busy && (
          <p className="mt-4 max-h-24 overflow-auto rounded-md border border-line bg-bg px-3 py-2 text-xs break-words whitespace-pre-wrap text-dim select-text">
            {prompt.error}
          </p>
        )}
        {!busy && (
          <div className="mt-5 flex items-center gap-2">
            <button
              type="button"
              onClick={() => openReleaseNotes(prompt.version)}
              className="flex items-center gap-1 rounded text-[13px] text-accent outline-none hover:underline focus-visible:ring-2 focus-visible:ring-accent/45"
            >
              更新内容を見る
              <ExternalLink size={12} />
            </button>
            <span className="flex-1" />
            {/* Each OS's order: macOS puts the default on the right, others first. */}
            {isMac ? [later, install] : [install, later]}
          </div>
        )}
      </div>
    </div>
  );
}
