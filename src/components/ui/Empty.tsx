import clsx from "clsx";
import type { ReactNode } from "react";

/** The small piece of glass that carries the sign of an empty place. */
export const emptyTile =
  "grid shrink-0 place-items-center rounded-panel bg-surface-3 text-text-1 shadow-[inset_0_0_0_1px_var(--hairline-strong),inset_0_1px_0_var(--sheen),var(--shadow-float)]";

/** Nothing here yet: a sign, a title, one sentence and the next step. A whole page centres it;
 * `under` a page's own heading it is a step smaller and its title one level down. */
export function Empty({
  icon,
  title,
  body,
  under,
  children,
}: {
  icon: ReactNode;
  title: string;
  body: string;
  under?: boolean;
  /** what to do about it: one or two buttons */
  children?: ReactNode;
}) {
  const Title = under ? "h3" : "h1";
  return (
    <div className={under ? "flex justify-center py-14" : "grid h-full place-items-center px-8"}>
      <div className="flex max-w-130 flex-col items-center text-center">
        <span className={clsx(emptyTile, under ? "size-16" : "size-18")}>{icon}</span>
        <Title
          className={clsx(
            "font-semibold text-balance text-text-1",
            under ? "mt-5 text-20" : "mt-6 text-28 leading-tight tracking-[-0.02em]",
          )}
        >
          {title}
        </Title>
        <p
          className={clsx(
            "max-w-[44ch] text-14 text-balance text-text-2",
            under ? "mt-1.5" : "mt-2.5",
          )}
        >
          {body}
        </p>
        {children && (
          <div className={clsx("flex flex-wrap justify-center gap-3", under ? "mt-5" : "mt-6")}>
            {children}
          </div>
        )}
      </div>
    </div>
  );
}
