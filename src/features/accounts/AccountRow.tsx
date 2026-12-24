import "@/lib/i18n/accounts";
import * as Tooltip from "@radix-ui/react-tooltip";
import type { DraggableSyntheticListeners } from "@dnd-kit/core";
import { useSortable } from "@dnd-kit/sortable";
import clsx from "clsx";
import { Folder, FolderOpen, GripVertical, Pin } from "lucide-react";
import { memo, useRef, useState, type CSSProperties, type MouseEvent, type ReactNode } from "react";
import { Button } from "@/components/ui/Button";
import { runHere, useElsewhere, useMoving } from "@/features/devices/elsewhere";
import { type AccountView, type LaunchTarget } from "@/lib/ipc";
import { flow } from "@/lib/flow";
import { t } from "@/lib/i18n";
import { SORT } from "@/lib/sort";
import { Avatar, presenceDot, presenceKey } from "./Avatar";
import { DestLabel } from "./DestLabel";
import { ago, label } from "./model";
import { GroupMenu, MoreMenu, RowMenu } from "./AccountMenu";

export { Avatar, presenceDot, presenceKey };

/** What stops this account from playing, in the status column. */
function problems(a: AccountView) {
  return [
    a.session === "expired" && t("session.expired"),
    a.session === "pending" && t("session.pending"),
    a.friendPaused && t("friend.paused"),
  ]
    .filter(Boolean)
    .join(", ");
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

/** Name, status, destination, buttons. Every width is fixed or a share of the row, never the
 * content's, so the columns line up from row to row. A narrow list drops the destination first,
 * then the status words (the dot on the avatar stays). */
const COLS =
  "grid grid-cols-[minmax(0,1.2fr)_8.5rem_minmax(0,1fr)_3rem] gap-x-3 @max-[44rem]:grid-cols-[minmax(0,1.7fr)_6.5rem_minmax(0,1fr)_3rem] @max-[30rem]:grid-cols-[minmax(0,1fr)_6.5rem_auto_3rem] @max-[26rem]:grid-cols-[minmax(0,1fr)_auto_auto_3rem]";
const ROW_BOX = clsx("relative h-full items-center rounded-control pr-2 pl-[1.875rem]", COLS);

/** A row's tag tick, identity, status and destination cells: the list row and its drag ghost draw
 * the same. */
function RowCells({
  a,
  dest,
  device,
  children,
}: {
  a: AccountView;
  dest: LaunchTarget | null | undefined;
  /** paired computer it runs on: presence still says "In game", so say where instead */
  device?: string;
  /** shown at the end of the destination cell */
  children?: ReactNode;
}) {
  const state = a.presence?.state ?? "offline";
  const game = state === "in_game" ? a.presence?.gameName : null;
  const problem = problems(a);
  return (
    <>
      {a.color && (
        <span
          aria-hidden
          className="absolute top-3 bottom-3 left-1.5 w-[3px] rounded-full"
          style={{ background: `var(--tag-${a.color})` }}
        />
      )}
      <span role="gridcell" className="flex min-w-0 items-center gap-3">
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
        <span className="flex min-w-0 flex-1 items-center gap-2">
          <span data-pii className="truncate text-14 font-semibold text-text-1">
            {label(a)}
          </span>
          {a.pinned && (
            <Pin
              size={12}
              strokeWidth={2}
              className="shrink-0 text-text-3"
              aria-label={t("accounts.pinned")}
            />
          )}
        </span>
      </span>
      <span role="gridcell" className="flex min-w-0 text-12">
        {(problem || a.waiting || device) && (
          <span className="sr-only">{t(presenceKey[state])}, </span>
        )}
        {problem ? (
          <span
            title={problem}
            className={clsx(
              "max-w-[8.5rem] truncate font-medium",
              a.session === "pending" && !a.friendPaused ? "text-text-2" : "text-warn",
            )}
          >
            {problem}
          </span>
        ) : a.waiting ? (
          <span
            title={t(`waiting.${a.waiting}.d`)}
            className="max-w-[8.5rem] truncate font-medium text-text-1"
          >
            {t(`waiting.${a.waiting}`)}
          </span>
        ) : (
          <span
            data-pii={device ? "" : undefined}
            className={clsx(
              "max-w-[8.5rem] truncate @max-[26rem]:sr-only",
              state === "offline" && !device ? "text-text-3" : "text-text-2",
            )}
          >
            {device ? t("elsewhere.on", { device }) : t(presenceKey[state])}
          </span>
        )}
        {game && <span className="sr-only">, {game}</span>}
      </span>
      <span role="gridcell" className="flex min-w-0 items-center gap-2">
        {dest && (
          <span className="min-w-0 flex-1 truncate text-12 text-text-3 @max-[30rem]:hidden">
            <DestLabel d={dest} />
          </span>
        )}
        {children}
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
        <span className="flex items-center pr-7 text-text-1">
          <span className="inline-grid h-7 w-5 place-items-center">
            <GripVertical size={14} strokeWidth={1.75} />
          </span>
        </span>
      </div>
    </div>
  );
}

/** Group header bar: the folder sits over the avatars and the name over the account names. */
const HEAD_BOX = "flex h-10 items-center gap-1.5 rounded-control pr-2 pl-7";
const HEAD_NAME = "truncate text-13 font-semibold text-text-2";

/** A group header in the air: its name and count. */
export function GroupGhost({ name, count }: { name: string; count: number }) {
  return (
    <div className="flex h-full items-end">
      <div className={clsx("drag-ghost flex-1", HEAD_BOX)}>
        <span className="inline-grid size-8 shrink-0 place-items-center text-text-2">
          <Folder size={16} strokeWidth={1.75} aria-hidden />
        </span>
        <span className="flex min-w-0 flex-1 items-center gap-2 px-1">
          <span data-pii className={HEAD_NAME}>
            {name}
          </span>
          <span className="shrink-0 text-12 text-text-3 tnum">{count}</span>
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
      className={clsx("fold-row absolute inset-x-0 [--slot-inset:0]", s.isDragging && "drag-slot")}
      style={{ ...place(start, s), height: "var(--row-h)" }}
    >
      {/* its own box: dnd-kit measures the outer one */}
      <div ref={flow} className="h-full">
        <Row {...row} gripRef={s.setActivatorNodeRef} grip={s.listeners} />
      </div>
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
  /** what marks it as selected: the sliding highlight, its own (several are selected), or nothing
   * (its group header is the selection and carries the highlight) */
  mark: "slide" | "own" | null;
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
  mark,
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
  const moving = useMoving((m) => m.ids.length > 0 && m.ids.includes(a.id));
  const tipOpen = !menu && tip;
  return (
    <Tooltip.Root delayDuration={700} open={tipOpen} onOpenChange={setTip}>
      <RowMenu a={a} selected={selected} onOpenChange={setMenu}>
        <Tooltip.Trigger asChild>
          <div
            id={`row-${a.id}`}
            role="row"
            aria-rowindex={index + 1}
            aria-selected={selected}
            data-hov
            data-picked={mark === "slide" || undefined}
            onMouseDown={(e) => e.button === 0 && e.preventDefault()}
            onClick={(e) => onPick(e, a.id)}
            // Ctrl or Shift means picking rows, however fast the clicks come
            onDoubleClick={(e) => !(e.ctrlKey || e.metaKey || e.shiftKey) && onOpen(a.id)}
            // replace: macOS Ctrl+click is a right-click and must not toggle into the selection
            onContextMenu={(e) => !selected && onPick(e, a.id, "replace")}
            className={clsx(
              ROW_BOX,
              "group/row",
              mark === "own" && "pill-soft",
              active && "row-active",
            )}
          >
            <RowCells a={a} dest={dest} device={whereDevice}>
              {whereDevice && (
                <Button
                  sm
                  className="ml-auto shrink-0"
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
            </RowCells>
            <span role="gridcell" className="flex items-center justify-end">
              <button
                type="button"
                ref={gripRef}
                {...grip}
                tabIndex={-1}
                aria-hidden
                disabled={dragDisabled}
                onClick={(e) => e.stopPropagation()}
                className="inline-grid h-7 w-5 cursor-grab touch-none place-items-center text-text-3 opacity-0 transition-colors duration-[var(--dur-quick)] group-hover/row:opacity-100 hover:text-text-1 disabled:invisible"
              >
                <GripVertical size={14} strokeWidth={1.75} />
              </button>
              <MoreMenu a={a} selected={selected} tabbable={active} onOpenChange={setMenu} />
            </span>
          </div>
        </Tooltip.Trigger>
      </RowMenu>
      {tipOpen && (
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
      )}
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
        "group/head fold-row absolute inset-x-0 flex items-end [--slot-inset:0.75rem_0_0]",
        s.isDragging && "drag-slot",
      )}
      style={{ ...place(start, s), height: `${HEAD_H / 16}rem` }}
    >
      <div
        ref={flow}
        role="gridcell"
        data-hov
        data-picked={selected || undefined}
        className={clsx(HEAD_BOX, "flex-1")}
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
              if (e.key !== "Enter" && e.key !== "Escape") return;
              const esc = e.key === "Escape";
              if (esc) e.stopPropagation();
              done(esc ? null : e.currentTarget.value);
              // the field goes away: the keyboard goes on in the list
              e.currentTarget.closest<HTMLElement>('[role="grid"]')?.focus();
            }}
            className="-ml-1 h-8 min-w-0 flex-1 rounded-control bg-field px-2 text-13 font-semibold text-text-1 shadow-[inset_0_0_0_1px_var(--hairline-strong)] focus-visible:shadow-[var(--focus-ring)]"
          />
        ) : (
          <button
            type="button"
            aria-pressed={selected}
            onClick={(e) => onSelect(name, ids, collapsed, e)}
            className="flex h-8 min-w-0 flex-1 items-center gap-2 rounded-control px-1 text-left"
          >
            <span data-pii className={HEAD_NAME}>
              {name}
            </span>
            <span className="shrink-0 text-12 whitespace-nowrap text-text-3 tnum">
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
          className="inline-grid h-7 w-5 cursor-grab touch-none place-items-center text-text-3 opacity-0 group-hover/head:opacity-100 hover:text-text-1 disabled:invisible"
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
    // same offsets and columns as the loaded list: toolbar and the first group header, then rows
    <div aria-hidden className="@container flex flex-col pt-24">
      {Array.from({ length: n }, (_, i) => (
        <div
          key={i}
          className={clsx("animate-pulse items-center pr-2 pl-[1.875rem]", COLS)}
          style={{ height: "var(--row-h)" }}
        >
          <span className="flex items-center gap-3">
            <span className="size-7 shrink-0 rounded-full bg-[var(--skeleton)]" />
            <span
              className="h-3 rounded-full bg-[var(--skeleton)]"
              style={{ width: `${30 + ((i * 17) % 30)}%` }}
            />
          </span>
          <span className="h-2.5 w-12 rounded-full bg-[var(--skeleton)] @max-[26rem]:hidden" />
          <span
            className="h-2.5 rounded-full bg-[var(--skeleton)] @max-[30rem]:hidden"
            style={{ width: `${45 + ((i * 11) % 30)}%` }}
          />
        </div>
      ))}
    </div>
  );
}
