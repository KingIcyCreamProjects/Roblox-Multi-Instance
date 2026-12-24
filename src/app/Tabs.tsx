import * as Tooltip from "@radix-ui/react-tooltip";
import clsx from "clsx";
import {
  Bot,
  Compass,
  House,
  Layers,
  MonitorPlay,
  MonitorSmartphone,
  Settings,
  Users,
} from "lucide-react";
import type { ComponentType, SyntheticEvent } from "react";
import { useSettings } from "@/app/useSettings";
import { Glider } from "@/components/ui/Glider";
import type { Settings as SettingsT } from "@/lib/ipc";
import { t, type MsgKey } from "@/lib/i18n";
import { useUi, type Route } from "./store";

type Item = {
  label: MsgKey;
  icon: ComponentType<{ size?: number; strokeWidth?: number }>;
};

export const TAB_ITEMS: Record<Route, Item> = {
  home: { label: "nav.home", icon: House },
  accounts: { label: "nav.accounts", icon: Users },
  wall: { label: "nav.wall", icon: MonitorPlay },
  discover: { label: "nav.discover", icon: Compass },
  presets: { label: "nav.presets", icon: Layers },
  automation: { label: "nav.automation", icon: Bot },
  devices: { label: "nav.devices", icon: MonitorSmartphone },
  settings: { label: "nav.settings", icon: Settings },
};

export const DEFAULT_ORDER = Object.keys(TAB_ITEMS) as Route[];

/** Saved order, cleaned: unknown and repeated entries dropped, a missing (new) tab goes behind
 * the one it follows by default. */
export function tabOrder(s: SettingsT | undefined): Route[] {
  return cleanTabOrder(s?.ui.tabOrder);
}

function cleanTabOrder(order: string[] | undefined): Route[] {
  const saved = (order ?? []).filter((r): r is Route => Object.hasOwn(TAB_ITEMS, r));
  const out = [...new Set(saved)];
  DEFAULT_ORDER.forEach((r, i) => {
    // never among the first two (Automation may be hidden): RMI opens on the tab they put first
    if (!out.includes(r)) out.splice(Math.max(2, out.indexOf(DEFAULT_ORDER[i - 1]!) + 1), 0, r);
  });
  return out;
}

/** A tab that shows its label needs no tooltip repeating it (Radix skips a prevented event). */
const noTipWithLabel = (e: SyntheticEvent<HTMLElement>) => {
  if (e.currentTarget.querySelector("span")!.offsetWidth > 1) e.preventDefault();
};

/** From this width of the title bar on all labels fit beside its buttons (macOS has fewer). */
const labelCls = {
  win: "@max-[60.5rem]/bar:sr-only",
  winAll: "@max-[68rem]/bar:sr-only",
  mac: "@max-[53.5rem]/bar:sr-only",
  macAll: "@max-[61rem]/bar:sr-only",
};

/** Top tab capsule in the saved order, Automation only while enabled. */
export function Tabs({ automation, mac }: { automation: boolean; mac?: boolean }) {
  const route = useUi((u) => u.route);
  const go = useUi((u) => u.go);
  const remoteOpen = useUi((u) => u.remoteOpen);
  const { data: savedOrder } = useSettings((s) => s.ui.tabOrder);
  return (
    <nav
      aria-label={t("nav.main")}
      inert={remoteOpen}
      // eight tabs: the title bar drops the name earlier
      data-wide={automation || undefined}
      className={clsx(
        "glass-panel flex gap-0.5 rounded-full p-1 transition-opacity @max-[41.3rem]/bar:gap-0 duration-[var(--dur-base)]",
        // blocked during a remote session: dimmed like the buttons beside it
        remoteOpen && "opacity-40",
      )}
    >
      <Glider className="bg-accent shadow-[inset_0_1px_0_rgb(255_255_255/0.28)]" />
      {cleanTabOrder(savedOrder)
        .filter((r) => r !== "automation" || automation)
        .map((r) => {
          const active = route === r;
          const { icon: Icon, label } = TAB_ITEMS[r];
          return (
            // the same styled tooltip as IconButton: it names the tab once that shrinks to its icon
            <Tooltip.Root key={r}>
              <Tooltip.Trigger asChild>
                <button
                  type="button"
                  data-hov
                  onClick={() => go(r)}
                  onPointerMove={noTipWithLabel}
                  onFocus={noTipWithLabel}
                  aria-current={active ? "page" : undefined}
                  className={clsx(
                    "relative flex h-8 shrink-0 items-center gap-1.5 rounded-full px-3 text-13 font-semibold transition-colors duration-[var(--dur-quick)] @max-[41.3rem]/bar:px-2",
                    active ? "text-accent-ink" : "text-text-2 hover:text-text-1",
                    "focus-visible:shadow-[var(--focus-ring)]",
                  )}
                >
                  <Icon size={16} strokeWidth={1.75} />
                  {/* icon-only when the title bar gets too narrow (window width, UI scale) */}
                  <span className={labelCls[`${mac ? "mac" : "win"}${automation ? "All" : ""}`]}>
                    {t(label)}
                  </span>
                </button>
              </Tooltip.Trigger>
              <Tooltip.Portal>
                <Tooltip.Content
                  sideOffset={6}
                  className="glass z-50 rounded-chip px-2 py-1 text-12 text-text-1"
                >
                  {t(label)}
                </Tooltip.Content>
              </Tooltip.Portal>
            </Tooltip.Root>
          );
        })}
    </nav>
  );
}
