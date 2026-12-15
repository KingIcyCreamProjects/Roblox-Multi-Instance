import { ChevronLeft, ChevronRight } from "lucide-react";
import { useUi, type Route } from "@/app/store";
import { Sheet } from "@/components/ui/Sheet";
import { LOCALE, t } from "@/lib/i18n";
import { UPDATES, type Update } from "./log";
import { openUpdateLog, useUpdateLog, useWhatsNew } from "./store";

export { openUpdateLog, useUpdateLog, useWhatsNew };

const day = (d: string) =>
  new Date(`${d}T00:00:00`).toLocaleDateString(LOCALE, {
    year: "numeric",
    month: "long",
    day: "numeric",
  });

const SECTIONS = [
  ["added", "updates.added"],
  ["improved", "updates.improved"],
  ["fixed", "updates.fixed"],
] as const;

const TABS: readonly string[] = ["home", "accounts", "discover", "devices"];

/** Close the log and open where the line points: a tab, or a settings row. */
function show(to: string) {
  useUpdateLog.setState({ open: false });
  if (TABS.includes(to)) useUi.getState().go(to as Route);
  else {
    useUi.setState({ settingsJump: to });
    useUi.getState().go("settings");
  }
}

function Detail({ u }: { u: Update }) {
  return (
    <article className="flex flex-col gap-4">
      <button
        type="button"
        // the list row that opened this is gone: focus lands here, which also scrolls to the top
        autoFocus
        onClick={() => useUpdateLog.setState({ pick: null })}
        className="-ml-2 inline-flex items-center gap-1 self-start rounded-control px-2 py-1 text-13 font-medium text-text-2 transition-colors duration-[var(--dur-quick)] hover:bg-surface-3 hover:text-text-1 active:bg-surface-2"
      >
        <ChevronLeft size={14} strokeWidth={1.75} aria-hidden />
        {t("updates.all")}
      </button>
      <header>
        <p className="text-12 text-text-3">
          {t("updates.version", { v: u.version })} · {day(u.date)}
        </p>
        <h3 className="text-16 font-semibold text-text-1">{u.title}</h3>
        <p className="mt-1 text-14 text-text-2">{u.summary}</p>
      </header>
      {u.metrics?.length ? (
        <section>
          <h4 className="mb-1.5 text-13 font-semibold text-text-1">{t("updates.speed")}</h4>
          <div className="overflow-hidden rounded-control bg-surface-2 shadow-[inset_0_0_0_1px_var(--hairline)]">
            <table className="w-full border-collapse text-left text-12 tnum">
              <thead>
                <tr className="border-b border-hairline text-text-3">
                  <th scope="col" className="px-3 py-2 font-medium">
                    {t("updates.metric")}
                  </th>
                  <th scope="col" className="px-3 py-2 font-medium">
                    {t("updates.before")}
                  </th>
                  <th scope="col" className="px-3 py-2 font-medium">
                    {t("updates.after")}
                  </th>
                </tr>
              </thead>
              <tbody>
                {u.metrics.map((m) => (
                  <tr key={m.label} className="border-t border-hairline first:border-t-0">
                    <td className="px-3 py-1.5 text-text-1">{m.label}</td>
                    <td className="px-3 py-1.5 text-text-3">{m.before}</td>
                    <td className="px-3 py-1.5 font-medium text-accent-text">{m.after}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      ) : null}
      {SECTIONS.map(([k, label]) =>
        u[k]?.length ? (
          <section key={k}>
            <h4 className="mb-1.5 text-13 font-semibold text-text-1">{t(label)}</h4>
            <ul className="flex list-disc flex-col gap-1 pl-5 text-13 text-text-2 marker:text-text-3">
              {u[k].map((line) =>
                typeof line === "string" ? (
                  <li key={line}>{line}</li>
                ) : (
                  <li key={line.text}>
                    {line.text}{" "}
                    <button
                      type="button"
                      onClick={() => show(line.to)}
                      className="inline-flex items-center gap-0.5 rounded-chip font-medium whitespace-nowrap text-accent-text hover:underline"
                    >
                      {t("updates.show")}
                      <ChevronRight size={12} strokeWidth={1.75} aria-hidden />
                    </button>
                  </li>
                ),
              )}
            </ul>
          </section>
        ) : null,
      )}
    </article>
  );
}

function List() {
  return (
    <ul className="flex flex-col gap-2">
      {UPDATES.map((u, i) => (
        <li key={u.version}>
          <button
            type="button"
            onClick={() => useUpdateLog.setState({ pick: u.version })}
            className="flex w-full items-center gap-3 rounded-control bg-surface-2 px-4 py-3 text-left shadow-[inset_0_0_0_1px_var(--hairline)] transition-colors duration-[var(--dur-quick)] hover:bg-surface-3 focus-visible:shadow-[var(--focus-ring)] active:bg-surface-2"
          >
            <span className="min-w-0 flex-1">
              <span className="flex items-center gap-2 text-12 text-text-3">
                {t("updates.version", { v: u.version })} · {day(u.date)}
                {i === 0 && (
                  <span className="rounded-full bg-accent/15 px-2 py-0.5 text-12 font-semibold text-accent-text">
                    {t("updates.newest")}
                  </span>
                )}
              </span>
              <span className="block text-14 font-semibold text-text-1">{u.title}</span>
              <span className="block truncate text-13 text-text-2">{u.summary}</span>
            </span>
            <ChevronRight size={16} strokeWidth={1.75} aria-hidden className="text-text-3" />
          </button>
        </li>
      ))}
    </ul>
  );
}

export function UpdateLog() {
  const { open, pick } = useUpdateLog();
  const u = UPDATES.find((x) => x.version === pick);
  return (
    <Sheet
      open={open}
      onOpenChange={(o) => useUpdateLog.setState({ open: o })}
      title={t("updates.title")}
      description={t("updates.desc")}
      width={520}
      // fixed: the list and a release's notes differ in height
      height={560}
      centered
    >
      {u ? <Detail u={u} /> : <List />}
    </Sheet>
  );
}
