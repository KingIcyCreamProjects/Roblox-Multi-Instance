---
name: Roblox Multi Instance
description: One sheet of graphite glass. Avatars and game art bring the colour, one blue accent marks the action.
---

# Design System: Roblox Multi Instance

## Overview

RMI sits beside bright Roblox windows and is read in glances between rounds. The account list is one tight column: colour tick, avatar with a presence dot, name, state, game. Everything else is quiet chrome, so the games stay the brightest thing on screen.

The window is one sheet of graphite glass over the desktop. Colour is borrowed: avatars and game thumbnails carry the energy, the interface adds white at low opacity, hairlines and one blue accent. Dense where work happens (accounts, servers), spacious where decisions happen (Home, vault screens). Light theme is the same structure in paper.

`src/styles/tokens.css` is the source of truth for every value here (primitive, then semantic per theme, then component). Tailwind v4 reads it through `@theme inline` in `src/styles/index.css`. Components use semantic tokens only. If this file and the tokens disagree, the tokens are right.

## Glass

Four levels, back to front:

| Level  | Token                                     | Used for                                 | Blur            |
| ------ | ----------------------------------------- | ---------------------------------------- | --------------- |
| Window | `--win-tint` on `.app-win`                | the whole frame                          | Windows acrylic |
| Panel  | `--glass-panel`, class `.glass-panel`     | side panels, Play bar, banners           | none            |
| Veil   | `--surface-1` to `--surface-4`, `--field` | rows, buttons, wells, selection          | none            |
| Float  | `--glass`, class `.glass`                 | menus, sheets, palette, tooltips, toasts | 28px            |

- **Blur only what covers content.** A panel is part of the window: nothing is behind it but the tint, so a `backdrop-filter` there costs a blur and shows nothing. At rest a page has no blurred layer of its own.
- **Light from the top left.** A panel is only a faint diagonal veil (`--glass-panel`), so the desktop shows through. Its edge makes it glass: `--glass-rim`, a 1px ring that is bright on top and fades down the sides, drawn by `::after` on `.glass-panel` and by `::before` on the window, plus a soft glow under the top edge (`--glass-shine`). A panel never scrolls itself, or the ring scrolls away: the scroller goes inside. Floats scroll themselves, so their edge is a shadow (`--glass-edge`).
- **One edge per surface.** Never a border inside a border: inside a panel, group with space or a single divider.
- **The highlight** (`Glider`) is one block per tab row, list or menu that slides: `pill` behind the chosen item, `pill-soft` where the row has small text, `--pill-over` under the pointer. Rows only carry `data-hov` and never draw their own hover. Several chosen at once: each draws `pill-soft`. A chosen or hovered row lifts `--text-3` to `--text-2`, which keeps it at 4.5:1.
- **The tint carries the contrast.** `--text-3` keeps 4.5:1 on the window with a pure white desktop behind it. Check a white one after any change to `--win-tint`.
- **Fallbacks.** Less transparency asked for (`prefers-reduced-transparency`): floats are solid and blur nothing. Transparency effects off (no `data-acrylic`): a greyer, denser tint over an opaque base. Maximized (`data-max`): square corners and no edge. Otherwise 8px corners, like every Windows 11 window. In a Windows contrast theme (`forced-colors`) there is no glass at all: boxes get a line and the chosen thing a thick one.
- **Art dissolves.** Full-width art (`.hero-art`) and scrollers (`.fade-b`) fade into the glass. No hard seam across the window.

## Colour

- **Accent** (`--accent`): the primary button, the open tab, checked switches, slider fill. Always a flat fill with `--accent-ink` on it, at 4.5:1 or better in every state. `--accent-text` is the accent as text or as the focus ring.
- **Status** (`--status-*`): small marks only, dots and short text. Never a fill larger than a pill.
- **Account tags** (`--tag-1` to `--tag-8`): the 3px tick on a row, and swatches.
- **Text**: `--text-1` main, `--text-2` secondary, `--text-3` hints. Nothing paler, except disabled controls.
- **On image** (`--on-image*`): text and controls over thumbnails, the same in both themes.
- **Christmas** (`ui.christmas`, `src/styles/christmas.css`): the accent turns cranberry. Nothing else in the system changes. `ui.snow` (the snowflake in the title bar) turns off the falling and the lying snow, and the lights stay.

A blocked or disabled primary drops the accent for `--surface-3`. A faded accent reads as muddy.

## Type

Segoe UI Variable for everything, Geist where it is missing, Geist Mono only for data: ids, JobIds, ports, paths, log lines.

- **64 to 44px, 600**: Home hero (smaller in a low or narrow window). **28px, 600**: vault screens, empty states. **20px, 600**: page sections, panel and sheet titles.
- **14px**: rows and descriptions. **13px**: buttons, labels, secondary lines. **12px**: hints, tooltips.
- Sentence case everywhere. No eyebrow labels, no all-caps.
- Counts, pings and times use `tnum`.

## Layout

- Title bar 64px: mark and name, the tab capsule centred in the window, app buttons, window buttons. Narrow windows and big UI scales drop, in this order: the name, the tab labels, the snow, update log and names buttons (Settings and the palette have them too), and last the mark and the lock button. The capsule never lies over a button.
- Page content starts and ends 28px from the window edge, in line with the mark and the close button. Spacing steps are 4 and 8px.
- Accounts and Discover put a list on the left and a glass panel on the right. The Play bar floats at the bottom of Home and Accounts.
- Windows from 960x620 up, UI scale 100 to 200%. Sizes are rem, so `--ui-scale` grows everything together.
- Narrow layouts come from container queries. Labels collapse to icons (the accessible name stays) before anything overflows.
- Lists are virtualized and use `--row-h` (48px, 40px compact).

## Shape and depth

- Radii: 6px chips, 8px controls, 12px panels and thumbnails. Pills only for floating capsule bars and the hero Play.
- Depth comes from the glass levels. `--shadow-float` belongs to floats, `--shadow-panel` stays under the panel.
- The one bloom: a soft glow tinted from the image behind the panel avatar and the Home hero (`useBloom`).

## Components

- **Button** (`components/ui/Button.tsx`): 32px (28px `sm`), 13px semibold. Primary is a flat accent, secondary and danger are `--surface-3` with a lit top edge, ghost is text until hovered. One primary per view.
- **IconButton**: 32px square. The tooltip is its accessible name.
- **Tabs**: a capsule with one accent pill that slides to the open tab. A tab shows a tooltip only when its label is hidden.
- **Sheet**: right side or centred, `.glass`, 20px title, 24px padding. The scrim dims the title bar too, but the window still drags, minimizes and closes.
- **Palette** (Ctrl/Cmd+K): 560px, 48px input, 36px options.
- **Toast**: bottom right above the Play bar, 4s, or 8s with an action. Hover and focus pause it.
- **Summary card** (`app/FarmCard.tsx`): "While you were away", a float at the top right of the page, as wide as the Accounts panel. Trouble first. It stays until it is closed. The weekly recap (`app/RecapCard.tsx`) uses the same place and shape and waits until this one is closed.
- **Account history** (`features/accounts/History.tsx`): in the panel of one account. Seven thin bars, today in the accent, the rest grey; the numbers are in the tooltips. Drops below as plain lines, newest first, three before "Show all".
- **Banner**: one `.glass-panel` line under the title bar, with one action.
- **Fields**: `--field` well with a hairline. Focus is the global ring (`--focus-ring`). Ticks and radio buttons are the same well with a clearer edge, filled with the accent once chosen (`index.css`, so a plain `<input>` has the look).
- **Account row**: tag tick, avatar with presence dot, name, state, game. Actions show on hover and focus. Selected is the sliding highlight, the keyboard cursor is an accent ring.
- **Play bar and capsule**: Play turns into a progress capsule with "n of N" and Cancel, then settles back.
- **Empty, loading, error**: empty states are `Empty` in `src/components/ui/Empty.tsx`: a sign on a small tile of glass, a title, one sentence and at most two actions. Loading is a skeleton in the shape of the real layout. Errors are one line plus Retry, where the data would be.

## Mark and icon

Three stacked rounded squares, the front one solid. In the app it is one colour (`components/Mark.tsx`). The app icon (`docs/brand/icon.svg`) is slate, silver and accent blue, with no tile, so it reads on dark and light taskbars.

`icon-16.svg`, `icon-20.svg` and `icon-24.svg` are the small drawings: a clear gap instead of a shadow, edges on whole pixels. `icon.ico` uses them for 16 and 32, 20 and 40, 24 and 48, and `icon.svg` for 64 and 256. `icon-mono.svg` is the macOS menu bar template.

## Motion

120 to 180ms with `--ease-out` for menus, sheets and hovers. 200 to 260ms for anything that travels:

- **Pages, Discover tabs, Settings groups** (`.page-in`) glide in from the side of the tab or list entry that opened them. Always the real page and never a view transition: that one stalls first, and a quick second click draws it at the wrong size. Whatever glides sits in a clipped box, or it brings up a scrollbar for that moment and the page snaps.
- **The highlight** behind the chosen item and the one under the pointer slides from item to item in 220ms (`Glider`). Nothing chosen just lights up in place.
- **Scrolling**: a row or card that scrolls into view glides the last 2.5rem into place from the edge it came in at, several at once 40ms apart (`flow` in `src/lib/flow.ts`). Give a new list `ref={flow}` on each row, or `flowKids` on the box around them, and end its scroller in at least 1.5rem of padding. On an element that dnd-kit measures it goes on a box inside. Past half a screen in 80ms rows just stand there, or a long list flies by empty. What is in view when a page opens does not move.
- **Hover waits while a list moves**: the `hover:` variant and the hover highlight are off under `[data-scrolling]`, or the highlight rides away with its row and jumps back.
- **Home**: a game card or an online account grows as one piece under the pointer. The big picture falls behind and dims as the page scrolls over it.
- Up and down only follows a list that runs up and down. Nothing bounces.

Snow runs at 30 frames a second and the lights at 10: a frame costs the same whatever is on it, so more frames only cost more. 350ms only for the Play capsule and the fade after unlock. Reduced motion clamps all of it (`ui.reducedMotion`, or the system setting).

## Do and don't

- Do add new values to `tokens.css`, in both themes.
- Do put `data-pii` on every name and avatar, so privacy mode blurs it.
- Do use Lucide icons at 1.75 stroke, 14 to 16px. No emoji or Unicode glyphs as icons.
- Don't wrap rows or settings in cards, and never put a card in a card.
- Don't use gradient text, glows, or coloured side borders (the 3px tag tick and the mark on the Settings list are the exceptions).
- Don't open a modal for work that does not need protected focus.
