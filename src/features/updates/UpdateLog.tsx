import { ChevronLeft, ChevronRight } from "lucide-react";
import { useEffect, useRef } from "react";
import { useUi, type Route } from "@/app/store";
import { Sheet } from "@/components/ui/Sheet";
import { LOCALE, t } from "@/lib/i18n";
import { UPDATES, type Highlight, type Line, type Update } from "./log";
import { openUpdateLog, useUpdateLog, useWhatsNew } from "./store";
import { Glider } from "@/components/ui/Glider";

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

const TABS: readonly string[] = ["home", "accounts", "wall", "discover", "presets", "devices"];

/** Close the log and open where the line points: a tab, or a settings row. */
function show(to: string) {
  useUpdateLog.setState({ open: false });
  if (TABS.includes(to)) useUi.getState().go(to as Route);
  else {
    useUi.setState({ settingsJump: to });
    useUi.getState().go("settings");
  }
}

function ShowMe({ to }: { to: string }) {
  return (
    <button
      type="button"
      onClick={() => show(to)}
      className="inline-flex items-center gap-0.5 rounded-chip font-medium whitespace-nowrap text-accent-text hover:underline"
    >
      {t("updates.show")}
      <ChevronRight size={12} strokeWidth={1.75} aria-hidden />
    </button>
  );
}

/** The picture is decoration: the words next to it say the same. */
function Big({ h, wide }: { h: Highlight; wide: boolean }) {
  return (
    <li className={wide ? "col-span-2" : "col-span-2 @md:col-span-1"}>
      <img
        src={h.image}
        alt=""
        draggable={false}
        className={`w-full rounded-panel object-cover object-top shadow-[0_0_0_1px_var(--hairline)] ${wide ? "aspect-[5/2]" : "aspect-[4/3]"}`}
      />
      <h4 className="mt-2.5 text-14 font-semibold text-text-1">{h.title}</h4>
      <p className="mt-0.5 text-13 text-text-2">
        {h.text} {h.to && <ShowMe to={h.to} />}
      </p>
    </li>
  );
}

function Lines({ lines }: { lines: Line[] }) {
  return (
    <ul className="flex list-disc flex-col gap-1 pl-5 text-13 text-text-2 marker:text-text-3">
      {lines.map((l) =>
        typeof l === "string" ? (
          <li key={l}>{l}</li>
        ) : (
          <li key={l.text}>
            {l.text} {l.to && <ShowMe to={l.to} />}
          </li>
        ),
      )}
    </ul>
  );
}

/** A long list, one row for each part of the app. */
function Areas({ lines }: { lines: Line[] }) {
  const areas = new Map<string, Line[]>();
  for (const l of lines) {
    const area = (typeof l !== "string" && l.area) || "";
    areas.set(area, [...(areas.get(area) ?? []), l]);
  }
  return [...areas].map(([area, ls]) => (
    <div
      key={area}
      className="grid gap-x-4 gap-y-1 border-t border-hairline py-2.5 first-of-type:border-t-0 first-of-type:pt-0 last:pb-0 @md:grid-cols-[7rem_1fr]"
    >
      <h5 className="text-13 font-medium text-text-1">{area}</h5>
      <Lines lines={ls} />
    </div>
  ));
}

function Detail({ u }: { u: Update }) {
  const gains = u.metrics?.some((m) => m.gain);
  return (
    <article className="@container flex flex-col gap-5">
      <button
        type="button"
        // the list row that opened this is gone: focus lands here, which also scrolls to the top
        autoFocus
        onClick={() => useUpdateLog.setState({ pick: null })}
        className="mt-1 -ml-2 inline-flex items-center gap-1 self-start rounded-control px-2 py-1 text-13 font-medium text-text-2 transition-colors duration-[var(--dur-quick)] hover:bg-surface-3 hover:text-text-1 active:bg-surface-2"
      >
        <ChevronLeft size={14} strokeWidth={1.75} aria-hidden />
        {t("updates.all")}
      </button>
      <header>
        <p className="text-12 text-text-3">
          {t("updates.version", { v: u.version })} · {day(u.date)}
        </p>
        <h3 className="mt-0.5 text-16 font-semibold text-text-1">{u.title}</h3>
        <p className="mt-1 text-14 text-text-2">{u.summary}</p>
      </header>
      {u.highlights && (
        <ul className="grid grid-cols-2 gap-x-4 gap-y-5">
          {u.highlights.map((h, i) => (
            <Big key={h.title} h={h} wide={i === 0} />
          ))}
        </ul>
      )}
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
                  {gains && (
                    <th scope="col" className="px-3 py-2 text-right font-medium">
                      {t("updates.gain")}
                    </th>
                  )}
                </tr>
              </thead>
              <tbody>
                {u.metrics.map((m) => (
                  <tr key={m.label} className="border-t border-hairline first:border-t-0">
                    <td className="px-3 py-1.5 text-text-1">{m.label}</td>
                    <td className="px-3 py-1.5 text-text-3">{m.before}</td>
                    <td className="px-3 py-1.5 font-medium text-accent-text">{m.after}</td>
                    {gains && <td className="px-3 py-1.5 text-right text-text-1">{m.gain}</td>}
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
            {u[k].some((l) => typeof l !== "string" && l.area) ? (
              <Areas lines={u[k]} />
            ) : (
              <Lines lines={u[k]} />
            )}
          </section>
        ) : null,
      )}
    </article>
  );
}

/** `from`: the release just read, whose row takes the focus back. */
function List({ from }: { from: string | null }) {
  return (
    <ul className="flex flex-col">
      <Glider hoverOnly />
      {UPDATES.map((u, i) => (
        <li key={u.version} className="border-b border-hairline last:border-b-0">
          <button
            type="button"
            autoFocus={u.version === from}
            onClick={() => useUpdateLog.setState({ pick: u.version })}
            className="-mx-3 flex w-[calc(100%+1.5rem)] items-center gap-3 rounded-control px-3 py-3 text-left focus-visible:shadow-[var(--focus-ring)]"
            data-hov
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
              <span className="mt-0.5 block text-14 font-semibold text-text-1">{u.title}</span>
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
  // the release read last in this opening; a fresh opening starts at the top
  const from = useRef<string | null>(null);
  useEffect(() => {
    if (!open) from.current = null;
    else if (pick) from.current = pick;
  }, [open, pick]);
  return (
    <Sheet
      open={open}
      onOpenChange={(o) => useUpdateLog.setState({ open: o })}
      title={t("updates.title")}
      description={t("updates.desc")}
      width={640}
      // fixed: the list and a release's notes differ in height
      height={680}
      centered
    >
      {u ? <Detail u={u} /> : <List from={from.current} />}
    </Sheet>
  );
}
