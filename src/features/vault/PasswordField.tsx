import clsx from "clsx";
import { Eye, EyeOff, Lock } from "lucide-react";
import { useId, useState, type ComponentProps } from "react";
import { IconButton } from "@/components/ui/IconButton";
import { t } from "@/lib/i18n";

type Props = Omit<ComponentProps<"input">, "type" | "id"> & {
  label: string;
  error?: string | null;
  hint?: string;
  /** visible label; default is a placeholder plus a screen-reader label */
  showLabel?: boolean;
};

export function PasswordField({ label, error, hint, showLabel, className, ...rest }: Props) {
  const id = useId();
  const [shown, setShown] = useState(false);
  const note = error ?? hint;
  return (
    <div className="flex flex-col gap-1.5">
      <label
        htmlFor={id}
        className={clsx("text-13 font-medium text-text-1", !showLabel && "sr-only")}
      >
        {label}
      </label>
      {/* a short shake acknowledges a rejected password; global reduced-motion CSS clamps it */}
      <div className={clsx("relative", error && "animate-[pw-shake_var(--dur-hero)_ease-out]")}>
        <Lock
          size={15}
          strokeWidth={1.75}
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-[12px] -translate-y-1/2 text-text-2"
        />
        <input
          id={id}
          // a visible label already says it
          placeholder={showLabel ? undefined : label}
          type={shown ? "text" : "password"}
          aria-invalid={!!error}
          aria-describedby={note ? `${id}-note` : undefined}
          className={clsx(
            "h-9 w-full rounded-control bg-field pr-10 pl-9 text-13 text-text-1 placeholder:text-text-3",
            "transition-colors duration-[var(--dur-quick)] disabled:opacity-40",
            // the focus ring keeps the red error border
            error
              ? "shadow-[inset_0_0_0_1px_var(--status-error)] focus:shadow-[inset_0_0_0_1px_var(--status-error),var(--focus-ring)]"
              : "shadow-[inset_0_0_0_1px_var(--hairline-strong)] focus:shadow-[var(--focus-ring)]",
            className,
          )}
          {...rest}
        />
        <IconButton
          label={shown ? t("vault.hide") : t("vault.show")}
          aria-pressed={shown}
          onClick={() => setShown((s) => !s)}
          className="absolute top-0.5 right-0.5 size-8"
        >
          {shown ? <EyeOff size={16} strokeWidth={1.75} /> : <Eye size={16} strokeWidth={1.75} />}
        </IconButton>
      </div>
      {note && (
        <p
          id={`${id}-note`}
          role={error ? "alert" : undefined}
          className={clsx("text-13", error ? "text-error" : "text-text-2")}
        >
          {note}
        </p>
      )}
    </div>
  );
}
