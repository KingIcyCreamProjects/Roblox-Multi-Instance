import "@/lib/i18n/accounts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Lock, X } from "lucide-react";
import { IconButton } from "@/components/ui/IconButton";
import { ago } from "@/features/accounts/model";
import { call } from "@/lib/ipc";
import { t } from "@/lib/i18n";
import { reportError } from "@/lib/report";

// under the account list, so a launch refreshes it too
const KEY = ["accounts", "private"];

/** The private servers accounts were launched to: a click puts the link back in the field. */
export function PrivatePicks({
  value,
  onPick,
}: {
  /** what the field holds: that one is not offered again */
  value: string;
  onPick: (link: string) => void;
}) {
  const qc = useQueryClient();
  const { data = [] } = useQuery({
    queryKey: KEY,
    queryFn: () => call("private_servers_list"),
    meta: { silent: true },
  });
  const list = data.filter((s) => s.link !== value.trim());
  if (!list.length) return null;
  const forget = (link: string) =>
    call("private_server_forget", { link })
      .catch(reportError)
      .finally(() => void qc.invalidateQueries({ queryKey: KEY }));
  return (
    <div className="flex flex-col gap-1">
      <p className="text-12 font-medium text-text-2">{t("private.title")}</p>
      <ul className="-mx-2 flex max-h-28 flex-col overflow-y-auto">
        {list.map((s) => {
          const name = s.name ?? t("pv.private");
          return (
            <li key={s.link} className="group/pick flex h-8 shrink-0 items-center gap-1">
              <button
                type="button"
                title={t("private.use")}
                onClick={() => onPick(s.link)}
                className="flex h-8 min-w-0 flex-1 items-center gap-2 rounded-control px-2 text-left text-13 text-text-1 hover:bg-surface-3 focus-visible:shadow-[var(--focus-ring)]"
              >
                <Lock size={13} strokeWidth={2} aria-hidden className="shrink-0 text-text-3" />
                <span className="min-w-0 flex-1 truncate">{name}</span>
                <span className="shrink-0 text-12 text-text-3 tnum">{ago(s.lastPlayedAt)}</span>
              </button>
              <IconButton
                label={t("private.forget", { name })}
                className="opacity-0 group-hover/pick:opacity-100 focus-visible:opacity-100"
                onClick={() => void forget(s.link)}
              >
                <X size={14} strokeWidth={2} />
              </IconButton>
            </li>
          );
        })}
      </ul>
    </div>
  );
}
