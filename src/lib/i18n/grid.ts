import { registerMessages } from "../i18n";

export const gridMessages = {
  "grid.done": "Arranged {n} Roblox windows.",
  "grid.done1": "Arranged 1 Roblox window.",
  "grid.empty": "No open Roblox game windows found.",
  "grid.pickTitle": "Pick your order",
  "grid.pickSub": "Click accounts in turn: main first, then each alt.",
  "grid.step": "Step {n} of 2",
  "grid.clear": "Clear",
  "grid.remembered": "Remembered for next time",
  "grid.next": "Next",
  "grid.layoutTitle": "Pick a layout",
  "grid.sub": "{n} accounts: Main + {alts} alts.",
  "grid.subOne": "1 account: Main.",
  "grid.subTwo": "2 accounts: Main + 1 alt.",
  "grid.openNow": "{n} open right now, so the layout fits {n}.",
  "grid.editOrder": "Edit order",
  "grid.best": "Best",
  "grid.identify": "Show numbers on the windows",
  "grid.go": "Arrange",
  "grid.main": "Main",
  "grid.alt": "Alt {n}",
  "grid.running": "Running",
  "grid.monitor": "Monitor",
  "grid.l.single": "Full screen",
  "grid.l.cascade": "Cascade",
  "grid.l.focus": "Main big + {n} small",
  "grid.l.side": "Side by side",
  "grid.l.across": "{n} across",
  "grid.l.grid": "{k} x {rows}",
} as const;

registerMessages(gridMessages);
