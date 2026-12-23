import clsx from "clsx";
import type { ReactNode } from "react";

export const card = "rounded-control bg-surface-2 shadow-[inset_0_0_0_1px_var(--hairline)]";
export const tile =
  "inline-grid shrink-0 place-items-center rounded-control bg-surface-3 text-text-1";
export const rowCls =
  "flex items-center gap-3.5 border-t border-[var(--hairline)] px-4 py-3 first:border-t-0";

export function Item({ icon, title, body }: { icon: ReactNode; title: string; body: string }) {
  return (
    <div className={clsx(rowCls, "py-3.5")}>
      <span className={clsx(tile, "size-9.5")}>{icon}</span>
      <div>
        <b className="block text-14 font-semibold text-text-1">{title}</b>
        <span className="block text-13 text-text-3">{body}</span>
      </div>
    </div>
  );
}

// Look A: white primary like the HomeLab wizard, not the app accent.
export const white =
  "!bg-text-1 !text-bg hover:!bg-text-1/90 disabled:!bg-surface-3 disabled:!text-text-1";
