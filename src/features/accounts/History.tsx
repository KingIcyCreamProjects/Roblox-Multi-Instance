import "@/lib/i18n/history";
import * as Tooltip from "@radix-ui/react-tooltip";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { useState } from "react";
import { LOCALE, t, type MsgKey } from "@/lib/i18n";
import { call, type AccountHistory, type HistoryDrop } from "@/lib/ipc";

/** Drops shown before "Show all". */
const FEW = 3;

/** "3 h 5 min", "12 min". */
export function played(sec: number) {
  const min = Math.floor(sec / 60);
  return min < 60
    ? t("farm.min", { m: min })
    : t("farm.hour", { h: Math.floor(min / 60), m: min % 60 });
}

const fmt = (o: Intl.DateTimeFormatOptions) => new Intl.DateTimeFormat(LOCALE, o);
const weekday = fmt({ weekday: "long" });
const letter = fmt({ weekday: "narrow" });
const time = fmt({ hour: "2-digit", minute: "2-digit", hour12: false });
const date = fmt({ day: "numeric", month: "short" });

/** Rust sends plain local dates: read as local, not as UTC midnight. */
const local = (day: string) => new Date(`${day}T00:00`);

/** "Today 14:20", "Monday 09:12", "3 Dec 22:01". */
export function when(at: number, now = Date.now()) {
  const d = new Date(at * 1000);
  const midnight = new Date(now).setHours(0, 0, 0, 0);
  const days = Math.round((midnight - new Date(d).setHours(0, 0, 0, 0)) / 86_400_000);
  const day =
    days < 2
      ? new Intl.RelativeTimeFormat(LOCALE, { numeric: "auto" }).format(-days, "day")
      : days < 7
        ? weekday.format(d)
        : date.format(d);
  return `${day[0].toUpperCase()}${day.slice(1)} ${time.format(d)}`;
}

/** Hours played this week and every drop of one account (watcher/history.rs). */
export function History({ id }: { id: string }) {
  const { data } = useQuery({
    queryKey: ["history", id],
    queryFn: () => call("history_account", { id }),
    refetchInterval: 60_000, // the hours of a running account; a drop refetches by itself
    staleTime: 60_000, // opened again later: ask at once, not a minute after
    meta: { silent: true },
  });
  if (!data) return null; // off in Settings
  const total = data.days.reduce((n, d) => n + d.sec, 0);
  if (!total && !data.drops.length)
    return <p className="text-12 text-text-3">{t("history.none")}</p>;
  return (
    <section className="flex animate-fade-in flex-col gap-3">
      <h3 className="flex items-baseline gap-1.5 text-12 font-normal text-text-3">
        <span className="text-16 font-semibold text-text-1 tnum">{played(total)}</span>
        {t("history.week")}
      </h3>
      <Week days={data.days} />
      <Drops drops={data.drops} idle={data.days.reduce((n, d) => n + d.idle, 0)} />
    </section>
  );
}

function Week({ days }: { days: AccountHistory["days"] }) {
  const most = Math.max(...days.map((d) => d.sec), 1);
  return (
    <ol className="flex">
      {days.map((d, i) => {
        const vars = { day: weekday.format(local(d.day)), time: played(d.sec), n: d.drops };
        const text = t(d.drops ? "history.dayDrops" : "history.day", vars);
        const today = i === days.length - 1;
        return (
          <Tooltip.Root key={d.day} delayDuration={0}>
            <Tooltip.Trigger asChild>
              <li
                aria-label={text}
                className="group flex flex-1 flex-col items-center gap-1.5 rounded-chip"
              >
                <span className="flex h-12 w-full items-end justify-center border-b border-hairline">
                  <span
                    aria-hidden
                    className={clsx(
                      "w-5 rounded-t-[4px] transition-[height,background-color] duration-[var(--dur-move)] ease-[var(--ease-out)]",
                      today ? "bg-accent-hover" : "bg-text-3/50 group-hover:bg-text-3",
                    )}
                    style={{ height: d.sec ? `max(3px, ${(d.sec / most) * 100}%)` : 0 }}
                  />
                </span>
                <span
                  aria-hidden
                  className={clsx("text-12", today ? "font-semibold text-text-1" : "text-text-3")}
                >
                  {letter.format(local(d.day))}
                </span>
              </li>
            </Tooltip.Trigger>
            <Tooltip.Portal>
              <Tooltip.Content
                sideOffset={2}
                className="glass z-50 rounded-chip px-2 py-1 text-12 text-text-1 tnum"
              >
                {text}
              </Tooltip.Content>
            </Tooltip.Portal>
          </Tooltip.Root>
        );
      })}
    </ol>
  );
}

function Drops({ drops, idle }: { drops: HistoryDrop[]; idle: number }) {
  const [all, setAll] = useState(false);
  const back = (s: number | null) =>
    s === null
      ? t("history.away")
      : t("history.back", { time: s < 60 ? t("history.sec", { s }) : played(s) });
  return (
    <>
      {drops.length > 0 && (
        <ul aria-label={t("history.drops")} className="flex flex-col">
          {(all ? drops : drops.slice(0, FEW)).map((d) => (
            <li key={d.at} className="flex items-baseline gap-3 py-1 text-12">
              <span className="min-w-0 flex-1 text-13 text-text-1">
                {t(`history.why.${d.why}` as MsgKey)}
              </span>
              <span className="shrink-0 text-right text-text-3 tnum">
                {when(d.at)}, {back(d.back)}
              </span>
            </li>
          ))}
        </ul>
      )}
      {drops.length > FEW && (
        <button
          type="button"
          aria-expanded={all}
          onClick={() => setAll(!all)}
          className="-mx-2 -mt-2 self-start rounded-control px-2 py-1 text-12 font-semibold text-text-2 transition-colors duration-[var(--dur-quick)] hover:bg-surface-3 hover:text-text-1"
        >
          {all ? t("history.less") : t("history.all", { n: drops.length })}
        </button>
      )}
      {idle > 0 && <p className="text-12 text-text-3 tnum">{t("history.idle", { n: idle })}</p>}
    </>
  );
}
