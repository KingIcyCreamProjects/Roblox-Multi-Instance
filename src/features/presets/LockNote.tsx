import "@/lib/i18n/presets";
import { CalendarClock } from "lucide-react";
import { useSettings } from "@/app/useSettings";
import { t } from "@/lib/i18n";
import { presetsOf, whenText } from "./model";
import { usePresetsStatus } from "./usePresets";

/** That far ahead the lock screen says what will not happen while it is locked. */
const AHEAD = 12 * 3_600_000;

export function LockNote() {
  const { data: s } = useSettings((s) => ({ all: presetsOf(s), hide: !s.ui.showUsernames }));
  const { data: status } = usePresetsStatus();
  const due = status?.presets.find((x) => x.waiting);
  const soon = status?.presets
    .filter((x) => x.next && new Date(x.next).getTime() - Date.now() < AHEAD)
    .sort((a, b) => a.next!.localeCompare(b.next!))[0];
  const st = due ?? soon;
  if (!s || !st) return null;
  const name = (!s.hide && s.all.find((p) => p.id === st.id)?.name) || t("pre.anon");
  return (
    <p
      role="status"
      className="flex animate-fade-in items-start gap-2.5 border-t border-hairline pt-4 text-13 text-pretty text-text-2"
    >
      <CalendarClock
        size={15}
        strokeWidth={1.75}
        aria-hidden
        className="mt-0.5 shrink-0 text-accent-text"
      />
      {due ? t("pre.lock.due", { name }) : t("pre.lock.soon", { name, when: whenText(st.next!) })}
    </p>
  );
}
