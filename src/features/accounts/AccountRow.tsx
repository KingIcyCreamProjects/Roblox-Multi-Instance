import * as Tooltip from "@radix-ui/react-tooltip";
import type { DraggableSyntheticListeners } from "@dnd-kit/core";
import { useSortable } from "@dnd-kit/sortable";
import clsx from "clsx";
import { Folder, FolderOpen, GripVertical, Pin } from "lucide-react";
import { memo, useRef, useState, type CSSProperties, type MouseEvent } from "react";
import { Button } from "@/components/ui/Button";
import { runHere, useElsewhere, useMoving } from "@/features/devices/elsewhere";
import { fileSrc, type AccountView, type LaunchTarget, type PresenceState } from "@/lib/ipc";
import { t, type MsgKey } from "@/lib/i18n";
import { SORT } from "@/lib/sort";
import { DestLabel } from "./DestLabel";
import { ago, initials, label } from "./model";
import { GroupMenu, MoreMenu, RowMenu } from "./AccountMenu";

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
        "inline-grid shrink-0 place-items-center overflow-hidden bg-surface-4 font-semibold text-text-2 shadow-[inset_0_0_0_1px_var(--hairline-strong)] select-none",
        round ? "rounded-full" : "rounded-control",
        className,
      )}
      // px at 100% UI scale, drawn in rem so it scales with the text
      style={{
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

export function SessionBadge({ a }: { a: AccountView }) {
  if (a.session !== "expired" && a.session !== "pending") return null;
  return (
    <span
      className={clsx(
        "shrink-0 rounded-chip border px-1.5 py-px text-12 font-medium whitespace-nowrap",
        a.session === "expired" ? "border-warn/40 text-warn" : "border-hairline-strong text-text-2",
      )}
    >
      {a.session === "expired" ? t("session.expired") : t("session.pending")}
    </span>
  );
}

/** Group header height at 100% UI scale (3.25rem): 40px row plus the gap above it. */
export const HEAD_H = 52;

/** Sortable wrapper styles. The virtual offset is `top`, not a transform: dnd-kit measures rows
 * with their own transform ignored, so an offset inside it puts every row at the top of the list. */
function place(
  start: number,
  s: { transform: { y: number } | null; transition?: string },
): CSSProperties {
  return {
    top: start,
    transform: s.transform ? `translate3d(0, ${s.transform.y}px, 0)` : undefined,
    transition: s.transition,
  };
}

const ROW_BOX = "relative mx-2 flex h-full items-center gap-3 rounded-control pr-2 pl-[1.875rem]";

/** A row's tag tick, identity and status cells: the list row and its drag ghost draw the same. */
function RowCells({
  a,
  dest,
  device,
}: {
  a: AccountView;
  dest: LaunchTarget | null | undefined;
  /** paired computer it runs on: presence still says "In game", so say where too */
  device?: string;
}) {
  const state = a.presence?.state ?? "offline";
  const game = state === "in_game" ? a.presence?.gameName : null;
  return (
    <>
      {a.color && (
        <span
          aria-hidden
          className="absolute top-3 bottom-3 left-1.5 w-[3px] rounded-full"
          style={{ background: `var(--tag-${a.color})` }}
        />
      )}
      {/* the name keeps room first: presence text and destination give way when narrow */}
      <span role="gridcell" className="flex min-w-[6rem] flex-1 items-center gap-3">
        <span className="relative shrink-0">
          <Avatar a={a} size={28} round />
          <span
            aria-hidden
            className={clsx(
              "absolute -right-px -bottom-px size-2 rounded-full shadow-[0_0_0_2px_var(--glass)]",
              presenceDot[state],
            )}
          />
        </span>
        <span className="flex min-w-0 flex-1 items-baseline gap-3">
          <span data-pii className="truncate text-14 font-semibold text-text-1">
            {label(a)}
          </span>
          {a.pinned && (
            <Pin
              size={12}
              strokeWidth={2}
              className="shrink-0 self-center text-text-3"
              aria-label={t("accounts.pinned")}
            />
          )}
          <span className="shrink-0 text-12 text-text-3 @max-[26rem]:sr-only">
            {t(presenceKey[state])}
          </span>
          {game && <span className="sr-only">, {game}</span>}
          {device && (
            // a long computer name gives way to the account name, not the other way round
            <span className="max-w-[40%] min-w-0 truncate text-12 text-text-3 @max-[26rem]:sr-only">
              {t("elsewhere.on", { device })}
            </span>
          )}
        </span>
      </span>
      <span role="gridcell" className="flex max-w-[40%] min-w-0 shrink-[3] items-center gap-2">
        {a.friendPaused && (
          <span className="shrink-0 rounded-chip border border-warn/40 px-1.5 py-px text-12 font-medium whitespace-nowrap text-warn">
            {t("friend.paused")}
          </span>
        )}
        <SessionBadge a={a} />
        {dest && (
          <span className="min-w-0 truncate text-12 text-text-3 @max-[30rem]:hidden">
            <DestLabel d={dest} />
          </span>
        )}
      </span>
    </>
  );
}

/** The row in the air (DragOverlay): the same cells, no menus or handlers. */
export function RowGhost({ a, dest }: { a: AccountView; dest: LaunchTarget | null | undefined }) {
  const where = useElsewhere().get(a.userId ?? NaN);
  return (
    // the plain outer box is what dnd-kit measures for the drop; the lift scale is on the inner one
    <div className="h-full">
      <div className={clsx(ROW_BOX, "drag-ghost")}>
        <RowCells a={a} dest={dest} device={where?.device} />
        <span className="flex shrink-0 items-center pr-7 text-text-1">
          <span className="inline-grid h-7 w-5 place-items-center">
            <GripVertical size={14} strokeWidth={1.75} />
          </span>
        </span>
      </div>
    </div>
  );
}

/** A group header in the air: its name and count. */
export function GroupGhost({ name, count }: { name: string; count: number }) {
  return (
    <div className="flex h-full items-end px-2">
      <div className="drag-ghost flex h-10 flex-1 items-center gap-1 rounded-control px-2">
        <span className="inline-grid size-8 shrink-0 place-items-center text-text-2">
          <Folder size={16} strokeWidth={1.75} aria-hidden />
        </span>
        <span className="flex min-w-0 flex-1 items-center gap-2.5 px-1">
          <span data-pii className="truncate text-14 font-semibold text-text-1">
            {name}
          </span>
          <span className="shrink-0 text-12 font-medium text-text-3 tnum">{count}</span>
        </span>
        <span className="flex shrink-0 items-center pr-7 text-text-1">
          <span className="inline-grid h-7 w-5 place-items-center">
            <GripVertical size={14} strokeWidth={1.75} />
          </span>
        </span>
      </div>
    </div>
  );
}

/** The sortable shell. dnd-kit re-renders it on every drag step, so the row itself is a memoised
 * child (`Row`): scrolling and dragging only re-render a row when its own props change. */
export const AccountRow = memo(function AccountRow({
  start,
  ...row
}: RowProps & { start: number }) {
  const s = useSortable({ id: row.a.id, disabled: row.dragDisabled, transition: SORT });
  return (
    <div
      ref={s.setNodeRef}
      className={clsx("absolute inset-x-0", s.isDragging && "drag-slot")}
      style={{ ...place(start, s), height: "var(--row-h)" }}
    >
      <Row {...row} gripRef={s.setActivatorNodeRef} grip={s.listeners} />
    </div>
  );
});

type RowProps = {
  a: AccountView;
  /** 0-based position in the flat list (aria-rowindex is 1-based) */
  index: number;
  selected: boolean;
  /** keyboard cursor: aria-activedescendant target, and the row whose "…" is tabbable */
  active: boolean;
  /** paired computer running this account, lifted out of per-row query subscriptions */
  whereDevice?: string;
  /** short saved-destination label: its own, else its group's */
  dest: LaunchTarget | null | undefined;
  /** its group header is the selection: the header carries the highlight, not the rows */
  calm: boolean;
  dragDisabled: boolean;
  onPick: (e: MouseEvent, id: string, force?: "replace") => void;
  onOpen: (id: string) => void;
};

const Row = memo(function Row({
  a,
  index,
  selected,
  active,
  whereDevice,
  dest,
  calm,
  dragDisabled,
  onPick,
  onOpen,
  gripRef,
  grip,
}: RowProps & {
  gripRef: (el: HTMLElement | null) => void;
  grip: DraggableSyntheticListeners;
}) {
  // a row menu is open: no "Last played" tooltip on top of it
  const [menu, setMenu] = useState(false);
  // always controlled: switching `open` between undefined and false makes Radix warn
  const [tip, setTip] = useState(false);
  const moving = useMoving((m) => m.ids.includes(a.id));
  return (
    <Tooltip.Root delayDuration={700} open={!menu && tip} onOpenChange={setTip}>
      <RowMenu a={a} selected={selected} onOpenChange={setMenu}>
        <Tooltip.Trigger asChild>
          <div
            id={`row-${a.id}`}
            role="row"
            aria-rowindex={index + 1}
            aria-selected={selected}
            onMouseDown={(e) => e.button === 0 && e.preventDefault()}
            onClick={(e) => onPick(e, a.id)}
            onDoubleClick={() => onOpen(a.id)}
            // replace: macOS Ctrl+click is a right-click and must not toggle into the selection
            onContextMenu={(e) => !selected && onPick(e, a.id, "replace")}
            className={clsx(
              ROW_BOX,
              "group/row transition-colors duration-[var(--dur-quick)]",
              selected && !calm
                ? "bg-surface-3 shadow-[inset_0_0_0_1px_var(--hairline-strong)]"
                : "hover:bg-surface-2",
              active && "row-active",
            )}
          >
            <RowCells a={a} dest={dest} device={whereDevice} />
            <span role="gridcell" className="flex shrink-0 items-center">
              {whereDevice && (
                <Button
                  sm
                  variant="primary"
                  className="mr-1"
                  tabIndex={active ? 0 : -1}
                  disabled={moving}
                  onClick={(e) => {
                    e.stopPropagation();
                    void runHere([a]);
                  }}
                  onDoubleClick={(e) => e.stopPropagation()}
                >
                  {t(moving ? "elsewhere.moving" : "elsewhere.runHere")}
                </Button>
              )}
              <button
                type="button"
                ref={gripRef}
                {...grip}
                tabIndex={-1}
                aria-hidden
                disabled={dragDisabled}
                onClick={(e) => e.stopPropagation()}
                className="inline-grid h-7 w-5 cursor-grab touch-none place-items-center text-text-3 opacity-0 transition-colors duration-[var(--dur-quick)] group-hover/row:opacity-100 hover:text-text-1 disabled:hidden"
              >
                <GripVertical size={14} strokeWidth={1.75} />
              </button>
              <MoreMenu a={a} selected={selected} tabbable={active} onOpenChange={setMenu} />
            </span>
          </div>
        </Tooltip.Trigger>
      </RowMenu>
      <Tooltip.Portal>
        <Tooltip.Content
          side="top"
          align="end"
          sideOffset={-6}
          className="glass z-50 rounded-chip px-2 py-1 text-12 text-text-1 tnum"
        >
          {a.lastLaunchedAt
            ? t("accounts.lastPlayed", { when: ago(a.lastLaunchedAt) })
            : t("accounts.neverPlayed")}
        </Tooltip.Content>
      </Tooltip.Portal>
    </Tooltip.Root>
  );
});

/** Group header row: click selects the whole group (its destination lives in the side panel);
 * the folder toggles collapse. */
export const GroupHeader = memo(function GroupHeader({
  name,
  ids,
  index,
  count,
  total,
  collapsed,
  start,
  selected,
  dragDisabled,
  onToggle,
  onSelect,
  onMove,
  onNewGroup,
  onPlay,
  onRename,
}: {
  name: string;
  ids: string[];
  index: number;
  count: number;
  total: number;
  collapsed: boolean;
  start: number;
  selected: boolean;
  dragDisabled: boolean;
  onToggle: (name: string, collapsed: boolean, ids: string[]) => void;
  onSelect: (
    name: string,
    ids: string[],
    collapsed: boolean,
    e: { ctrlKey: boolean; metaKey: boolean },
  ) => void;
  onMove: (name: string, delta: number) => void;
  onNewGroup: () => void;
  onPlay: (ids: string[]) => void;
  onRename: (name: string, to: string) => void;
}) {
  const s = useSortable({ id: `group:${name}`, disabled: dragDisabled, transition: SORT });
  const Icon = collapsed ? Folder : FolderOpen;
  const [renaming, setRenaming] = useState(false);
  // Enter/Esc then the unmount blur: only the first one counts
  const settled = useRef(false);
  const done = (v: string | null) => {
    if (settled.current) return;
    settled.current = true;
    setRenaming(false);
    const to = v?.trim();
    if (to && to !== name) onRename(name, to);
  };
  return (
    <div
      ref={s.setNodeRef}
      role="row"
      aria-rowindex={index + 1}
      className={clsx(
        // the slot covers the 40px bar, not the gap above it
        "group/head absolute inset-x-0 flex items-end px-2 [--slot-inset:0.75rem_0.5rem_0]",
        s.isDragging && "drag-slot",
      )}
      style={{ ...place(start, s), height: `${HEAD_H / 16}rem` }}
    >
      <div
        role="gridcell"
        className={clsx(
          "flex h-10 flex-1 items-center gap-1 rounded-control pr-2 pl-2 transition-colors duration-[var(--dur-quick)]",
          selected
            ? "bg-surface-3 shadow-[inset_0_0_0_1px_var(--hairline-strong)]"
            : "hover:bg-surface-2",
        )}
      >
        <button
          type="button"
          aria-expanded={!collapsed}
          aria-label={t(collapsed ? "accounts.expandGroup" : "accounts.collapseGroup", { name })}
          onClick={() => onToggle(name, collapsed, ids)}
          onKeyDown={(e) => {
            if (e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
              e.preventDefault();
              onMove(name, e.key === "ArrowUp" ? -1 : 1);
            }
          }}
          className="inline-grid size-8 shrink-0 place-items-center rounded-control text-text-2 hover:bg-surface-3 hover:text-text-1"
        >
          <Icon size={16} strokeWidth={1.75} aria-hidden />
        </button>
        {renaming ? (
          <input
            autoFocus
            data-pii
            maxLength={50}
            defaultValue={name}
            aria-label={t("group.renameLabel", { name })}
            onFocus={(e) => e.currentTarget.select()}
            onBlur={(e) => done(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") done(e.currentTarget.value);
              if (e.key === "Escape") {
                e.stopPropagation();
                done(null);
              }
            }}
            className="h-8 min-w-0 flex-1 rounded-control bg-field px-2 text-14 font-semibold text-text-1 shadow-[inset_0_0_0_1px_var(--hairline-strong)] focus-visible:shadow-[var(--focus-ring)]"
          />
        ) : (
          <button
            type="button"
            aria-pressed={selected}
            onClick={(e) => onSelect(name, ids, collapsed, e)}
            className="flex h-8 min-w-0 flex-1 items-center gap-2.5 rounded-control px-1 text-left"
          >
            <span data-pii className="truncate text-14 font-semibold text-text-1">
              {name}
            </span>
            <span className="shrink-0 text-12 font-medium whitespace-nowrap text-text-3 tnum">
              {count === total ? total : t("accounts.countOf", { n: count, total })}
            </span>
          </button>
        )}
        <button
          type="button"
          ref={s.setActivatorNodeRef}
          {...s.listeners}
          tabIndex={-1}
          aria-hidden
          disabled={dragDisabled}
          className="inline-grid h-7 w-5 cursor-grab touch-none place-items-center text-text-3 opacity-0 group-hover/head:opacity-100 hover:text-text-1 disabled:hidden"
        >
          <GripVertical size={14} strokeWidth={1.75} />
        </button>
        <GroupMenu
          name={name}
          count={count}
          collapsed={collapsed}
          onRename={() => {
            settled.current = false;
            setRenaming(true);
          }}
          onSelect={() => onSelect(name, ids, collapsed, { ctrlKey: false, metaKey: false })}
          onPlay={() => onPlay(ids)}
          onToggle={() => onToggle(name, collapsed, ids)}
          onNewGroup={onNewGroup}
        />
      </div>
    </div>
  );
});

export function SkeletonRows({ n = 8 }: { n?: number }) {
  return (
    // same offsets as the loaded list: toolbar and the first group header, then rows (round
    // avatar, name, trailing label)
    <div aria-hidden className="flex flex-col pt-24">
      {Array.from({ length: n }, (_, i) => (
        <div
          key={i}
          className="mx-2 flex animate-pulse items-center gap-3 pr-2 pl-[1.875rem]"
          style={{ height: "var(--row-h)" }}
        >
          <span className="size-7 shrink-0 rounded-full bg-[var(--skeleton)]" />
          <span
            className="h-3 rounded-full bg-[var(--skeleton)]"
            style={{ width: `${22 + ((i * 17) % 20)}%` }}
          />
          <span
            className="ml-auto h-2.5 rounded-full bg-[var(--skeleton)]"
            style={{ width: `${12 + ((i * 11) % 12)}%` }}
          />
        </div>
      ))}
    </div>
  );
}
