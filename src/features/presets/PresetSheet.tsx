import "@/lib/i18n/presets";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { Check, Plus, Search, X } from "lucide-react";
import { useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { useUi } from "@/app/store";
import { useSettings, useSetSettings } from "@/app/useSettings";
import { toast } from "@/components/Toasts";
import { Button } from "@/components/ui/Button";
import { Glider } from "@/components/ui/Glider";
import { IconButton } from "@/components/ui/IconButton";
import { Sheet } from "@/components/ui/Sheet";
import { Avatar } from "@/features/accounts/Avatar";
import { label, matches } from "@/features/accounts/model";
import { useAccounts } from "@/features/accounts/useAccounts";
import { Chip } from "@/features/playbar/DestChip";
import { PrivatePicks } from "@/features/playbar/PrivatePicks";
import { ServerPick } from "@/features/playbar/ServerPick";
import { lastLaunchSet, namesServer, usePlayBar } from "@/features/playbar/store";
import { inputCls, Toggle } from "@/features/settings/controls";
import { t } from "@/lib/i18n";
import { call, type AccountView, type Preset } from "@/lib/ipc";
import { Checks } from "./Checks";
import { dayName, presetsOf, sumText, WEEK, whyNot } from "./model";

/** A new preset starts from what is picked right now: the selection (or the last launch) and the
 * place in the Play bar. */
export function blank(have: Preset[], live: ReadonlySet<string>): Preset {
  const sel = useUi.getState().sel.ids;
  const { destination, server, mode } = usePlayBar.getState();
  let n = have.length + 1;
  while (have.some((p) => p.name === t("pre.name.n", { n }))) n++;
  return {
    id: crypto.randomUUID(),
    name: t("pre.name.n", { n }),
    accounts: (sel.length ? sel : lastLaunchSet()).filter((id) => live.has(id)),
    ...{ destination: destination.trim(), server, mode },
    graphics: null,
    schedule: { on: false, days: [0, 1, 2, 3, 4, 5, 6], start: "22:00", stop: "08:00" },
  };
}

const headCls = "text-13 font-semibold text-text-1";

/** Which accounts: a list to tick, in the order of the Accounts page. */
function Who({
  all,
  picked,
  onChange,
}: {
  all: AccountView[];
  picked: string[];
  onChange: (ids: string[]) => void;
}) {
  const [q, setQ] = useState("");
  const on = useMemo(() => new Set(picked), [picked]);
  const shown = useMemo(() => all.filter((a) => matches(a, q)), [all, q]);
  const full = shown.length > 0 && shown.every((a) => on.has(a.id));
  // kept in list order, so that is the order they launch in
  const save = (next: Set<string>) => onChange(all.filter((a) => next.has(a.id)).map((a) => a.id));
  const flip = (id: string) => {
    const next = new Set(on);
    if (!next.delete(id)) next.add(id);
    save(next);
  };
  return (
    <section className="flex min-h-0 flex-1 flex-col" aria-labelledby="pre-who">
      <div className="flex items-baseline gap-2">
        <h3 id="pre-who" className={headCls}>
          {t("pre.ed.who")}
        </h3>
        <span className="flex-1 text-12 text-text-3 tabular-nums">
          {t("pre.ed.picked", { n: on.size, all: all.length })}
        </span>
        <Button
          sm
          variant="ghost"
          className="-mr-3"
          onClick={() => {
            const next = new Set(on);
            for (const a of shown)
              if (full) next.delete(a.id);
              else next.add(a.id);
            save(next);
          }}
        >
          {t(full ? "pre.ed.none" : "pre.ed.all")}
        </Button>
      </div>
      {all.length > 8 && (
        <label className="relative mt-1.5 flex items-center">
          <Search
            size={14}
            strokeWidth={1.75}
            aria-hidden
            className="pointer-events-none absolute left-[12px] text-text-3"
          />
          <input
            value={q}
            onChange={(e) => setQ(e.target.value)}
            aria-label={t("pre.ed.search")}
            placeholder={t("pre.ed.search")}
            spellCheck={false}
            className={clsx(inputCls, "w-full pl-8.5 text-13")}
          />
        </label>
      )}
      <ul className="fade-b mt-1.5 -mr-3 -ml-2 min-h-0 flex-1 overflow-y-auto pr-1 pb-6">
        <Glider hoverOnly />
        {shown.map((a) => {
          const is = on.has(a.id);
          return (
            <li key={a.id}>
              <button
                type="button"
                role="checkbox"
                aria-checked={is}
                data-hov
                onClick={() => flip(a.id)}
                className="flex h-11 w-full items-center gap-3 rounded-control px-2 text-left focus-visible:shadow-[inset_0_0_0_2px_var(--accent-text)]"
              >
                <Avatar a={a} size={28} round />
                <span className="min-w-0 flex-1">
                  <span
                    data-pii
                    className={clsx(
                      "block truncate text-13 font-medium",
                      is ? "text-text-1" : "text-text-2",
                    )}
                  >
                    {label(a)}
                  </span>
                </span>
                <span
                  aria-hidden
                  className={clsx(
                    "grid size-4.5 shrink-0 place-items-center rounded-[0.3rem] transition-colors duration-[var(--dur-quick)]",
                    is
                      ? "bg-accent text-accent-ink"
                      : "bg-field shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--text-3)_65%,transparent)]",
                  )}
                >
                  {is && <Check size={12} strokeWidth={3} />}
                </span>
              </button>
            </li>
          );
        })}
        {!shown.length && <li className="px-2 py-3 text-13 text-text-3">{t("pre.ed.noHit")}</li>}
      </ul>
    </section>
  );
}

function Editor({ start, isNew, close }: { start: Preset; isNew: boolean; close: () => void }) {
  const id = useId();
  const [p, setP] = useState(start);
  const patch = (x: Partial<Preset>) => setP((p) => ({ ...p, ...x }));
  const s = p.schedule;
  const when = (x: Partial<Preset["schedule"]>) => patch({ schedule: { ...s, ...x } });
  const { data: list } = useAccounts();
  const { data: all } = useSettings(presetsOf);
  const { data: caps } = useQuery({
    queryKey: ["caps"],
    queryFn: () => call("platform_capabilities"),
  });
  const { data: recents = [] } = useQuery({
    queryKey: ["recents"],
    queryFn: () => call("recents_list"),
    meta: { silent: true },
  });
  const set = useSetSettings();
  const live = new Set(list?.accounts.map((a) => a.id));
  // accounts that are gone from RMI leave with the next save
  const now = { ...p, accounts: p.accounts.filter((a) => live.has(a)) };
  const no = whyNot(now);
  const presets = all ?? [];
  const save = () => {
    if (no) return;
    const next = { ...now, name: now.name.trim() || start.name };
    const keep = presets.some((x) => x.id === next.id);
    set.mutate({
      presets: keep ? presets.map((x) => (x.id === next.id ? next : x)) : [...presets, next],
    });
    close();
  };
  const remove = () => {
    set.mutate({ presets: presets.filter((x) => x.id !== p.id) });
    toast(t("pre.deleted", { name: start.name }), {
      label: t("pre.undo"),
      run: () => set.mutate({ presets }),
    });
    close();
  };
  // a link to one server decides the server itself
  const pickServer = !!p.destination.trim() && !namesServer(p.destination);
  return (
    <form
      className="flex h-full flex-col"
      onSubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      {/* a low window scrolls both halves together, or the account list would have no room left */}
      <div className="fade-b -mx-2 grid min-h-0 flex-1 grid-cols-[minmax(0,2fr)_minmax(0,3fr)] grid-rows-[minmax(20rem,1fr)] gap-8 overflow-y-auto px-2">
        <div className="flex min-h-0 flex-col gap-4">
          <label className="flex flex-col gap-1.5">
            <span className={headCls}>{t("pre.ed.name")}</span>
            <input
              autoFocus
              value={p.name}
              maxLength={40}
              spellCheck={false}
              onFocus={(e) => isNew && e.currentTarget.select()}
              onChange={(e) => patch({ name: e.target.value })}
              className={inputCls}
            />
          </label>
          <Who
            all={list?.accounts ?? []}
            picked={now.accounts}
            onChange={(accounts) => patch({ accounts })}
          />
        </div>

        <div className="fade-b -mx-2 flex min-h-0 flex-col gap-5 overflow-y-auto px-2 pb-6">
          <div className="flex shrink-0 flex-col gap-2">
            <label htmlFor={`${id}-to`} className={headCls}>
              {t("pre.ed.where")}
            </label>
            <input
              id={`${id}-to`}
              data-pii
              list={`${id}-recents`}
              value={p.destination}
              spellCheck={false}
              placeholder={t("playbar.placeholder")}
              aria-describedby={`${id}-pv`}
              onChange={(e) =>
                patch({
                  destination: e.target.value,
                  ...(e.target.value ? {} : { server: "", mode: "any" }),
                })
              }
              className={clsx(inputCls, "text-13")}
            />
            <datalist id={`${id}-recents`}>
              {recents.map((r) => (
                <option key={r.placeId} value={String(r.placeId)} label={r.name} />
              ))}
            </datalist>
            <div className="flex min-h-5 items-center">
              {p.destination.trim() ? (
                <Chip id={`${id}-pv`} input={p.destination} />
              ) : (
                <p id={`${id}-pv`} className="text-12 text-text-3">
                  {t("pre.ed.where.d")}
                </p>
              )}
            </div>
            {!p.destination.trim() && (
              <PrivatePicks value="" onPick={(destination) => patch({ destination })} />
            )}
            {pickServer && (
              <ServerPick
                mode={p.mode}
                job={p.server}
                onMode={(mode) => patch({ mode })}
                onJob={(server) => patch({ server })}
                onEnter={save}
              />
            )}
          </div>

          {/* nothing writes Roblox's graphics level without client helpers (Linux) */}
          {caps?.clientHelpers && (
            <label className="flex shrink-0 flex-col gap-3">
              <span className="flex items-baseline justify-between">
                <span className={headCls}>{t("pre.ed.gfx")}</span>
                <span className="text-13 text-text-2 tabular-nums">
                  {p.graphics === null
                    ? t("pre.ed.gfx.same")
                    : t("pre.ed.gfx.n", { n: p.graphics })}
                </span>
              </span>
              <input
                type="range"
                min={0}
                max={10}
                value={p.graphics ?? 0}
                aria-valuetext={
                  p.graphics === null ? t("pre.ed.gfx.same") : t("pre.ed.gfx.n", { n: p.graphics })
                }
                onChange={(e) => patch({ graphics: Number(e.target.value) || null })}
                className="range w-full"
                style={{ "--fill": `${(p.graphics ?? 0) * 10}%` } as CSSProperties}
              />
            </label>
          )}

          <div className="flex shrink-0 flex-col gap-3 border-t border-hairline pt-4">
            <div className="flex items-center justify-between gap-4">
              <div>
                <p id="pre-clock-l" className={headCls}>
                  {t("pre.ed.clock")}
                </p>
                <p id="pre-clock-d" className="text-13 text-text-2">
                  {t("pre.ed.clock.d")}
                </p>
              </div>
              <Toggle id="pre-clock" checked={s.on} onChange={(on) => when({ on })} />
            </div>
            {s.on && (
              <>
                <div role="group" aria-label={t("pre.ed.days")} className="flex gap-1.5">
                  {WEEK.map((d) => {
                    const on = s.days.includes(d);
                    return (
                      <button
                        key={d}
                        type="button"
                        aria-pressed={on}
                        aria-label={dayName(d, "long")}
                        onClick={() =>
                          when({ days: on ? s.days.filter((x) => x !== d) : [...s.days, d] })
                        }
                        className={clsx(
                          "h-8 flex-1 rounded-control text-12 font-semibold transition-colors duration-[var(--dur-quick)] focus-visible:shadow-[var(--focus-ring)]",
                          on
                            ? "pill text-text-1"
                            : "text-text-3 hover:bg-surface-3 hover:text-text-1",
                        )}
                      >
                        {dayName(d)}
                      </button>
                    );
                  })}
                </div>
                <div className="flex items-end gap-4">
                  <label className="flex flex-col gap-1.5">
                    <span className="text-12 text-text-2">{t("pre.ed.start")}</span>
                    <input
                      type="time"
                      value={s.start}
                      onChange={(e) => when({ start: e.target.value })}
                      className={clsx(inputCls, "tabular-nums")}
                    />
                  </label>
                  {s.stop === null ? (
                    <Button variant="ghost" onClick={() => when({ stop: "08:00" })}>
                      <Plus size={14} strokeWidth={2} aria-hidden />
                      {t("pre.ed.addStop")}
                    </Button>
                  ) : (
                    <div className="flex items-end gap-1">
                      <label className="flex flex-col gap-1.5">
                        <span className="text-12 text-text-2">{t("pre.ed.stop")}</span>
                        <input
                          type="time"
                          value={s.stop}
                          onChange={(e) => when({ stop: e.target.value })}
                          className={clsx(inputCls, "tabular-nums")}
                        />
                      </label>
                      <IconButton label={t("pre.ed.noStop")} onClick={() => when({ stop: null })}>
                        <X size={15} strokeWidth={1.75} />
                      </IconButton>
                    </div>
                  )}
                </div>
                {!whyNot({ ...now, accounts: ["-"] }) && (
                  <p className="text-13 text-text-2">{sumText(s)}</p>
                )}
                <Checks short />
              </>
            )}
          </div>
        </div>
      </div>

      <div className="flex shrink-0 items-center gap-2.5 pt-4">
        {!isNew && (
          <Button variant="danger" onClick={remove}>
            {t("pre.ed.delete")}
          </Button>
        )}
        <p role="status" className="min-w-0 flex-1 text-right text-13 text-text-3">
          {no}
        </p>
        <Button onClick={close}>{t("pre.ed.cancel")}</Button>
        <Button type="submit" variant="primary" className="min-w-24" disabled={!!no}>
          {t("pre.ed.save")}
        </Button>
      </div>
    </form>
  );
}

/** Make or change one preset. Nothing is saved before Save. */
export function PresetSheet({
  edit,
  onClose,
}: {
  edit: { p: Preset; isNew: boolean } | null;
  onClose: () => void;
}) {
  // it fades out after `edit` is cleared: until then it keeps showing the same preset
  const last = useRef(edit);
  useLayoutEffect(() => {
    if (edit) last.current = edit;
  }, [edit]);
  const shown = edit ?? last.current;
  return (
    <Sheet
      centered
      width={800}
      height={600}
      open={!!edit}
      onOpenChange={(o) => !o && onClose()}
      title={t(shown?.isNew ? "pre.ed.new" : "pre.ed.edit")}
    >
      {shown && <Editor key={shown.p.id} start={shown.p} isNew={shown.isNew} close={onClose} />}
    </Sheet>
  );
}
