import "@/lib/i18n/presets";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import clsx from "clsx";
import { CalendarClock, Layers, Pencil, Play, Plus, Square, TriangleAlert } from "lucide-react";
import { useMemo, useState } from "react";
import { useUi } from "@/app/store";
import { useSettings } from "@/app/useSettings";
import { Button } from "@/components/ui/Button";
import { Empty } from "@/components/ui/Empty";
import { Glider } from "@/components/ui/Glider";
import { IconButton } from "@/components/ui/IconButton";
import { Avatar } from "@/features/accounts/Avatar";
import { useAccounts } from "@/features/accounts/useAccounts";
import { ErrorLine } from "@/features/discover/shared";
import { startPreset, useLaunch } from "@/features/playbar/usePlay";
import { t } from "@/lib/i18n";
import { call, type AccountView, type Preset, type PresetState } from "@/lib/ipc";
import { reportError } from "@/lib/report";
import { Checks } from "./Checks";
import { clock, missText, presetsOf, whenText } from "./model";
import { blank, PresetSheet } from "./PresetSheet";
import { usePresetsStatus } from "./usePresets";
import { Week } from "./Week";

/** Up to three faces, then a number, in a fixed width: faces and names of all rows line up. */
function Faces({ who }: { who: AccountView[] }) {
  const shown = who.slice(0, who.length > 3 ? 2 : 3);
  const more = who.length - shown.length;
  const ring = "rounded-full shadow-[0_0_0_2px_var(--glass)]";
  return (
    <span aria-hidden className="flex w-20 shrink-0 items-center -space-x-2.5">
      {shown.map((a) => (
        <span key={a.id} className={ring}>
          <Avatar a={a} size={34} round />
        </span>
      ))}
      {more > 0 && (
        <span
          className={clsx(
            ring,
            "grid size-8.5 place-items-center bg-surface-4 text-12 font-semibold text-text-1 tabular-nums backdrop-blur-xl",
          )}
        >
          +{more}
        </span>
      )}
      {!who.length && (
        <span className="grid size-8.5 place-items-center rounded-full bg-surface-3 text-text-3">
          <Layers size={16} strokeWidth={1.75} />
        </span>
      )}
    </span>
  );
}

/** The game behind a preset's destination, from the same cached lookup as the Play bar. */
function usePlace(destination: string) {
  const { data } = useQuery({
    queryKey: ["dest", destination],
    queryFn: () => call("destination_resolve", { input: destination }),
    enabled: !!destination,
    staleTime: 30 * 60_000,
    meta: { silent: true },
  });
  if (!destination) return t("pre.ownPlace");
  return data?.name ?? (data?.follow ? `@${data.follow.username}` : t("pre.aPlace"));
}

const countText = (n: number) =>
  n === 0 ? t("pre.count.zero") : n === 1 ? t("pre.count.one") : t("pre.count", { n });

function Row({
  p,
  st,
  who,
  onEdit,
}: {
  p: Preset;
  st: PresetState | undefined;
  who: AccountView[];
  onEdit: () => void;
}) {
  const qc = useQueryClient();
  const place = usePlace(p.destination);
  const busy = useLaunch((l) => !!l.batch && !l.batch.done);
  const [stopping, setStopping] = useState(false);
  const stop = () => {
    setStopping(true);
    call("preset_stop", { id: p.id })
      .catch(reportError)
      .finally(() => {
        setStopping(false);
        void qc.invalidateQueries({ queryKey: ["presets"] });
      });
  };
  const { schedule: s } = p;
  const on = !!st?.on;
  const now = on
    ? st.up >= who.length || !st.up
      ? t("pre.running")
      : t("pre.runningSome", { up: st.up, n: who.length })
    : st?.waiting === "offline" || st?.waiting === "locked"
      ? t(`pre.wait.${st.waiting}`)
      : st?.next
        ? t("pre.next", { when: whenText(st.next) })
        : "";
  return (
    // too narrow for one line: what it does now moves under the name
    <li
      data-hov
      className="relative flex items-center gap-x-4 gap-y-1.5 rounded-control px-3 py-3.5 @max-[38rem]:flex-wrap"
    >
      <Faces who={who} />
      <div className="min-w-0 flex-1">
        <p className="truncate text-14 font-semibold text-text-1">{p.name}</p>
        <p className="truncate text-13 text-text-2">
          {place}
          <span className="text-text-3">
            {" · "}
            {countText(who.length)}
            {p.graphics !== null && ` · ${t("pre.gfx", { n: p.graphics })}`}
          </span>
        </p>
        {s.on && (
          <p className="mt-1 flex flex-wrap items-center gap-x-2.5 text-12 whitespace-nowrap text-text-3 tabular-nums">
            <Week days={s.days} />
            {s.stop
              ? t("pre.span", { from: clock(s.start), to: clock(s.stop) })
              : t("pre.at", { from: clock(s.start) })}
          </p>
        )}
        {st?.miss && !on && (
          <p className="mt-1.5 flex items-start gap-1.5 text-13 text-text-1">
            <TriangleAlert
              size={14}
              strokeWidth={2}
              aria-hidden
              className="mt-0.5 shrink-0 text-warn"
            />
            <span className="first-letter:uppercase">{missText(st.miss)}</span>
          </p>
        )}
      </div>
      <p
        role="status"
        className={clsx(
          "shrink-0 text-right text-13 text-text-2 tabular-nums @max-[38rem]:order-last @max-[38rem]:basis-full @max-[38rem]:pl-24 @max-[38rem]:text-left",
          !now && "@max-[38rem]:hidden",
        )}
      >
        {on && (
          <i aria-hidden className="mr-2 inline-block size-2 rounded-full bg-online align-middle" />
        )}
        <span className={on ? "font-medium text-text-1" : undefined}>{now}</span>
        {on && st.until && (
          <span className="block text-12 text-text-3 @max-[38rem]:ml-1.5 @max-[38rem]:inline">
            {t("pre.until", { t: clock(st.until.slice(11)) })}
          </span>
        )}
      </p>
      <div className="flex shrink-0 items-center gap-1.5">
        <IconButton label={t("pre.edit", { name: p.name })} data-edit={p.id} onClick={onEdit}>
          <Pencil size={15} strokeWidth={1.75} />
        </IconButton>
        {/* some of them are gone again: the same button brings those back */}
        {on && st.up > 0 && st.up < who.length && !busy && !stopping && (
          <IconButton
            label={t("pre.startNamed", { name: p.name })}
            onClick={() => startPreset(p.id)}
          >
            <Play size={15} strokeWidth={1.75} />
          </IconButton>
        )}
        {on ? (
          <Button
            className="w-22"
            disabled={stopping}
            aria-label={t("pre.stopNamed", { name: p.name })}
            onClick={stop}
          >
            {!stopping && <Square size={12} strokeWidth={2} fill="currentColor" aria-hidden />}
            {t(stopping ? "pre.stopping" : "pre.stop")}
          </Button>
        ) : (
          <Button
            className="w-22"
            disabled={busy || !who.length}
            aria-label={t("pre.startNamed", { name: p.name })}
            onClick={() => startPreset(p.id)}
          >
            <Play size={14} strokeWidth={2} fill="currentColor" aria-hidden />
            {t("pre.start")}
          </Button>
        )}
      </div>
    </li>
  );
}

function NoPresets({ onNew, none }: { onNew: () => void; none: boolean }) {
  return (
    <Empty
      under
      icon={<CalendarClock size={30} strokeWidth={1.5} aria-hidden />}
      title={t("pre.empty")}
      body={t(none ? "pre.noAccounts" : "pre.empty.d")}
    >
      <Button variant="primary" onClick={none ? () => useUi.getState().openAdd() : onNew}>
        <Plus size={15} strokeWidth={2} aria-hidden />
        {t(none ? "accounts.add" : "pre.new")}
      </Button>
    </Empty>
  );
}

/** Saved sets of accounts: start and stop them, and see what their clocks will do. */
export function PresetsPage() {
  const { data: presets } = useSettings(presetsOf);
  const { data: status } = usePresetsStatus(true);
  const { data: list, isError, isFetching, refetch } = useAccounts();
  const byId = useMemo(() => new Map(list?.accounts.map((a) => [a.id, a])), [list]);
  const [edit, setEdit] = useState<{ p: Preset; isNew: boolean } | null>(null);
  const add = () => list && setEdit({ p: blank(presets ?? [], new Set(byId.keys())), isNew: true });
  const clocked = presets?.some((p) => p.schedule.on);
  return (
    // the same column as Settings and Devices
    <div className="mx-auto w-full max-w-[48.75rem] px-10 pt-9 pb-16">
      <div className="mb-2.5 flex items-start gap-4">
        <div className="min-w-0 flex-1">
          <h2 className="text-20 font-semibold text-text-1">{t("pre.title")}</h2>
          <p className="mt-0.5 text-13 text-text-2">{t("pre.sub")}</p>
        </div>
        {!!presets?.length && (
          <Button onClick={add}>
            <Plus size={15} strokeWidth={2} aria-hidden />
            {t("pre.new")}
          </Button>
        )}
      </div>
      {isError && !list ? (
        <ErrorLine message={t("accounts.loadErr")} busy={isFetching} retry={() => void refetch()} />
      ) : !presets || !list ? (
        <div role="status" aria-label={t("pre.loading")} className="-mx-3 flex flex-col gap-1">
          {[0, 1].map((i) => (
            <div
              key={i}
              aria-hidden
              className="h-19 animate-pulse rounded-control bg-[var(--skeleton)]"
            />
          ))}
        </div>
      ) : !presets.length ? (
        <NoPresets onNew={add} none={!list.accounts.length} />
      ) : (
        <ul className="@container -mx-3 flex flex-col gap-1" aria-label={t("pre.title")}>
          <Glider hoverOnly />
          {presets.map((p) => (
            <Row
              key={p.id}
              p={p}
              st={status?.presets.find((x) => x.id === p.id)}
              who={p.accounts.flatMap((id) => byId.get(id) ?? [])}
              onEdit={() => setEdit({ p, isNew: false })}
            />
          ))}
        </ul>
      )}
      {clocked && status && (
        <section aria-labelledby="pre-chk" className="mt-8">
          <h3 id="pre-chk" className="mb-1 text-14 font-semibold text-text-1">
            {t("pre.chk.title")}
          </h3>
          <Checks />
        </section>
      )}
      <PresetSheet edit={edit} onClose={() => setEdit(null)} />
    </div>
  );
}
