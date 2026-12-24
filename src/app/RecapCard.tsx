import "@/lib/i18n/history";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";
import { AnimatePresence } from "motion/react";
import * as m from "motion/react-m";
import { IconButton } from "@/components/ui/IconButton";
import { Avatar } from "@/features/accounts/Avatar";
import { played } from "@/features/accounts/History";
import { label } from "@/features/accounts/model";
import { useAccounts } from "@/features/accounts/useAccounts";
import { LOCALE, t } from "@/lib/i18n";
import { call, type AccountView, type Recap } from "@/lib/ipc";
import { MotionFeatures, usePop } from "@/lib/motion";
import { reportError } from "@/lib/report";

const KEY = ["recap"];

/** Last week in one card, from Monday until it is closed (watcher/history.rs). "While you were
 * away" comes first: both sit in the same corner. */
export function RecapCard() {
  const qc = useQueryClient();
  const { data } = useQuery({
    queryKey: KEY,
    queryFn: () => call("history_recap"),
    refetchInterval: 3_600_000, // Monday comes while RMI runs
    meta: { silent: true },
  });
  const { data: away } = useQuery({
    queryKey: ["farm"],
    queryFn: () => call("farm_summary"),
    meta: { silent: true },
  });
  const { data: list } = useAccounts();
  // rows of removed accounts do not count: FarmCard shows nothing for them
  const show =
    !!data &&
    !!list &&
    !!away &&
    !away.some((r) => list.accounts.some((a) => a.id === r.accountId));
  const close = () => {
    qc.setQueryData<Recap | null>(KEY, null);
    call("history_recap_clear").catch(reportError);
  };
  return (
    <MotionFeatures>
      <AnimatePresence>
        {show && <Card recap={data} accounts={list.accounts} close={close} />}
      </AnimatePresence>
    </MotionFeatures>
  );
}

function week(from: string) {
  const a = new Date(`${from}T00:00`);
  const b = new Date(a);
  b.setDate(b.getDate() + 6);
  return new Intl.DateTimeFormat(LOCALE, { day: "numeric", month: "long" }).formatRange(a, b);
}

function against({ sec, before }: Recap) {
  if (before === null) return null;
  const diff = sec - before;
  if (Math.abs(diff) < 60) return t("recap.same");
  return t(diff > 0 ? "recap.more" : "recap.less", { time: played(Math.abs(diff)) });
}

function Card({
  recap,
  accounts,
  close,
}: {
  recap: Recap;
  accounts: AccountView[];
  close: () => void;
}) {
  // an account removed meanwhile has no row, its hours still count
  const rows = recap.rows.flatMap((r) => {
    const a = accounts.find((x) => x.id === r.accountId);
    return a ? [{ ...r, a }] : [];
  });
  const most = Math.max(...rows.map((r) => r.sec), 1);
  const than = against(recap);
  return (
    <m.section
      {...usePop()}
      aria-labelledby="recap-h"
      // the same place and width as "While you were away" (FarmCard)
      className="absolute top-1 right-7 z-30 flex max-h-[calc(100%-1rem)] w-[25rem] max-w-[calc((100%-3.5rem)*0.42)] origin-top-right flex-col glass rounded-panel"
    >
      <header className="flex shrink-0 items-center gap-2 pt-2.5 pr-2.5 pl-4">
        <h2 id="recap-h" className="flex-1 text-14 font-semibold text-text-1">
          {t("recap.title")}
          <span className="ml-2 text-12 font-normal whitespace-nowrap text-text-3">
            {week(recap.from)}
          </span>
        </h2>
        <IconButton label={t("recap.close")} onClick={close}>
          <X size={16} strokeWidth={1.75} />
        </IconButton>
      </header>
      <div className="shrink-0 px-4 pt-1 pb-3">
        <p className="text-28 leading-tight font-semibold text-text-1 tnum">{played(recap.sec)}</p>
        <p className="mt-0.5 text-12 text-text-2 tnum">{than ?? t("recap.total")}</p>
      </div>
      <ul className="fade-b min-h-0 overflow-y-auto px-4 pb-4">
        {rows.map(({ a, sec, drops }) => (
          <li key={a.id} className="flex min-h-13 items-center gap-3 py-1.5">
            <Avatar a={a} size={30} round />
            <span className="min-w-0 flex-1">
              <span className="flex items-baseline gap-3 text-13 text-text-1">
                <span data-pii className="min-w-0 flex-1 truncate font-medium">
                  {label(a)}
                </span>
                <span className="shrink-0 tnum">{played(sec)}</span>
              </span>
              <span aria-hidden className="mt-1 block h-[3px] rounded-full bg-surface-1">
                <span
                  className="block h-full rounded-full bg-accent-hover"
                  style={{ width: `${(sec / most) * 100}%` }}
                />
              </span>
              <span className="mt-1 block text-12 text-text-3 tnum">
                {drops ? t("recap.dropped", { n: drops }) : t("recap.clean")}
              </span>
            </span>
          </li>
        ))}
      </ul>
    </m.section>
  );
}
