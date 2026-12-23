import clsx from "clsx";
import { useState } from "react";
import { fileSrc, type AccountView, type PresenceState } from "@/lib/ipc";
import type { MsgKey } from "@/lib/i18n";
import { initials } from "./model";

export function Avatar({
  a,
  size = 32,
  round,
  className,
}: {
  a: AccountView;
  size?: number;
  /** circle (list rows, side panel) instead of the rounded square */
  round?: boolean;
  className?: string;
}) {
  const src = fileSrc(a.headshot);
  // the src that failed: a new headshot gets a fresh try
  const [broken, setBroken] = useState<string | null>(null);
  return (
    <span
      data-pii
      data-avatar={a.id}
      aria-hidden
      className={clsx(
        "inline-grid shrink-0 place-items-center overflow-hidden font-semibold text-text-2 shadow-[inset_0_0_0_1px_var(--hairline-strong)] select-none",
        round ? "rounded-full" : "rounded-control",
        className,
      )}
      // px at 100% UI scale, drawn in rem so it scales with the text
      style={{
        // opaque: stacked avatars must not show each other's initials
        background: "linear-gradient(var(--surface-4), var(--surface-4)), var(--glass)",
        width: `${size / 16}rem`,
        height: `${size / 16}rem`,
        fontSize: `${(size * 0.36) / 16}rem`,
      }}
    >
      {src && broken !== src ? (
        <img
          src={src}
          alt=""
          loading="lazy"
          decoding="async"
          draggable={false}
          onError={() => setBroken(src)}
          className="size-full object-cover"
        />
      ) : (
        initials(a)
      )}
    </span>
  );
}

/** presence dot colour, shared by rows and the Inspector */
export const presenceDot: Record<PresenceState, string> = {
  online: "bg-online",
  in_game: "bg-ingame",
  in_studio: "bg-studio",
  offline: "bg-text-3",
};
export const presenceKey: Record<PresenceState, MsgKey> = {
  online: "presence.online",
  in_game: "presence.inGame",
  in_studio: "presence.inStudio",
  offline: "presence.offline",
};
