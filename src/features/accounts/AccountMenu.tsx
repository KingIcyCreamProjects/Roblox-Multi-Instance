import "@/lib/i18n/accounts";
import * as ContextMenu from "@radix-ui/react-context-menu";
import * as DropdownMenu from "@radix-ui/react-dropdown-menu";
import clsx from "clsx";
import { Check, ChevronRight, Ellipsis } from "lucide-react";
import { useRef, type ReactNode } from "react";
import { useSettings } from "@/app/useSettings";
import { useUi, type FocusField } from "@/app/store";
import { toast } from "@/components/Toasts";
import { runHere, sendTo, useElsewhere, useMoving, useTargets } from "@/features/devices/elsewhere";
import { openSite } from "./openSite";
import { targetFromBar, usePlayBar } from "@/features/playbar/store";
import { usePlay } from "@/features/playbar/usePlay";
import { inTauri, type AccountView, type CopyField } from "@/lib/ipc";
import { t, type MsgKey } from "@/lib/i18n";
import { logError } from "@/lib/report";
import { useAccountActions, useAccounts } from "./useAccounts";
import { Glider } from "@/components/ui/Glider";

// Both Radix menus share part names; the dropdown is driven through the context-menu type.
type M = typeof ContextMenu;
const Drop = DropdownMenu as unknown as M;

export const TAGS: MsgKey[] = [
  "color.1",
  "color.2",
  "color.3",
  "color.4",
  "color.5",
  "color.6",
  "color.7",
  "color.8",
];

export const profileUrl = (userId: number) => `https://www.roblox.com/users/${userId}/profile`;

export async function openExternal(url: string) {
  if (!inTauri) return void window.open(url, "_blank", "noopener");
  try {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl(url);
  } catch (e) {
    logError(`open url: ${String(e)}`);
    toast(t("menu.openFailed"));
  }
}

export const content =
  "menu z-50 max-h-[calc(100vh-16px)] max-w-[min(20rem,calc(100vw-16px))] min-w-[220px] overflow-y-auto glass rounded-panel p-1 text-13 text-text-1";
export const item = clsx(
  // min height: a long label wraps inside the menu's max width instead of stretching it
  "flex min-h-8 cursor-default items-center gap-2 rounded-chip px-2.5 py-1.5 outline-none select-none",
  "focus-visible:shadow-none data-[disabled]:text-text-3",
);

/** Play bar destination as a saveable target (`null` + toast when it can't be saved). */
export function useBarTarget() {
  const bar = usePlayBar();
  const get = () => {
    const target = targetFromBar(bar.destination, bar.server, bar.mode);
    if (!target) toast(t("menu.saveDestBad"));
    return target;
  };
  return { empty: !bar.destination.trim(), get };
}

/** "New group": the Inspector's group field takes the name and moves `ids` there. Nothing to move: hint. */
export function startNewGroup(ids: string[]) {
  if (!ids.length) return void toast(t("accounts.newGroupHint"));
  const ui = useUi.getState();
  const [one] = ids;
  ui.setSel(ids.length === 1 ? { ids, anchor: one, cursor: one } : { ...ui.sel, ids });
  ui.focusField("newGroup", ids.length === 1 ? one : "multi");
}

function Items({ M, a, selected }: { M: M; a: AccountView; selected: boolean }) {
  const selIds = useUi((u) => u.sel.ids);
  const ids = selected ? selIds : [a.id];
  const { data: list } = useAccounts();
  const { data: s } = useSettings();
  const act = useAccountActions();
  const { play } = usePlay();
  const bar = useBarTarget();
  const saveDest = () => {
    const target = bar.get();
    if (!target) return;
    void act
      .updateMany(ids, { launchTarget: target })
      .then((ok) => ok && toast(t("menu.saveDestDone")));
  };
  const ui = useUi.getState();
  const single = ids.length === 1;
  const idSet = new Set(ids);
  const targets = list?.accounts.filter((x) => idSet.has(x.id)) ?? [a];
  const allPinned = targets.every((x) => x.pinned);
  const home = bar.empty && !targets.some((x) => x.launchTarget || list?.groupTargets[x.group]);
  const dev = !!s?.dev.enabled;
  const where = useElsewhere();
  const away = targets.filter((x) => x.userId !== null && where.has(x.userId));
  // paired computers at least one of these accounts is not running on yet
  const places = useTargets().filter((p) =>
    targets.some((x) => x.userId !== null && where.get(x.userId)?.ip !== p.ip),
  );
  const spots = (away.length ? 1 : 0) + places.length;
  const moving = useMoving((m) => targets.some((x) => m.ids.includes(x.id)));

  const focus = (field: FocusField) => {
    ui.setSel({ ids: [a.id], anchor: a.id, cursor: a.id });
    ui.focusField(field, a.id);
  };

  const sub = (labelKey: MsgKey, children: ReactNode) => (
    <M.Sub>
      <M.SubTrigger className={item}>
        <span className="flex-1">{t(labelKey)}</span>
        <ChevronRight size={14} strokeWidth={1.75} className="text-text-3" />
      </M.SubTrigger>
      <M.Portal>
        <M.SubContent className={content} sideOffset={4} alignOffset={-4}>
          <Glider hoverOnly />
          {children}
        </M.SubContent>
      </M.Portal>
    </M.Sub>
  );
  const sep = <M.Separator className="mx-2 my-1 h-px bg-hairline" />;
  const copy = (field: CopyField) => (
    <M.Item className={item} onSelect={() => void act.copy(a.id, field)}>
      {t(`copy.${field}`)}
    </M.Item>
  );

  return (
    <>
      {/* one place to go: a plain item; more: the Run on submenu */}
      {!spots ? null : moving ? (
        <M.Item className={item} disabled>
          {t("elsewhere.moving")}
        </M.Item>
      ) : spots > 1 ? (
        sub(
          "elsewhere.runOn",
          <>
            {away.length > 0 && (
              <M.Item className={item} onSelect={() => void runHere(away)}>
                {t("elsewhere.thisComputer")}
              </M.Item>
            )}
            {places.map((p) => (
              <M.Item key={p.ip} className={item} onSelect={() => void sendTo(targets, p)}>
                <span data-pii className="flex-1 truncate">
                  {p.device}
                </span>
              </M.Item>
            ))}
          </>,
        )
      ) : away.length > 0 ? (
        <M.Item className={item} onSelect={() => void runHere(away)}>
          {away.length === 1 ? t("elsewhere.runHere") : t("elsewhere.runNHere", { n: away.length })}
        </M.Item>
      ) : (
        <M.Item className={item} onSelect={() => void sendTo(targets, places[0])}>
          <span data-pii>{t("elsewhere.runOnDevice", { device: places[0].device })}</span>
        </M.Item>
      )}
      <M.Item className={item} onSelect={() => play(ids)}>
        {/* same words as the Inspector and Play bar: no game anywhere opens Roblox's home screen */}
        {single
          ? t(home ? "playbar.home" : "menu.play")
          : t(home ? "playbar.homeN" : "playbar.playN", { n: ids.length })}
      </M.Item>
      {sep}
      {single &&
        sub(
          "menu.copy",
          <>
            {copy("username")}
            {a.userId !== null && copy("userId")}
            {a.userId !== null && copy("profileLink")}
            {a.hasPassword && copy("password")}
            {dev && a.hasCookie && copy("cookie")}
          </>,
        )}
      {single && (
        <M.Item className={item} onSelect={() => focus("alias")}>
          {t("menu.editAlias")}
        </M.Item>
      )}
      {single && (
        <M.Item className={item} onSelect={() => focus("note")}>
          {t("menu.editNote")}
        </M.Item>
      )}
      {sub(
        "menu.moveTo",
        <>
          {(list?.groups ?? []).map((g) => (
            <M.Item
              key={g}
              className={item}
              onSelect={() => void act.updateMany(ids, { group: g })}
            >
              <span data-pii className="flex-1 truncate">
                {g}
              </span>
              {targets.every((x) => x.group === g) && <Check size={14} strokeWidth={2} />}
            </M.Item>
          ))}
          {sep}
          <M.Item className={item} onSelect={() => startNewGroup(ids)}>
            {t("menu.newGroup")}
          </M.Item>
        </>,
      )}
      {sub(
        "menu.setColor",
        <>
          <M.Item className={item} onSelect={() => void act.updateMany(ids, { color: null })}>
            <span aria-hidden className="size-3 rounded-full border border-hairline-strong" />
            <span className="flex-1">{t("color.none")}</span>
            {targets.every((x) => !x.color) && <Check size={14} strokeWidth={2} />}
          </M.Item>
          {TAGS.map((k, i) => (
            <M.Item
              key={k}
              className={item}
              onSelect={() => void act.updateMany(ids, { color: i + 1 })}
            >
              <span
                aria-hidden
                className="size-3 rounded-full"
                style={{ background: `var(--tag-${i + 1})` }}
              />
              <span className="flex-1">{t(k)}</span>
              {targets.every((x) => x.color === i + 1) && <Check size={14} strokeWidth={2} />}
            </M.Item>
          ))}
        </>,
      )}
      <M.Item className={item} onSelect={() => void act.updateMany(ids, { pinned: !allPinned })}>
        {allPinned ? t("menu.unpin") : t("menu.pin")}
      </M.Item>
      {sep}
      <M.Item className={item} disabled={bar.empty} onSelect={saveDest}>
        {t("menu.saveDest")}
      </M.Item>
      {targets.some((x) => x.launchTarget) && (
        <M.Item className={item} onSelect={() => void act.updateMany(ids, { launchTarget: null })}>
          {t("menu.clearDest")}
        </M.Item>
      )}
      {sep}
      {single && a.userId !== null && (
        <M.Item className={item} onSelect={() => void openExternal(profileUrl(a.userId!))}>
          {t("menu.openProfile")}
        </M.Item>
      )}
      {single && (
        <M.Item className={item} onSelect={() => openSite(a.id)}>
          {t("menu.openSite")}
        </M.Item>
      )}
      {ids.length > 0 && (
        <M.Item
          className={item}
          onSelect={() =>
            useUi.setState({ sel: { ids, anchor: a.id, cursor: a.id }, toolsOpen: true })
          }
        >
          {t("menu.tools")}
        </M.Item>
      )}
      {single && (
        <M.Item className={item} onSelect={() => void act.signIn(a.id, a.username)}>
          {t(a.session === "pending" ? "menu.signIn" : "menu.signInAgain")}
        </M.Item>
      )}
      {sep}
      <M.Item
        className={clsx(
          item,
          "text-error",
          // plain red is too dark on the highlight
          "data-[highlighted]:text-[color-mix(in_oklch,var(--status-error),var(--text-1))]",
        )}
        onSelect={() => void act.remove(ids)}
      >
        {single ? t("menu.remove") : t("menu.removeN", { n: ids.length })}
      </M.Item>
    </>
  );
}

/** Right-click menu for a row. Reads selection only while mounted/open so row memo stays intact. */
export function RowMenu({
  a,
  selected,
  children,
  onOpenChange,
}: {
  a: AccountView;
  selected: boolean;
  children: ReactNode;
  onOpenChange?: (open: boolean) => void;
}) {
  return (
    <ContextMenu.Root modal={false} onOpenChange={onOpenChange}>
      <ContextMenu.Trigger asChild>{children}</ContextMenu.Trigger>
      <ContextMenu.Portal>
        <ContextMenu.Content className={content} collisionPadding={8}>
          <Glider hoverOnly />
          <Items M={ContextMenu} a={a} selected={selected} />
        </ContextMenu.Content>
      </ContextMenu.Portal>
    </ContextMenu.Root>
  );
}

/** The "…" button: same items as the context menu. Tabbable only on the keyboard-cursor row. */
export function MoreMenu({
  a,
  selected,
  tabbable,
  onOpenChange,
}: {
  a: AccountView;
  selected: boolean;
  tabbable: boolean;
  onOpenChange?: (open: boolean) => void;
}) {
  return (
    <DropdownMenu.Root modal={false} onOpenChange={onOpenChange}>
      <DropdownMenu.Trigger
        aria-label={t("menu.more")}
        tabIndex={tabbable ? 0 : -1}
        onClick={(e) => e.stopPropagation()}
        onDoubleClick={(e) => e.stopPropagation()}
        className="inline-grid size-7 place-items-center rounded-control text-text-3 opacity-0 transition-colors duration-[var(--dur-quick)] group-hover/row:opacity-100 hover:bg-surface-4 hover:text-text-1 focus-visible:opacity-100 data-[state=open]:bg-surface-4 data-[state=open]:opacity-100"
      >
        <Ellipsis size={16} strokeWidth={1.75} />
      </DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          className={content}
          align="end"
          sideOffset={4}
          collisionPadding={8}
          // React events bubble through the portal into the row (its onClick re-selects just this row)
          onClick={(e) => e.stopPropagation()}
          onKeyDown={(e) => e.stopPropagation()}
        >
          <Glider hoverOnly />
          <Items M={Drop} a={a} selected={selected} />
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

function GroupMenuItems({
  name,
  count,
  collapsed,
  keepFocus,
  onRename,
  onSelect,
  onPlay,
  onToggle,
  onNewGroup,
}: {
  name: string;
  count: number;
  collapsed: boolean;
  keepFocus: React.MutableRefObject<boolean>;
  onRename: () => void;
  onSelect: () => void;
  onPlay: () => void;
  onToggle: () => void;
  onNewGroup: () => void;
}) {
  const { data: list } = useAccounts();
  const barEmpty = usePlayBar((b) => !b.destination.trim());
  const home =
    barEmpty &&
    !list?.groupTargets[name] &&
    !list?.accounts.some((a) => a.group === name && a.launchTarget);
  const sep = <DropdownMenu.Separator className="mx-2 my-1 h-px bg-hairline" />;
  return (
    <>
      <DropdownMenu.Item className={item} disabled={!count} onSelect={onPlay}>
        {count === 1
          ? t(home ? "playbar.home" : "menu.play")
          : t(home ? "playbar.homeN" : "playbar.playN", { n: count })}
      </DropdownMenu.Item>
      <DropdownMenu.Item className={item} disabled={!count} onSelect={onSelect}>
        {t("group.selectAll")}
      </DropdownMenu.Item>
      {sep}
      <DropdownMenu.Item
        className={item}
        onSelect={() => {
          keepFocus.current = true;
          onRename();
        }}
      >
        {t("group.rename")}
      </DropdownMenu.Item>
      <DropdownMenu.Item className={item} onSelect={onToggle}>
        {t(collapsed ? "group.expand" : "group.collapse")}
      </DropdownMenu.Item>
      {sep}
      <DropdownMenu.Item className={item} onSelect={onNewGroup}>
        {t("menu.newGroup")}
      </DropdownMenu.Item>
    </>
  );
}

/** Group header "…" button: hover-revealed like the row one. Subscriptions mount only when open. */
export function GroupMenu({
  name,
  count,
  collapsed,
  onRename,
  onSelect,
  onPlay,
  onToggle,
  onNewGroup,
}: {
  name: string;
  count: number;
  collapsed: boolean;
  onRename: () => void;
  onSelect: () => void;
  onPlay: () => void;
  onToggle: () => void;
  onNewGroup: () => void;
}) {
  // Rename: the header's input takes focus, the menu must not hand it back to "…"
  const keepFocus = useRef(false);
  return (
    <DropdownMenu.Root modal={false}>
      <DropdownMenu.Trigger
        aria-label={t("group.menu", { name })}
        className="inline-grid size-7 place-items-center rounded-control text-text-3 opacity-0 transition-colors duration-[var(--dur-quick)] group-hover/head:opacity-100 hover:bg-surface-4 hover:text-text-1 focus-visible:opacity-100 data-[state=open]:bg-surface-4 data-[state=open]:opacity-100"
      >
        <Ellipsis size={16} strokeWidth={1.75} />
      </DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          className={content}
          align="end"
          sideOffset={4}
          collisionPadding={8}
          onClick={(e) => e.stopPropagation()}
          onCloseAutoFocus={(e) => {
            if (keepFocus.current) e.preventDefault();
            keepFocus.current = false;
          }}
        >
          <Glider hoverOnly />
          <GroupMenuItems
            name={name}
            count={count}
            collapsed={collapsed}
            keepFocus={keepFocus}
            onRename={onRename}
            onSelect={onSelect}
            onPlay={onPlay}
            onToggle={onToggle}
            onNewGroup={onNewGroup}
          />
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}
