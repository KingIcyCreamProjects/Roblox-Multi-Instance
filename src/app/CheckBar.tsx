import { useQuery } from "@tanstack/react-query";
import { Hand } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { call } from "@/lib/ipc";
import { t } from "@/lib/i18n";
import { reportError } from "@/lib/report";
import { useSettings } from "./useSettings";

/** Clients that wait at Roblox's bot check: which account each one is, and a way to its window.
 * Rust says when that changes (`watcherStatus`); the person answers the check, never RMI.
 * Hidden when `watcher.botCheck` is off; detection and the hands-off rule still run. */
export function CheckBar() {
  const { data: showBotCheck } = useSettings((s) => s.watcher.botCheck !== false);
  const { data } = useQuery({
    queryKey: ["watcherStatus"],
    queryFn: () => call("watcher_status"),
    meta: { silent: true },
  });
  if (showBotCheck === false) return null;
  const waiting = data?.clients.filter((c) => c.atCheck) ?? [];
  if (!waiting.length) return null;
  return (
    <ul
      role="status"
      className="glass-panel mx-7 mb-2 flex max-h-40 flex-col gap-2 overflow-y-auto rounded-panel px-4 py-2 text-13 text-text-2"
    >
      {waiting.map((c) => (
        <li key={c.pid} className="flex items-center gap-3">
          <Hand size={14} strokeWidth={1.75} className="shrink-0 text-accent-text" aria-hidden />
          <p className="min-w-0 flex-1">
            <span data-pii={!!c.username || undefined} className="font-medium text-text-1">
              {c.username ?? t("check.anon")}
            </span>{" "}
            {t("check.waits")}
          </p>
          <Button sm onClick={() => void call("watcher_show", { pid: c.pid }).catch(reportError)}>
            {t("check.show")}
          </Button>
        </li>
      ))}
    </ul>
  );
}
