import clsx from "clsx";
import { ChevronDown, ChevronUp } from "lucide-react";
import { useEffect, useRef } from "react";
import { useSetSettings, useSettings } from "@/app/useSettings";
import { t } from "@/lib/i18n";
import { TAB_ITEMS, tabOrder } from "./Tabs";

const arrow =
  "inline-grid size-8 place-items-center rounded-control text-text-2 transition-colors duration-[var(--dur-quick)] hover:bg-surface-3 hover:text-text-1 aria-disabled:opacity-30 aria-disabled:hover:bg-transparent aria-disabled:hover:text-text-2";

/** Move tabs up and down; saves on every move. Used by the tour and Settings. */
export function TabOrder() {
  const { data: s } = useSettings();
  const set = useSetSettings();
  const order = tabOrder(s);
  // Keep keyboard focus on the moved row's arrow after the list reorders.
  const refocus = useRef<string | null>(null);
  const key = order.join();
  useEffect(() => {
    if (refocus.current) document.getElementById(refocus.current)?.focus();
    refocus.current = null;
  }, [key]);
  const move = (i: number, by: -1 | 1) => {
    if (i + by < 0 || i + by >= order.length) return;
    refocus.current = `tab-move-${order[i]}-${by}`;
    const next = [...order];
    [next[i], next[i + by]] = [next[i + by]!, next[i]!];
    set.mutate({ ui: { tabOrder: next } });
  };
  return (
    <ol aria-label={t("tabs.order")} className="flex flex-col">
      {order.map((r, i) => {
        const { icon: Icon, label } = TAB_ITEMS[r];
        const name = t(label);
        return (
          <li
            key={r}
            className="flex items-center gap-3 border-t border-[var(--hairline)] py-1.5 pr-1 pl-4 first:border-t-0"
          >
            <span className="w-4 text-13 text-text-3 tabular-nums">{i + 1}</span>
            {/* Automation off: its tab is hidden, so dimmed here; it keeps its place for later */}
            <span
              className={clsx(
                "flex flex-1 items-center gap-3",
                r === "automation" && s?.automation.enabled === false && "opacity-50",
              )}
            >
              <Icon size={16} strokeWidth={1.75} />
              <span className="flex-1 text-14 font-semibold text-text-1">{name}</span>
            </span>
            <button
              type="button"
              id={`tab-move-${r}--1`}
              className={arrow}
              aria-disabled={i === 0}
              aria-label={t("tabs.up", { name })}
              onClick={() => move(i, -1)}
            >
              <ChevronUp size={16} strokeWidth={1.75} aria-hidden />
            </button>
            <button
              type="button"
              id={`tab-move-${r}-1`}
              className={arrow}
              aria-disabled={i === order.length - 1}
              aria-label={t("tabs.down", { name })}
              onClick={() => move(i, 1)}
            >
              <ChevronDown size={16} strokeWidth={1.75} aria-hidden />
            </button>
          </li>
        );
      })}
    </ol>
  );
}
