import "@/lib/i18n/tour";
import "@/lib/i18n/presets";
import clsx from "clsx";
import { CalendarClock, MousePointerClick, TriangleAlert } from "lucide-react";
import type { ReactNode } from "react";
import { Mark } from "@/components/Mark";
import { Button } from "@/components/ui/Button";
import { Glider } from "@/components/ui/Glider";
import { AlertSetup } from "@/features/settings/AlertSection";
import { Toggle } from "@/features/settings/controls";
import { t } from "@/lib/i18n";
import type { Capabilities, Settings } from "@/lib/ipc";
import { AfkLine, PresetArt, QuietArt, UseArt, type Afk } from "./Art";
import { answer, USES } from "./steps";
import { card, Item, rowCls } from "./parts";

type Save = (patch: unknown) => void;

/** One of several answers: a native radio, so the arrow keys work. */
function Choice({
  name,
  on,
  art,
  title,
  body,
  onPick,
  children,
}: {
  name: string;
  on: boolean;
  art?: ReactNode;
  title: string;
  body: string;
  onPick: () => void;
  children?: ReactNode;
}) {
  return (
    <label
      data-hov
      data-picked={on || undefined}
      className="flex cursor-pointer items-center gap-4 rounded-control px-3.5 py-3 has-[:focus-visible]:shadow-[var(--focus-ring)]"
    >
      {art}
      <span className="min-w-0 flex-1">
        <b className="block text-14 font-semibold text-text-1">{title}</b>
        {children}
        <span className="block text-13 text-pretty text-text-3">{body}</span>
      </span>
      <input
        type="radio"
        name={name}
        aria-label={title}
        checked={on}
        onChange={onPick}
        className="size-4 [--accent-ink:var(--bg)] [--accent:var(--text-1)] focus-visible:shadow-none"
      />
    </label>
  );
}

const choices = "-mx-3.5 flex flex-col gap-1";

export function UseStep({
  s,
  was,
  caps,
  set,
}: {
  s: Settings;
  was: Settings;
  caps: Capabilities;
  set: Save;
}) {
  return (
    <fieldset className={choices}>
      <legend className="sr-only">{t("tour.use.title")}</legend>
      <Glider className="pill-soft" />
      {USES.map((u) => (
        <Choice
          key={u}
          name="use"
          on={s.onboarding.use === u}
          art={<UseArt use={u} />}
          title={t(`tour.use.${u}`)}
          body={t(`tour.use.${u}D`)}
          onPick={() => set(answer(u, was, caps))}
        />
      ))}
    </fieldset>
  );
}

export function QuietStep({ s, set }: { s: Settings; set: Save }) {
  const on = !!s.quiet?.enabled;
  return (
    <>
      <QuietArt on={on} />
      <div className={clsx(card, rowCls)}>
        <div className="flex-1">
          <b id="tour-quiet-l" className="block text-14 font-semibold text-text-1">
            {t("tour.quiet.on")}
          </b>
          <span id="tour-quiet-d" className="block text-13 text-text-3">
            {t("tour.quiet.onD")}
          </span>
        </div>
        <Toggle id="tour-quiet" checked={on} onChange={(enabled) => set({ quiet: { enabled } })} />
      </div>
      <p className="text-center text-13 text-text-3">{t("tour.quiet.note")}</p>
    </>
  );
}

export function AfkStep({ s, caps, set }: { s: Settings; caps: Capabilities; set: Save }) {
  const now: Afk = s.antiAfk.rejoin ? "rejoin" : s.antiAfk.enabled ? "click" : "off";
  const ways: Afk[] = [
    "off",
    ...(caps.clientHelpers ? (["click"] as const) : []),
    ...(caps.watcher ? (["rejoin"] as const) : []),
  ];
  return (
    <fieldset className={choices}>
      <legend className="sr-only">{t("tour.afk.legend")}</legend>
      <Glider className="pill-soft" />
      {ways.map((how) => (
        <Choice
          key={how}
          name="afk"
          on={now === how}
          title={t(`tour.afk.${how}`)}
          body={t(`tour.afk.${how}D`)}
          onPick={() => set({ antiAfk: { enabled: how === "click", rejoin: how === "rejoin" } })}
        >
          <AfkLine how={how} />
        </Choice>
      ))}
    </fieldset>
  );
}

export function PresetsStep({ mac }: { mac: boolean }) {
  return (
    <div className={card}>
      <PresetArt />
      <Item
        icon={<MousePointerClick size={18} strokeWidth={1.75} aria-hidden />}
        title={t("tour.presets.click")}
        body={t(mac ? "tour.presets.clickD.mac" : "tour.presets.clickD")}
      />
      <Item
        icon={<CalendarClock size={18} strokeWidth={1.75} aria-hidden />}
        title={t("tour.presets.clock")}
        body={t("tour.presets.clockD")}
      />
      <Item
        icon={<TriangleAlert size={18} strokeWidth={1.75} aria-hidden />}
        title={t("tour.presets.needs")}
        body={t("tour.presets.needsD")}
      />
    </div>
  );
}

export function AlertStep({ s, set }: { s: Settings; set: Save }) {
  return (
    <>
      <div aria-hidden className="flex flex-col gap-2">
        {(["tour.alert.demo1", "tour.alert.demo2"] as const).map((k, i) => (
          <div
            key={k}
            className={clsx(
              "mx-auto flex w-[min(21rem,100%)] items-center gap-3 rounded-panel bg-surface-3 px-3.5 py-2.5 shadow-[inset_0_0_0_1px_var(--hairline),inset_0_1px_0_var(--sheen)]",
              !!i && "-mt-3.5 scale-95 opacity-50",
            )}
          >
            <Mark size={22} className="shrink-0 text-text-1" />
            <span className="min-w-0 flex-1 text-12 text-text-2">
              <b className="block text-13 font-semibold text-text-1">RMI</b>
              {t(k)}
            </span>
            <span className="self-start text-12 text-text-3">{t("tour.alert.now")}</span>
          </div>
        ))}
      </div>
      {!s.watcher.enabled && (
        <div className="flex items-center gap-3 text-13 text-text-1">
          <TriangleAlert size={15} strokeWidth={1.75} aria-hidden className="text-warn" />
          <span className="flex-1">{t("tour.alert.watch")}</span>
          <Button sm onClick={() => set({ watcher: { enabled: true } })}>
            {t("tour.alert.watchOn")}
          </Button>
        </div>
      )}
      <AlertSetup tour />
    </>
  );
}
