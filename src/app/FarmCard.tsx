import { useQuery, useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";
import { AnimatePresence } from "motion/react";
import * as m from "motion/react-m";
import { IconButton } from "@/components/ui/IconButton";
import { Avatar } from "@/features/accounts/Avatar";
import { label } from "@/features/accounts/model";
import { useAccounts } from "@/features/accounts/useAccounts";
import { t } from "@/lib/i18n";
import { call, type AccountView, type FarmRow } from "@/lib/ipc";
import { MotionFeatures, usePop } from "@/lib/motion";
import { reportError } from "@/lib/report";

const KEY = ["farm"];

function ran(sec: number) {
  const min = Math.floor(sec / 60);
  return min < 60
    ? t("farm.min", { m: min })
    : t("farm.hour", { h: Math.floor(min / 60), m: min % 60 });
}

/** "While you were away": how long each account ran, dropped and came back. Rust decides when there is
 * something to say (watcher/farm.rs) and sends the rows in order, trouble first. */
export function FarmCard() {
  const qc = useQueryClient();
  const { data } = useQuery({
    queryKey: KEY,
    queryFn: () => call("farm_summary"),
    meta: { silent: true },
  });
  const { data: list } = useAccounts();
  // an account removed meanwhile has nothing to show
  const rows = (data ?? []).flatMap((r) => {
    const a = list?.accounts.find((x) => x.id === r.accountId);
    return a ? [{ ...r, a }] : [];
  });
  const close = () => {
    qc.setQueryData<FarmRow[]>(KEY, []);
    call("farm_clear").catch(reportError);
  };
  return (
    <MotionFeatures>
      <AnimatePresence>{rows.length > 0 && <Card rows={rows} close={close} />}</AnimatePresence>
    </MotionFeatures>
  );
}

function Card({ rows, close }: { rows: (FarmRow & { a: AccountView })[]; close: () => void }) {
  return (
    <m.section
      {...usePop()}
      aria-labelledby="farm-h"
      // as wide as the Accounts panel (PANEL_W), which it then covers edge to edge
      className="absolute top-1 right-7 z-30 flex max-h-[calc(100%-1rem)] w-[25rem] max-w-[calc((100%-3.5rem)*0.42)] origin-top-right flex-col glass rounded-panel"
    >
      <header className="flex shrink-0 items-center gap-2 pt-2.5 pr-2.5 pb-1 pl-4">
        <h2 id="farm-h" className="flex-1 text-14 font-semibold text-text-1">
          {t("farm.title")}
        </h2>
        <IconButton label={t("farm.close")} onClick={close}>
          <X size={16} strokeWidth={1.75} />
        </IconButton>
      </header>
      <ul className="fade-b min-h-0 overflow-y-auto px-4 pb-4">
        {rows.map(({ a, ranSec, drops, rejoins, down }) => (
          <li key={a.id} className="flex min-h-12 items-center gap-3 py-1">
            <Avatar a={a} size={30} round />
            <span className="min-w-0 flex-1">
              <span data-pii className="block truncate text-13 font-medium text-text-1">
                {label(a)}
              </span>
              {drops > 0 && (
                <span className="block text-12 text-text-2 tnum">
                  {t("farm.drops", { n: drops })}
                  {rejoins > 0 && ` · ${t("farm.rejoins", { n: rejoins })}`}
                </span>
              )}
            </span>
            <span className="shrink-0 text-right text-13 text-text-1 tnum">
              {ran(ranSec)}
              {down && (
                <span className="block text-12 font-semibold text-error">{t("farm.down")}</span>
              )}
            </span>
          </li>
        ))}
      </ul>
    </m.section>
  );
}
