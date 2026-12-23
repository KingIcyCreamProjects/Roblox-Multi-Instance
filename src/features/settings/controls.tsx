import "@/lib/i18n/settings";
import * as Switch from "@radix-ui/react-switch";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { TriangleAlert } from "lucide-react";
import { useEffect, useId, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { Button } from "@/components/ui/Button";
import { call } from "@/lib/ipc";
import { t, type MsgKey } from "@/lib/i18n";
import type { Item } from "./catalog";

export const inputCls =
  "h-[var(--control-h)] rounded-control bg-field px-3 text-14 text-text-1 shadow-[inset_0_0_0_1px_var(--hairline-strong)] placeholder:text-text-3 " +
  "transition-shadow duration-[var(--dur-quick)] focus-visible:shadow-[var(--focus-ring)] disabled:pointer-events-none disabled:opacity-40";

/** One control column on every page: slider + number, select and text field share this width. */
const colCls = "w-67 max-w-full";

/** Sub-heading inside a section; one margin/size everywhere. */
export function SubHeading({ children }: { children: ReactNode }) {
  return <h3 className="mt-6 mb-1 text-14 font-semibold text-text-1">{children}</h3>;
}

/** One padding for every list row (`data-hov`, in a list with a `Glider`) inside a section. */
export const listRowCls = "rounded-control px-3 py-2.5";

/** The hairline under a settings row: on the wrapper, so none is left hanging under the last. */
export const lineCls = "border-b border-hairline last:border-b-0";

/** Label + short description on the left, control on the right (under it when the column is narrow). */
export function Row({
  id,
  label,
  desc,
  note,
  warn,
  err,
  inline,
  children,
}: {
  id: string;
  label: ReactNode;
  desc?: ReactNode;
  /** why the control is disabled, shown under the description */
  note?: string | null;
  /** what can go wrong with it on */
  warn?: string | null;
  err?: string | null;
  /** a switch: small enough to stay beside its label at every width */
  inline?: boolean;
  children: ReactNode;
}) {
  return (
    <div
      className={clsx(
        "flex gap-x-6 gap-y-2.5 py-3.5",
        inline
          ? "items-center justify-between"
          : "flex-col @min-[32rem]:flex-row @min-[32rem]:items-center @min-[32rem]:justify-between",
      )}
    >
      <div className="flex min-w-0 flex-col gap-0.5 text-13 text-pretty">
        <p id={`${id}-l`} className="text-14 font-medium text-text-1">
          {label}
        </p>
        {desc && (
          <p id={`${id}-d`} className="text-text-2">
            {desc}
          </p>
        )}
        {/* controls also point aria-describedby at `-n`, so the disabled reason is read out */}
        {note && (
          <p id={`${id}-n`} className="text-text-3">
            {note}
          </p>
        )}
        {warn && (
          <p role="note" className="mt-0.5 flex items-start gap-1.5 text-text-1">
            <TriangleAlert
              size={14}
              strokeWidth={2}
              className="mt-0.5 shrink-0 text-warn"
              aria-hidden
            />
            <span>{warn}</span>
          </p>
        )}
        {err && (
          <p role="alert" className="text-error">
            {err}
          </p>
        )}
      </div>
      <div className="flex min-w-0 shrink-0 flex-wrap items-center gap-3">{children}</div>
    </div>
  );
}

/** The inline "are you sure" line. Cancel takes the focus; when the line goes away the focus
 *  returns to the button that opened it (`back`: its id) instead of falling to the page. */
export function Confirm({
  ask,
  yes,
  busy,
  back,
  onYes,
  onNo,
}: {
  ask: string;
  yes: string;
  busy?: boolean;
  back: string;
  onYes: () => void;
  onNo: () => void;
}) {
  useEffect(
    () => () => {
      requestAnimationFrame(() => {
        // a dialog takes a lost focus itself
        if (document.activeElement?.matches("body, [role=dialog]"))
          document.getElementById(back)?.focus();
      });
    },
    [back],
  );
  return (
    <div
      role="group"
      aria-label={yes}
      className="flex min-w-0 flex-1 flex-wrap items-center justify-end gap-2"
    >
      <span role="status" className="mr-auto min-w-0 text-13 text-text-1">
        {ask}
      </span>
      {/* Cancel last: it lands where the opener was, so a double click never says yes */}
      <Button sm variant="danger" disabled={busy} onClick={onYes}>
        {yes}
      </Button>
      <Button autoFocus sm variant="ghost" disabled={busy} onClick={onNo}>
        {t("set.cancel")}
      </Button>
    </div>
  );
}

export function Toggle({
  id,
  checked,
  disabled,
  onChange,
  label,
  describedBy,
}: {
  id: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (v: boolean) => void;
  /** outside a Row: its own name, and what describes it */
  label?: string;
  describedBy?: string;
}) {
  return (
    <Switch.Root
      checked={checked}
      disabled={disabled}
      onCheckedChange={onChange}
      aria-label={label}
      aria-labelledby={label ? undefined : `${id}-l`}
      aria-describedby={describedBy ?? `${id}-d ${id}-n`}
      className={clsx(
        "h-5 w-9 shrink-0 rounded-full bg-[color-mix(in_oklab,var(--text-1)_35%,transparent)] p-0.5 transition-colors duration-[var(--dur-quick)]",
        "hover:bg-[color-mix(in_oklab,var(--text-1)_45%,transparent)] data-[state=checked]:bg-accent data-[state=checked]:hover:bg-accent-hover",
        "disabled:pointer-events-none disabled:opacity-40",
      )}
    >
      <Switch.Thumb className="block size-4 rounded-full bg-[var(--on-image)] shadow-[0_1px_2px_oklch(0_0_0/0.3)] transition-transform duration-[var(--dur-quick)] data-[state=checked]:translate-x-4 data-[state=checked]:bg-accent-ink" />
    </Switch.Root>
  );
}

function NumberCtl({
  id,
  item,
  value,
  disabled,
  onCommit,
}: {
  id: string;
  item: Item;
  value: number;
  disabled: boolean;
  onCommit: (stored: number) => void;
}) {
  const scale = item.scale ?? 1;
  const step = item.step ?? 1;
  const min = item.min! / scale;
  const max = item.max! / scale;
  const shown = value / scale;
  const [txt, setTxt] = useState(String(shown));
  // the value this field just drafted while typing: its echo must not rewrite the text ("1.50")
  const typed = useRef<number | null>(null);
  useEffect(() => {
    if (value !== typed.current) setTxt(String(shown));
    typed.current = null;
  }, [value, shown]);

  // edits go to the draft (no IPC), so every change records at once; Save/Discard own the rest
  const commit = (raw: number) => {
    if (Number.isNaN(raw)) return setTxt(String(shown));
    const c = Math.min(max, Math.max(min, Math.round(raw / step) * step));
    setTxt(String(c));
    const stored = Math.round(c * scale);
    if (stored !== value) onCommit(stored);
  };
  const common = {
    "aria-labelledby": `${id}-l`,
    "aria-describedby": `${id}-u ${id}-d ${id}-n`,
    disabled,
    min,
    max,
    step,
  };
  // a typed 0 is a value, not empty; the range only renders when max - min > 2 (no divide by 0)
  const cur = txt.trim() !== "" && Number.isFinite(Number(txt)) ? Number(txt) : shown;
  const fill = Math.min(100, Math.max(0, ((cur - min) / (max - min)) * 100));
  return (
    <div className={clsx("flex items-center justify-end gap-3", item.kind === "num" && colCls)}>
      {item.kind === "num" && max - min > 2 && (
        <input
          type="range"
          {...common}
          value={cur}
          onChange={(e) => commit(Number(e.target.value))}
          className="range min-w-0 flex-1 disabled:opacity-40"
          style={
            {
              "--fill": `${fill}%`,
            } as CSSProperties
          }
        />
      )}
      {/* the box is the field, so the unit sits inside it next to the number */}
      <label
        className={clsx(
          "flex h-[var(--control-h)] w-24 shrink-0 cursor-text items-center gap-1 rounded-control bg-field px-3 shadow-[inset_0_0_0_1px_var(--hairline-strong)]",
          "transition-shadow duration-[var(--dur-quick)] has-[:focus-visible]:shadow-[var(--focus-ring)]",
          disabled && "pointer-events-none opacity-40",
        )}
      >
        <input
          type="number"
          inputMode="decimal"
          {...common}
          value={txt}
          onChange={(e) => {
            const v = e.target.value;
            setTxt(v);
            // in range: drafted now (Save can follow without a blur); out of range waits for blur's clamp
            const n = Number(v);
            if (!v.trim() || !Number.isFinite(n) || n < min || n > max) return;
            const stored = Math.round(n * scale);
            if (stored === value) return;
            typed.current = stored;
            onCommit(stored);
          }}
          onBlur={() => commit(parseFloat(txt))}
          // the wheel scrolls the page: over a focused number field it would change the value
          onWheel={(e) => e.currentTarget.blur()}
          onKeyDown={(e) => e.key === "Enter" && commit(parseFloat(txt))}
          // no spinner arrows: the slider and the arrow keys do that job
          className="w-0 min-w-0 flex-1 [appearance:textfield] bg-transparent text-right text-14 text-text-1 tabular-nums focus-visible:shadow-none [&::-webkit-inner-spin-button]:appearance-none"
        />
        {item.unit && (
          <span id={`${id}-u`} className="text-13 text-text-3">
            {t(`unit.${item.unit}`)}
          </span>
        )}
      </label>
    </div>
  );
}

function TextCtl({
  id,
  item,
  value,
  disabled,
  after,
  onCommit,
}: {
  id: string;
  item: Item;
  value: string | null;
  disabled: boolean;
  after?: ReactNode;
  onCommit: (v: string | null) => void;
}) {
  const [txt, setTxt] = useState(value ?? "");
  useEffect(() => setTxt(value ?? ""), [value]);
  // every keystroke goes to the draft, so Save right after typing keeps it
  const commit = (v: string) => {
    const next = item.nullable && v.trim() === "" ? null : v;
    if (next !== value) onCommit(next);
  };
  return (
    <div className={clsx("flex items-center gap-1", colCls)}>
      <input
        type="text"
        aria-labelledby={`${id}-l`}
        aria-describedby={`${id}-d ${id}-n`}
        disabled={disabled}
        value={txt}
        data-pii={item.pii || undefined}
        placeholder={item.placeholder && t(item.placeholder)}
        spellCheck={false}
        maxLength={item.max}
        onChange={(e) => {
          setTxt(e.target.value);
          if (!item.onBlur) commit(e.target.value);
        }}
        onBlur={() => item.onBlur && commit(txt)}
        onKeyDown={(e) => item.onBlur && e.key === "Enter" && e.currentTarget.blur()}
        className={clsx(inputCls, "min-w-0 flex-1 font-mono text-13 placeholder:font-sans")}
      />
      {after}
    </div>
  );
}

/** Graphics card picker: "" = Windows decides. A saved card that is gone stays shown as such. */
function GpuCtl({
  id,
  value,
  disabled,
  onCommit,
}: {
  id: string;
  value: string;
  disabled: boolean;
  onCommit: (v: string) => void;
}) {
  const { data: gpus } = useQuery({ queryKey: ["gpus"], queryFn: () => call("gpu_list") });
  const known = !value || !!gpus?.some((g) => g.id === value);
  return (
    <select
      aria-labelledby={`${id}-l`}
      aria-describedby={`${id}-d ${id}-n`}
      disabled={disabled}
      value={value}
      onChange={(e) => onCommit(e.target.value)}
      className={clsx(inputCls, colCls)}
    >
      <option value="">{t("opt.gpuAuto")}</option>
      {gpus?.map((g) => (
        <option key={g.id} value={g.id}>
          {g.name}
        </option>
      ))}
      {!known && <option value={value}>{gpus ? t("opt.gpuGone") : value}</option>}
    </select>
  );
}

/** One catalog entry bound to its value. `reason` set = disabled with that explanation. */
export function Setting({
  item,
  value,
  reason,
  err,
  after,
  onChange,
}: {
  item: Item;
  value: unknown;
  reason: string | null;
  /** why this value cannot be saved */
  err?: string | null;
  /** a button beside a text field (Choose file) */
  after?: ReactNode;
  onChange: (v: unknown) => void;
}) {
  const id = useId();
  const key = (suffix = "") => `set.${item.path}${suffix}` as MsgKey;
  const disabled = !!reason;
  let ctl: ReactNode;
  if (item.kind === "bool")
    ctl = <Toggle id={id} checked={!!value} disabled={disabled} onChange={onChange} />;
  else if (item.kind === "enum")
    ctl = (
      <select
        aria-labelledby={`${id}-l`}
        aria-describedby={`${id}-d ${id}-n`}
        disabled={disabled}
        value={String(value)}
        onChange={(e) => onChange(e.target.value)}
        className={clsx(inputCls, colCls)}
      >
        {item.options!.map((o) => (
          <option key={o} value={o}>
            {t(`opt.${o}` as MsgKey)}
          </option>
        ))}
      </select>
    );
  else if (item.kind === "gpu")
    ctl = (
      <GpuCtl
        id={id}
        value={typeof value === "string" ? value : ""}
        disabled={disabled}
        onCommit={onChange}
      />
    );
  else if (item.kind === "text")
    ctl = (
      <TextCtl
        id={id}
        item={item}
        value={(value as string | null) ?? null}
        disabled={disabled}
        after={after}
        onCommit={onChange}
      />
    );
  else
    ctl = (
      <NumberCtl
        id={id}
        item={item}
        value={typeof value === "number" ? value : item.min!}
        disabled={disabled}
        onCommit={onChange}
      />
    );
  return (
    <Row
      id={id}
      label={t(key())}
      desc={t(key(".d"))}
      note={reason}
      warn={item.warn && t(item.warn)}
      err={err}
      inline={item.kind === "bool"}
    >
      {ctl}
    </Row>
  );
}
