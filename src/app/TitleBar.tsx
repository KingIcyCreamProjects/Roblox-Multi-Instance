import {
  Copy,
  Eye,
  EyeOff,
  Lock,
  Megaphone,
  Minus,
  Search,
  Snowflake,
  Square,
  X,
} from "lucide-react";
import clsx from "clsx";
import { useEffect, useState, type ReactNode } from "react";
import { Mark } from "@/components/Mark";
import { IconButton } from "@/components/ui/IconButton";
import { inTauri } from "@/lib/ipc";
import { logError } from "@/lib/report";
import { t } from "@/lib/i18n";
import { useLock } from "@/features/vault/useVault";
import { openUpdateLog } from "@/features/updates/store";
import { useMelt } from "./season";
import { useUi } from "./store";
import { useSettings, useSetSettings } from "./useSettings";

async function win() {
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  return getCurrentWindow();
}

type Win = Awaited<ReturnType<typeof win>>;
const winAction = (f: (w: Win) => Promise<unknown>) => async () => {
  if (!inTauri) return;
  try {
    await f(await win());
  } catch (e) {
    logError(`window control: ${String(e)}`);
  }
};

/** `minimal`: vault-gate screens, so only drag region, brand and window controls. */
export function TitleBar({
  os,
  minimal,
  children,
}: {
  os?: string;
  minimal?: boolean;
  /** centre slot: the tab capsule */
  children?: ReactNode;
}) {
  const { data: showUsernames } = useSettings((s) => s.ui.showUsernames);
  const melt = useMelt();
  const snow = useSettings((s) => s.ui.snow).data !== false;
  const set = useSetSettings();
  const hidden = showUsernames === false;
  const lock = useLock();
  const remoteOpen = useUi((u) => u.remoteOpen);
  // Until platform info loads, guess from the UA so macOS never flashes Windows controls.
  const mac = (os ?? (navigator.userAgent.includes("Mac") ? "macos" : undefined)) === "macos";
  // frameless: our own Maximize button, so it must turn into Restore when maximized
  const [max, setMax] = useState(false);
  useEffect(() => {
    if (!inTauri || mac) return;
    let off: (() => void) | undefined;
    let dead = false;
    void win()
      .then(async (w) => {
        const sync = () =>
          void w.isMaximized().then(
            (m) => {
              setMax(m);
              // square corners, no edge (index.css .app-win)
              document.documentElement.toggleAttribute("data-max", m);
            },
            () => {},
          );
        sync();
        const un = await w.onResized(sync);
        if (dead) un();
        else off = un;
      })
      .catch((e: unknown) => logError(`window control: ${String(e)}`));
    return () => {
      dead = true;
      off?.();
    };
  }, [mac]);

  return (
    <header
      data-tauri-drag-region
      data-modal-pass
      className="titlebar group/bar @container/bar grid h-[var(--titlebar-h)] shrink-0 grid-cols-[1fr_auto_1fr] items-center gap-3 px-7"
      // macOS: clears the traffic lights (trafficLightPosition x 20, three 14 px buttons 20 px apart) + 12 px
      style={mac ? { paddingLeft: 86 } : undefined}
    >
      <div data-tauri-drag-region className="flex items-center gap-2 text-text-2">
        {/* narrow window or big UI scale, in this order (rem of the bar without its padding): the
            name goes, the tabs drop their labels, then their padding (Tabs), and at last the mark and
            the buttons go that the palette or Settings have as well. */}
        <Mark
          size={20}
          className={clsx("shrink-0 text-text-1", !minimal && "@max-[29rem]/bar:hidden")}
        />
        <span
          data-tauri-drag-region
          className={clsx(
            "text-13 whitespace-nowrap",
            !minimal &&
              "@max-[69.5rem]/bar:hidden group-has-[[data-wide]]/bar:@max-[77rem]/bar:hidden",
          )}
        >
          {t("app.name")}
        </span>
      </div>

      <div data-tauri-drag-region className="flex justify-center @max-[36.4rem]/bar:-mx-2">
        {children}
      </div>

      <div data-tauri-drag-region className="-mr-2 flex items-center justify-end gap-0.5">
        {!minimal && (
          <>
            {melt < 1 && showUsernames !== undefined && (
              <IconButton
                label={t(snow ? "title.snowOff" : "title.snowOn")}
                className="@max-[36.4rem]/bar:hidden"
                onClick={() => set.mutate({ ui: { snow: !snow } })}
              >
                {/* dimmed when off: a slash through all those arms is a blot */}
                <Snowflake size={16} strokeWidth={1.75} className={clsx(!snow && "opacity-45")} />
              </IconButton>
            )}
            {/* a remote session holds the screen: no palette or update log over it */}
            <IconButton
              label={t("title.search")}
              aria-haspopup="dialog"
              disabled={remoteOpen}
              onClick={() => useUi.setState({ paletteOpen: true })}
            >
              <Search size={16} strokeWidth={1.75} />
            </IconButton>
            <IconButton
              label={t("updates.open")}
              className="@max-[36.4rem]/bar:hidden"
              aria-haspopup="dialog"
              disabled={remoteOpen}
              onClick={() => openUpdateLog()}
            >
              <Megaphone size={16} strokeWidth={1.75} />
            </IconButton>
            <IconButton
              label={hidden ? t("title.privacyOn") : t("title.privacyOff")}
              className="@max-[36.4rem]/bar:hidden"
              onClick={() => set.mutate({ ui: { showUsernames: hidden } })}
            >
              {hidden ? (
                <EyeOff size={16} strokeWidth={1.75} />
              ) : (
                <Eye size={16} strokeWidth={1.75} />
              )}
            </IconButton>
            <IconButton label={t("title.lock")} className="@max-[29rem]/bar:hidden" onClick={lock}>
              <Lock size={16} strokeWidth={1.75} />
            </IconButton>
          </>
        )}
        {!mac && (
          <div className="win-ctl ml-2 flex items-center gap-1">
            <IconButton label={t("title.minimize")} onClick={winAction((w) => w.minimize())}>
              <Minus size={16} strokeWidth={1.75} />
            </IconButton>
            <IconButton
              label={t(max ? "title.restore" : "title.maximize")}
              onClick={winAction((w) => w.toggleMaximize())}
            >
              {max ? (
                <Copy size={13} strokeWidth={1.75} />
              ) : (
                <Square size={13} strokeWidth={1.75} />
              )}
            </IconButton>
            <IconButton
              label={t("title.close")}
              className="hover:bg-error! hover:text-on-image!"
              onClick={winAction((w) => w.close())}
            >
              <X size={16} strokeWidth={1.75} />
            </IconButton>
          </div>
        )}
      </div>
    </header>
  );
}
