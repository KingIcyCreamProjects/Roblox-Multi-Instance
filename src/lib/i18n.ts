import type { settingsMessages } from "./i18n/settings";
import type { tourMessages } from "./i18n/tour";
import type { toolsMessages } from "./i18n/tools";
import type { discoverMessages } from "./i18n/discover";
import type { accountsMessages } from "./i18n/accounts";
import type { devicesMessages } from "./i18n/devices";
import type { automationMessages } from "./i18n/automation";
import type { importMessages } from "./i18n/import";
import type { addMessages } from "./i18n/add";
import type { gridMessages } from "./i18n/grid";
import type { presetsMessages } from "./i18n/presets";
import type { reportMessages } from "./i18n/report";
import type { historyMessages } from "./i18n/history";
import type { wallMessages } from "./i18n/wall";

// Core English catalog loaded on cold boot; secondary screens register their slices on demand.
export const coreMessages = {
  "app.name": "Roblox Multi Instance",
  "grid.arrange": "Grid Arrange",
  "nav.main": "Main",
  "nav.home": "Home",
  "nav.accounts": "Accounts",
  "nav.wall": "Wall",
  "nav.discover": "Discover",
  "nav.presets": "Presets",
  "nav.automation": "Automation",
  "nav.settings": "Settings",
  "nav.devices": "Devices",
  "title.search": "Search or run a command",
  "title.privacyOn": "Show names and avatars",
  "title.privacyOff": "Hide names and avatars",
  "palette.title": "Commands",
  "palette.goTo": "Go to {place}",
  "palette.play": "Play {name}",
  "palette.preset": "Start preset {name}",
  "palette.setDest": "Set destination to {dest}",
  "title.snowOn": "Turn snow on",
  "title.snowOff": "Turn snow off",
  "title.lock": "Lock vault",
  "title.minimize": "Minimize",
  "title.maximize": "Maximize",
  "title.restore": "Restore",
  "title.close": "Close",
  "empty.title": "Your accounts live here",
  "empty.body": "Sign in once and RMI keeps the session in an encrypted vault on this computer.",
  "empty.signIn": "Sign in with Roblox",
  "empty.import": "Import from another manager",
  "tos.note":
    "Running several accounts or automating clients may conflict with Roblox's Terms of Use. RMI is a personal tool; you accept that risk.",
  "tos.dismiss": "Got it",
  "tabs.order": "Tab order",
  "tabs.up": "Move {name} up",
  "tabs.down": "Move {name} down",
  "tabs.desc":
    "The order of the tabs at the top. RMI opens on the first one, skipping Automation while it is off.",
  "vault.first.title": "Set up your vault",
  "vault.first.body":
    "Your Roblox logins are stored encrypted on this computer. Choose how to protect them.",
  "vault.first.mode": "Protection",
  "vault.mode.password": "Master password",
  "vault.mode.passwordHint": "Recommended. Asked each time you open RMI.",
  "vault.mode.os": "Protected by this computer",
  "vault.mode.osHint": "No password. Only your account on this computer can open it.",
  "vault.password": "Password",
  "vault.confirm": "Confirm password",
  "vault.show": "Show password",
  "vault.hide": "Hide password",
  "vault.strength.short": "Use at least 8 characters.",
  "vault.strength.ok": "Fine. Longer is stronger.",
  "vault.strength.good": "Good length.",
  "vault.strength.strong": "Strong.",
  "vault.err.short": "Password must be at least 8 characters.",
  "vault.err.empty": "Enter your password.",
  "vault.err.mismatch": "Passwords do not match.",
  "vault.create": "Create vault",
  "vault.creating": "Creating…",
  "vault.unlock.title": "Unlock RMI",
  "vault.unlock.body": "Enter your master password to open your accounts.",
  "vault.remember": "Remember on this computer for 7 days",
  "vault.unlock": "Unlock",
  "vault.unlock.osTitle": "Vault locked",
  "vault.unlock.osBody": "Only your account on this computer can open this vault.",
  "vault.unlock.macAsks":
    "macOS asks one time if RMI may open your vault. Type your Mac password and click Always Allow.",
  "vault.kept":
    "{n} accounts keep playing and still rejoin by themselves. Everything else is locked.",
  "vault.kept1": "1 account keeps playing and still rejoins by itself. Everything else is locked.",
  "vault.err.wrong": "Wrong password.",
  "vault.err.damaged": "This vault file is damaged.",
  "vault.err.otherPc":
    "This vault only opens on the computer and user account that made it. Export it there, then import that file here.",
  "vault.otherPc.new":
    "To start new here, move vault.rmiv (one folder above the backups) somewhere else and open RMI again.",
  "vault.err.busy": "The vault is already being created.",
  "err.vaultLocked": "The vault is locked.",
  "err.vaultWasLocked": "The vault was locked.",
  "imp.expired": "This preview has expired. Show accounts again.",
  "vault.status.err": "Could not read the vault state.",
  "vault.retry": "Retry",
  "vault.unlocking": "Unlocking…",
  "vault.damaged.title": "This vault can't be opened",
  "vault.damaged.body":
    "The vault file is damaged. Restore a backup to continue. The damaged file is kept next to it.",
  "vault.damaged.restore": "Restore a backup",
  "vault.damaged.openFolder": "Open backups folder",
  "vault.damaged.pw": "Vault password",
  "vault.damaged.pwHint": "Leave it empty if this computer protects the vault.",
  "vault.damaged.pick": "Restore",
  "vault.damaged.pickOf": "Restore {name}",
  "error.title": "Something went wrong",
  "error.reload": "Reload",
  "error.retry": "Retry",
  "error.dismiss": "Dismiss",
  "error.more": "+{n} more",
  "playbar.none": "None selected",
  "playbar.selected": "{n} selected",
  "playbar.dest": "Destination: {dest}",
  "playbar.once": "Play once at…",
  "playbar.destClear": "Clear destination",
  "playbar.placeholder": "Place id, game or server link, or @username",
  "playbar.play": "Play",
  "playbar.playN": "Play {n} accounts",
  "updates.title": "Update log",
  "updates.desc": "What changed in each version of RMI.",
  "updates.open": "Update log",
  "updates.all": "All updates",
  "updates.show": "Show me",
  "updates.version": "Version {v}",
  "updates.newest": "Newest",
  "updates.added": "New",
  "updates.improved": "Improved",
  "updates.fixed": "Fixed",
  "updates.speed": "Speed boost",
  "updates.metric": "Area",
  "updates.before": "Before",
  "updates.after": "Now",
  "updates.gain": "Faster",
  "playbar.home": "Open Roblox",
  "playbar.homeN": "Open Roblox on {n} accounts",
  "auto.secretToast": "Cookie for {name} was read through the local API",
  "auto.anAccount": "an account",
  "auto.tokenMemoryOnly":
    "The new automation token could not be saved. It works until RMI closes; regenerate it again after a restart.",
  "auto.tokenReset":
    "The saved automation token could not be read, so a new one was made. Update your scripts.",
  "set.cancel": "Cancel",
  "launch.progressShort": "{n} of {total}",
  "mode.label": "Server",
  "mode.any": "Any",
  "mode.any.d": "Join any server Roblox picks.",
  "mode.specific": "Specific",
  "mode.random": "Random",
  "mode.random.d": "Join a random public server that isn't full.",
  "mode.smallest": "Smallest",
  "mode.smallest.d": "Join the public server with the fewest players that isn't empty.",
  "server.label": "Server",
  "server.placeholder": "JobId or private server link",
  "play.noneSelected": "Select an account to play.",
  "play.unsupported": "Launching isn't available on this system.",
  "play.noRoblox": "Roblox isn't installed. Install it, then try again.",
  "play.noServer": "Paste a JobId or private server link, or pick another mode.",
  "launch.busy": "A launch is already running.",
  "launch.already": "Already launching.",
  "play.multiBlocked":
    "Multi-instance is blocked: a running Roblox client holds its lock. Close all Roblox windows once, then multi-instance will work.",
  "play.multiPending": "Multi-instance stays on until your Roblox windows close.",
  "play.multiInProcess": "Closing RMI will close all but one of your Roblox windows.",
  "launch.progress": "Launching {n} of {total}",
  "launch.cancel": "Cancel",
  "launch.allOk": "Launched {n}",
  "launch.summary": "{ok} launched, {bad} not",
  "launch.ok": "Launched {name} into {game}",
  "launch.okNoGame": "Launched {name}",
  "launch.failed": "{name}: {why}",
  "launch.batchOk": "Launched {n} accounts",
  "launch.batchMore": "{names} and {n} more",
  "launch.unknown": "Launch failed. Try again.",
  "launch.anAccount": "An account",
  "toast.dismiss": "Dismiss",
  "toast.region": "Notifications",
  "sheet.close": "Close",
  "accounts.loadErr": "Could not load your accounts.",
  "accounts.removed": "Removed {n} accounts",
  "accounts.removed1": "Removed 1 account",
  "accounts.undo": "Undo",
  "presence.online": "Online",
  "presence.inGame": "In game",
  "presence.inStudio": "In Studio",
  "presence.offline": "Offline",
  "session.expired": "Session expired",
  "session.pending": "Not signed in",
  "session.ok": "Signed in",
  "session.checked": "checked {when}",
  "session.expiredLong": "Session expired. Sign in again to use this account.",
  "session.pendingLong": "Not signed in yet. Sign in to use this account.",
  "session.unknown": "Not checked yet.",
  "session.validate": "Validate now",
  "session.validating": "Checking session…",
  "session.busy": "A session check is already running.",
  "signin.ok": "Signed in as @{name}",
  "signin.failed": "Sign-in did not finish. Try again.",
  "signin.busy": "A sign-in window is already open. Finish or close it first.",
  "copy.username": "Username",
  "copy.userId": "User id",
  "copy.profileLink": "Profile link",
  "copy.universeId": "universe id",
  "copy.jobId": "job id",
  "copy.password": "Password",
  "copy.cookie": "Cookie",
  "copy.done": "Copied {what}",
  "copy.secretDone": "Copied. The clipboard clears in 30 seconds.",
  "copy.failed": "Not copied: {reason}",
  "reauth.cancelled": "Not copied: confirmation was cancelled.",
  "reauth.required": "Confirm it's you first.",
  "signin.okAnon": "Signed in. The account is in your list.",
  "dest.invalid": "Enter a place id, game link or private server link.",
  "dest.place": "Place {place}",
  "dest.job": "server {job}",
  "dest.private": "Private server",
  "group.exists": "A group with that name already exists.",
  "roblox.ratelimited": "Roblox is rate-limiting us, retrying…",
  "reauth.title": "Confirm it's you",
  "reauth.body": "Copying a password or cookie needs a fresh check. It lasts 2 minutes.",
  "reauth.confirm": "Confirm",
  "reauth.checking": "Checking…",
  "reauth.os": "Confirm with Windows Hello",
  "reauth.osOther": "Confirm with a click",
  "dest.set": "Destination set to {name}",
  "discover.servers": "Servers",
  "discover.games": "Games",
  "discover.favorites": "Favorites",
  "discover.outfits": "Outfits",
  "discover.universe": "Universe",
  "home.lastPlayed": "Last played {when}",
  "home.favorite": "Your first favorite",
  "home.playNeedsAccount": "Select accounts to play",
  "home.loadErr": "Could not load your recent and favorite games.",
  "home.empty.title": "Pick a game to start",
  "home.empty.body": "Find a game in Discover. The last one you play opens here, ready to go.",
  "home.empty.cta": "Browse games",
  "home.jump": "Jump back in",
  "home.jumpItem": "Set {name} as destination",
  "home.online": "Online now",
  "home.onlineNone": "None of your accounts are online right now.",
  "home.onlineHint": "Click to select, double-click to play",
  "tools.nameNotSaved": "Changed on Roblox, not saved here.",
  "tools.sessionExpired": "This account's session has expired. Sign in again to use its tools.",
  "tools.pin.batch": "PIN required. Unlock it on that account in single mode, then run this again.",
  "fs.step1": "Install Tailscale",
  "fs.step1.d": "Download Tailscale, run the installer and finish it.",
  "fs.download": "Download Tailscale",
  "fs.step2": "Sign in to Tailscale",
  "rs.liveControl": "{peer} is controlling this computer.",
  "rs.liveView": "{peer} is viewing this computer.",
  "rs.stop": "Stop",
  "ri.title": "Another computer is connected to this one.",
  "hl.noBuild": "No HomeLab build for this computer yet.",
  "friend.disconnected": "{name}: your friend disconnected it",
  "friend.reconnected": "{name}: your friend reconnected it",
  "friend.disconnectedAnon": "Your friend disconnected an account",
  "friend.reconnectedAnon": "Your friend reconnected an account",
  "friend.added": "{name}: your friend added this account",
  "friend.addedAnon": "Your friend added an account",
  "watcher.reconnecting": "Reconnecting {name}",
  "watcher.reconnectingAnon": "Reconnecting an account",
  "watcher.wrongAccount":
    "The window of {name} was signed in as another account. Rejoining as {name}.",
  "watcher.wrongAccountAnon":
    "A window was signed in as another account. Rejoining as the right one.",
  "watcher.wrongAccountStop":
    "The window of {name} is signed in as another account. Close it and play {name} again.",
  "watcher.wrongAccountStopAnon":
    "A window is signed in as another account. Close it and play the right one again.",
  "check.anon": "An account",
  "check.waits": "waits at Roblox's bot check. RMI leaves its window alone until you answer.",
  "check.show": "Show window",
  "vs.working": "Working…",
  "vs.backups.none": "No backups yet.",
  "vs.backups.err": "Could not list backups.",
  "settings.updateBusy": "The update is already downloading. The app restarts when it's ready.",
  "upd.checking": "Checking for updates…",
  "upd.installing": "Updating to version {v}",
  "upd.progress": "{done} of {total} MB",
  "upd.restarts": "RMI opens again by itself when it's done.",
  "upd.ready": "Version {v} is ready.",
  "upd.restart": "Restart to update",
  "settings.err.partial": "Settings saved, but a server could not start. The log has the details.",
  "settings.err.autostart": "Start on login could not be changed.",
  "add.tooMany": "Add at most 200 accounts at a time.",
  "imp.tooMany": "This file lists more than 5,000 accounts. RMI imports at most 5,000.",
  "farm.title": "While you were away",
  "farm.close": "Close summary",
  "farm.min": "{m} min",
  "farm.hour": "{h} h {m} min",
  "farm.drops": "Dropped {n}×",
  "farm.rejoins": "Rejoined {n}×",
  "farm.down": "Not back",
  "tray.hint": "RMI is still running. Quit from its icon in the tray or menu bar.",
} as const;

const catalog: Record<string, string> = { ...coreMessages };

/** Register a lazy screen's message slice into the shared catalog. */
export function registerMessages(messages: Record<string, string>) {
  Object.assign(catalog, messages);
}

export type MsgKey =
  | keyof typeof coreMessages
  | keyof typeof settingsMessages
  | keyof typeof tourMessages
  | keyof typeof toolsMessages
  | keyof typeof discoverMessages
  | keyof typeof accountsMessages
  | keyof typeof devicesMessages
  | keyof typeof automationMessages
  | keyof typeof importMessages
  | keyof typeof addMessages
  | keyof typeof gridMessages
  | keyof typeof presetsMessages
  | keyof typeof reportMessages
  | keyof typeof historyMessages
  | keyof typeof wallMessages;

/** The one UI locale; number and date formatting use it too. */
export const LOCALE = "en";
export const fmtInt = (n: number) => n.toLocaleString(LOCALE);

/** Translate a key, filling `{name}` placeholders. */
export function t(key: MsgKey, vars?: Record<string, string | number>): string {
  const s: string = catalog[key] ?? key;
  // one pass with a function: a value is never re-scanned or read as a `$&` replacement pattern
  return vars ? s.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m)) : s;
}
