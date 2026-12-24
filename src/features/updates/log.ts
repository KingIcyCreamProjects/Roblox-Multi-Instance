import away from "./pictures/away.webp";
import christmas from "./pictures/christmas.webp";
import glass from "./pictures/glass.webp";
import history from "./pictures/history.webp";
import presets from "./pictures/presets.webp";
import quiet from "./pictures/quiet.webp";
import snow from "./pictures/snow.webp";
import wall from "./pictures/wall.webp";

/** A line, or one with a "Show me" button. `to`: a tab, or a settings row (its catalog
 * path, e.g. "watcher.reconnect"). `area`: the part of the app it is about, for a long list. */
export type Line = string | { text: string; to?: string; area?: string };

/** A before/after speed comparison row shown in the release details table. */
export type Metric = { label: string; before: string; after: string; gain?: string };

/** One of the big things in a release, with its picture. The first one gets the full width. */
export type Highlight = { title: string; text: string; image: string; to?: string };

/** One release in the update log. Newest first; add a new entry on top with every release. */
export type Update = {
  version: string;
  /** YYYY-MM-DD */
  date: string;
  title: string;
  summary: string;
  highlights?: Highlight[];
  metrics?: Metric[];
  added?: Line[];
  improved?: Line[];
  fixed?: Line[];
};

const about = (area: string, ...texts: string[]): Line[] => texts.map((text) => ({ area, text }));

export const UPDATES: Update[] = [
  {
    version: "1.4.2",
    date: "2026-12-24",
    title: "All in one",
    summary:
      "See every client on one page, let the minimized ones rest, and start whole sets of accounts by the clock. A dropped account is back in seconds.",
    highlights: [
      {
        title: "Live wall",
        text: "A live picture of every running client with its name and what it does. Click one and it comes to the front.",
        image: wall,
        to: "wall",
      },
      {
        title: "Quiet AFK",
        text: "Minimized clients use little power and make no sound. Open one and it is back at full right away. Windows only, off until you want it.",
        image: quiet,
        to: "quiet.enabled",
      },
      {
        title: "Presets",
        text: "Save a set of accounts with a game and a graphics level. Start it with one click, or let it start and stop on the days and times you pick.",
        image: presets,
        to: "presets",
      },
      {
        title: "Account history",
        text: "Hours played and every drop with its reason, for each account, and a recap on Mondays. It stays on your computer.",
        image: history,
        to: "accounts",
      },
      {
        title: "Snow to shovel",
        text: "Snow piles up on the panels while RMI is open. Push it off with the cursor. In the last week of January it melts, and on February 1 the normal look is back.",
        image: snow,
        to: "ui.christmas",
      },
    ],
    metrics: [
      {
        label: "RMI starts to rejoin a dropped account",
        before: "7 to 14 s",
        after: "1 s",
        gain: "7x",
      },
      {
        label: "Processor use in the tray",
        before: "12 to 18 % of a core",
        after: "2 %",
        gain: "6x",
      },
      { label: "Memory of the page in the tray", before: "294 MB", after: "202 MB" },
      { label: "Mac: late frames while you resize", before: "18 to 26", after: "1", gain: "18x" },
    ],
    added: [
      {
        text: "AFK without clicks: nothing clicks. Roblox kicks an idle account after 20 minutes and RMI puts it right back.",
        to: "antiAfk.rejoin",
      },
      "The first setup asks how you use RMI and sets the switches that fit, or you do it yourself.",
      {
        text: "A bar names the account that waits at Roblox's bot check. RMI brings that window up while you are in RMI, and never pulls you out of a game.",
        to: "watcher.botCheck",
      },
      {
        text: "Phone alert: one short Discord message when an account stays down, waits at a bot check, or is back. Off until you paste a link.",
        to: "watcher.enabled",
      },
      {
        text: "Close Roblox completely: no Roblox icon stays by the clock.",
        to: "client.closeFully",
      },
      "RMI remembers your private servers: paste a link once, then it is one click, and accounts rejoin there.",
      {
        text: "Keep the Mac awake: it does not fall asleep while a game runs. With the lid shut only on the charger.",
        to: "client.keepAwake",
      },
      "Start a new vault: when yours can't be opened or its password is gone. The old one and its backups are kept.",
      "Send a problem (Settings, About): a report without names or cookies. You read it first and post it yourself.",
      { text: "Get updates first, if you want to try new versions early.", to: "updates.early" },
    ],
    improved: [
      "Accounts that are playing keep rejoining while the vault is locked.",
      "RMI keeps a copy of your version before it updates. If the new one does not start twice, the old one comes back by itself.",
      "The local API answers on this computer only, or on your own Tailscale network if you pick that.",
      "On the Mac, pages and menus move smoothly, and permissions stay after an update from this version on.",
      "Rejoining no longer waits a fixed time first. Only an account that keeps dropping waits longer each time.",
      "After a long internet outage, or while Roblox has trouble, RMI keeps trying to put your accounts back. The list says what an account waits for.",
      "Smallest server finds the emptiest one with one request.",
      "A minimized RMI, and a wall that is covered by other windows, stop drawing.",
      "The remote screen fits a slow line right away and no longer stutters every few seconds.",
      "Empty pages, tick boxes and lists got a tidier look, and small windows cut off less.",
      "Nothing automated clicks into, hides or closes a window while it waits at a bot check.",
      "The search bar shows the best match first.",
      "Menus, banners and cards fade out instead of vanishing.",
      "Old Roblox log files of closed clients get cleaned up after a few days.",
    ],
    fixed: [
      ...about(
        "Right account",
        "A bot check could open for another account, and the window then went on as that one. Every account has its own web folder now.",
        "RMI reads who really joined, and puts the right account back in if it is the wrong one.",
        "A saved sign-in that belongs to somebody else never starts a client.",
      ),
      ...about(
        "Staying in game",
        "An account that crashed or lost its server in its first 30 seconds rejoins too.",
        "Accounts stay signed in: when Roblox renews a sign-in, RMI saves the new one.",
        "The stop time of a preset also ends a rejoin that still waits.",
        "Anti-AFK leaves your mouse and keys alone during a fullscreen game.",
      ),
      ...about(
        "App",
        "The window no longer freezes for a moment while the vault is being saved.",
        "Home shows a sharp picture of the games you played, not a blown-up icon.",
        "With names hidden, the names of your computers are blurred too.",
        "Without a tray icon, closing the window always quits.",
        "At 125 and 150 % size, icons no longer sit on top of their text, and Unlock fits a small window.",
        "A double click on Undo no longer undoes twice, and one on a preset no longer starts it twice.",
        "The tabs no longer lie over other buttons in a small window.",
        "A new account gets its picture in seconds.",
      ),
      ...about(
        "Sync",
        "An account you removed no longer comes back after you restore an old backup.",
      ),
      ...about(
        "Mac",
        "The Mac asks for your password one last time, not after every update.",
        "RMI notices when Roblox kicks an account for being idle, and can put it back.",
        "Grid Arrange no longer skips minimized windows, and Anti-AFK reaches them too.",
        "The recording sign goes away when you leave the wall.",
        "Closing RMI in full screen leaves no black screen behind.",
      ),
      ...about("Linux", "Finds a Sober that was installed for one user only."),
    ],
  },
  {
    version: "1.3.0",
    date: "2026-12-22",
    title: "Christmas lights, a new look, and what you missed",
    summary:
      "The biggest update since the first release. RMI is redesigned from top to bottom, opens pages in a blink, and tells you what your accounts did while you were gone.",
    highlights: [
      {
        title: "Christmas look",
        text: "String lights, snow and a Santa hat. It comes on by itself in December and January, and the snowflake in the title bar stops the snow.",
        image: christmas,
        to: "ui.christmas",
      },
      {
        title: "While you were away",
        text: "Back after half an hour or more? A card shows how long each account ran, how often it dropped, and who did not come back. It needs the client watcher.",
        image: away,
        to: "watcher.enabled",
      },
      {
        title: "Clearer glass, calmer pages",
        text: "More of your desktop shines through, every page is tidier, and there is a new icon.",
        image: glass,
        to: "accounts",
      },
    ],
    metrics: [
      { label: "Open a page the first time", before: "320 ms", after: "45 ms", gain: "7x" },
      { label: "Devices lists your computers", before: "1.5 s", after: "0.1 s", gain: "15x" },
      { label: "Start to the lock screen", before: "650 ms", after: "350 ms", gain: "1.9x" },
      { label: "Unlock to your accounts", before: "680 ms", after: "355 ms", gain: "1.9x" },
      { label: "Each check on your clients", before: "16 ms", after: "8 ms", gain: "2x" },
    ],
    added: [
      "Accounts: with nothing selected, the side panel counts who is in game, online, offline, or needs a sign-in.",
      { text: "Falling snow has its own switch.", to: "ui.snow" },
    ],
    improved: [
      "Motion: pages glide in from the side of their tab, the highlight slides from item to item, and lists settle in as you scroll.",
      { text: "Don't like motion? Turn it all off.", to: "ui.reducedMotion" },
      "Settings: shorter texts, units inside the number fields, and vault jobs fold away until you need them.",
      "Launching many accounts ends in one message that groups what went wrong, instead of a pile of pop-ups.",
      "Discover keeps its list, filters and picked server when you visit another page.",
      "Friend remote: the phone page matches the app.",
    ],
    fixed: [
      {
        area: "Updates",
        text: "1.2.1 and 1.2.2 no longer installed updates when RMI opened. They install themselves again, unless you switched that off.",
        to: "updates.install",
      },
      ...about(
        "Accounts",
        "A removed account is always in the newest backup.",
        "Holding Delete or Enter no longer removes or launches one account after another.",
        "Dragging during a search no longer moves accounts you can't see.",
        "Add accounts keeps what you typed when you switch tabs.",
      ),
      ...about(
        "Launching",
        "A graphics driver hiccup no longer resets your graphics card pick.",
        "When Roblox cuts the server list short, RMI joins an open server it already found.",
        "Settings no longer freeze while multi-instance starts.",
      ),
      ...about(
        "Staying in game",
        "macOS: anti-AFK reaches every client, not only the first one.",
        "An anti-AFK round you interrupt picks up the missed clients a minute later.",
        "Auto-relaunch no longer replaces a healthy client after the vault was locked.",
        "The vault no longer locks while a client is about to rejoin.",
      ),
      ...about(
        "Devices",
        "One stalled device can no longer keep all the others from connecting.",
        "A slow answer no longer uses up the pairing code.",
        "Account sync no longer removes an account you added back when the clocks differ.",
      ),
      ...about(
        "Settings",
        "The scroll wheel scrolls the page instead of changing a number.",
        "A failed save keeps your edits.",
        "A settings file you edited in Notepad loads again.",
      ),
    ],
  },
  {
    version: "1.2.2",
    date: "2026-12-16",
    title: "Quieter in the background, faster launches and lists",
    summary:
      "RMI does far less while it sits idle, and launching, importing and browsing servers wait on fewer steps. Coming from 1.2.0 you also get everything in 1.2.1, which is listed under All updates.",
    improved: [
      "Idle: presence checks, anti-AFK, auto-relaunch, auto-lock and the client watcher mostly sleep until there is something to do, and skip the heavy process scans when no Roblox is open.",
      "They still wake up for a launch, a crash, an unlock or a settings change, also after hours asleep: auto-relaunch and the watcher look again when a check lands at a bad moment, so a closed client is not forgotten.",
      "Launches: the sign-in ticket is fetched while RMI picks the server, with a fresh one if that search takes long, and each account needs fewer Windows checks.",
      "Accounts: a status change only redraws the accounts that changed.",
      "Discover: tabs load on first visit instead of all at once, and long server lists only re-sort when they need to.",
      "Importing from another account manager reads the old files at the same time and saves in fewer steps.",
      {
        text: "Devices: paired computers ask Tailscale less often, and the device list redraws less.",
        to: "devices",
      },
    ],
  },
  {
    version: "1.2.1",
    date: "2026-12-15",
    title: "Faster startup, snappier UI, and a full reliability pass",
    summary:
      "RMI opens straight into the app without waiting on update checks, parses 40% less code on boot, and lands over a hundred performance, reliability, and security fixes.",
    metrics: [
      {
        label: "Cold-boot update wait",
        before: "~770 ms (up to 10 s)",
        after: "0 ms (background)",
      },
      { label: "Startup UI bundle", before: "1,044 kB", after: "621 kB (-40%)" },
      { label: "Remote indicator bundle", before: "1,044 kB", after: "327 kB (-69%)" },
      { label: "Tray reopen refetches", before: "Burst on focus", after: "None (push sync)" },
      { label: "Batch launch scans (15 accts)", before: "~450 window scans", after: "1 per batch" },
      { label: "Remote H.264 conversion", before: "480 threads/s", after: "0 (pooled)" },
    ],
    added: [
      "Windows installer: optional ticked box on the setup welcome page to add RMI to Windows Security exclusions during install.",
    ],
    improved: [
      "Cold boot: update checks run quietly in the background and show the Restart to update bar when ready, startup queries run in parallel, and secondary tabs and dialogs load on demand.",
      "Reopening from the tray: tray menu rebuilds are diffed off the main thread and focusing the window no longer triggers redundant refreshes.",
      "Batch launches: install checks, GPU selection, idle tray cleanup, and vault saves run once per batch instead of per account, skipping a redundant session check.",
      "Accounts, Discover, and Tools: session checks, bulk cookie adds, headshots, Find Player, and batch account actions now run concurrently.",
      {
        text: "Remote access: pooled H.264 encoder threads and buffers, single-pass DXGI capture, and high-resolution Windows timing while streaming.",
        to: "devices",
      },
      "Background loops: watcher and idle timers no longer hold open handles on unrelated processes or poll when switched off.",
    ],
    fixed: [
      "Tightened Windows multi-instance mutex holder handoff and process snapshots so transient OS errors never drop the lock or lose track of running clients.",
      "Enforced vault-lock checks across secret copy and rotate actions, clipboard clear timers, friend Quick Log In, cached UI state, and log redaction.",
      "Fixed remote server bind races, stuck-key releases in view-only mode, account-sync deletion timestamps under clock skew, and off-screen window restore after monitor changes.",
      "Fixed edge cases across auto-relaunch, watcher reconnects, Discover server streams, imports, Grid Arrange layouts, and Settings saves.",
    ],
  },
  {
    version: "1.2.0",
    date: "2026-12-07",
    title: "Pick the graphics card, and updates you can see",
    summary:
      "Choose which graphics card your Roblox windows run on, and RMI now updates like a game launcher: it checks as it opens and shows you the update.",
    added: [
      {
        text: "Graphics card setting (Windows): pick which card the Roblox windows RMI opens run on. Windows already open keep theirs.",
        to: "client.gpu",
      },
      "RMI checks for updates as it opens and installs one on a progress screen, then opens again by itself.",
      "An update found while RMI is open shows a bar with Restart to update.",
    ],
    improved: [
      {
        text: "Dragging accounts and favorites to reorder them: the row lifts and follows the pointer while the others slide out of its way.",
        to: "accounts",
      },
      "Small look and feel touch-ups across the app.",
    ],
  },
  {
    version: "1.1.0",
    date: "2026-12-02",
    title: "Account sync, and moves into the same server",
    summary:
      "Keep your account list the same on your computers, and move a running account between them straight into the server it was playing in.",
    added: [
      {
        text: "Sync accounts with paired computers: add, edit or remove an account on one and the others follow within about 15 seconds. Off until you switch it on, on each computer. Saved passwords never leave the computer.",
        to: "remote.syncAccounts",
      },
    ],
    improved: [
      "Run here and Run on put the account back into the server it was playing in (the same game when Roblox hides the server), instead of its saved destination.",
      {
        text: "Run here and Run on work with account sync alone. Remote access is only needed to see the other computer's screen.",
        to: "devices",
      },
    ],
    fixed: [
      "Removing a pairing takes effect right away, also for a Run here or Run on still waiting on that computer.",
      "On macOS, RMI no longer risks a crash when a window or the screen encoder goes away mid-read.",
      "On Linux, Settings hides the remote access options Linux can't host, and says to install passt when running several accounts needs it.",
      "Importing from Roblox Account Manager trims oversized favorites and extra fields instead of failing, and no longer freezes the app while it reads.",
      "Many smaller fixes from a full review of the app: stricter link and file path checks, and a locked vault is respected in more places.",
    ],
  },
  {
    version: "1.0.4",
    date: "2026-11-25",
    title: "Run on another computer",
    summary:
      "Send a running account from this computer to one you paired, the other direction of Run here. Plus a round of fixes across the app.",
    added: [
      {
        text: "Run on: send one account or a selection to a computer you paired. This computer closes it while that one launches it. Both computers need this version.",
        to: "devices",
      },
    ],
    improved: [
      "A move that goes wrong now says what happened: which accounts stayed, which closed but did not start, and when the other computer needs an update first.",
      "Settings warns when two features are set to the same port, and tells you when a server could not start.",
      "Clearing recent games asks first.",
      "Adding accounts takes at most 200 at a time and an import file at most 5,000, with a clear message past that.",
    ],
  },
  {
    version: "1.0.3",
    date: "2026-11-17",
    title: "Updates install themselves",
    summary:
      "When you open RMI and a new version is out, it now installs it and restarts by itself, the way a game launcher does.",
    added: [
      {
        text: "Install updates automatically: on by default. RMI only updates when it opens, never in the middle of a session. Switch it off to install from Settings yourself.",
        to: "updates.install",
      },
    ],
    improved: [
      "Launch on login still launches your accounts when RMI updates itself on the way up, and never restarts an account that is already running.",
    ],
  },
  {
    version: "1.0.2",
    date: "2026-11-17",
    title: "Run here, and accounts that start with your computer",
    summary:
      "Move a running account from one of your computers to another with one click, and have RMI launch your accounts by itself when it starts on login.",
    added: [
      {
        text: "Run here: an account running on a computer you paired shows where it runs. Click Run here and that computer closes it while this one launches it. It works for one account, a selection, or everything on a computer from the Devices tab. Both computers need this version.",
        to: "devices",
      },
      {
        text: "Launch on login: name the accounts RMI should launch when it starts with your computer, each into its saved destination.",
        to: "startup.accounts",
      },
    ],
    improved: [
      "Computers you paired now tell each other which accounts they run in both directions, so one pairing is enough.",
    ],
  },
  {
    version: "1.0.1",
    date: "2026-11-16",
    title: "Fixes, and an easier friend remote",
    summary:
      "A full pass over the whole app found and fixed more than 90 problems. Friend remote is easier to set up, and its phone page shows more.",
    added: [
      {
        text: "Friend remote setup walks you through each step with links, then shows exactly what to send, with a Copy invite button.",
        to: "friend.enabled",
      },
      {
        text: "Your own login for the phone page: it sees every account and which computer each one runs on.",
        to: "friend.ownerUsername",
      },
      "The phone page fits about twice as many accounts on a screen, has a summary line, and says when an account is starting or runs on another computer.",
      "Computers you paired tell each other which accounts they run, so the phone page can name the computer.",
    ],
    improved: [
      "Settings that do nothing on your system are hidden or dimmed instead of looking like they work.",
      "Discover: Reserve and join blocks a second Play while it works, loading regions can be restarted, and missing thumbnails are retried.",
      "Play bar: server links, links with a language in them and ro.blox.com links now save and launch correctly.",
      "A saved cookie that belongs to another Roblox user is flagged instead of trusted.",
      "macOS: after an update, RMI explains how to give Accessibility access back.",
    ],
    fixed: [
      "Windows: all Roblox clients but one could close when the computer was under heavy load.",
      "Auto-reconnect: a disconnect skipped by the hourly limit is retried later, a crash after a rejoin is relaunched, and it works on Linux without passt.",
      "Changing the vault password asks for the system check first, like exporting does.",
      "A new vault no longer removes the backups of an older one, and recovery works for a damaged vault that opens without a password.",
      "Friend remote: the link survives a port change, and Tailscale Funnel is switched off when RMI can not use its port.",
      "Remote access: a finished file transfer no longer blocks the next one, and long file names in any language upload.",
      "Saved window positions are kept for minimized windows and ignored for a monitor that is gone.",
      "Anti-AFK works with a maximized window in front and stops when you come back.",
      "After installing an update, RMI opens its window instead of hiding in the tray.",
      "Many smaller fixes in Accounts, Grid Arrange, import, the tray menu and the texts.",
    ],
  },
  {
    version: "1.0.0",
    date: "2026-11-16",
    title: "Public release",
    summary:
      "RMI runs many Roblox accounts on one computer, from one encrypted vault. This is the first public release: open source, with installers for Windows, macOS and Linux. Here is what is in it.",
    added: [
      {
        text: "Home: press Play to launch the accounts you used last, and see every running client.",
        to: "home",
      },
      {
        text: "Accounts: your accounts in an encrypted vault, sorted into groups. Each account and group remembers where it plays.",
        to: "accounts",
      },
      {
        text: "Discover: search games, browse servers by players, ping and region, and keep favorites.",
        to: "discover",
      },
      {
        text: "Automation: a local API for your own scripts. Off until you enable it.",
        to: "automation.enabled",
      },
      {
        text: "Devices: see and control your other computers over Tailscale. Off until you switch it on.",
        to: "devices",
      },
      {
        text: "Friend remote: one link lets a friend disconnect and reconnect the accounts you pick.",
        to: "friend.enabled",
      },
      {
        text: "Auto-reconnect: a client that got disconnected rejoins without touching your mouse or keyboard.",
        to: "watcher.reconnect",
      },
      {
        text: "Anti-AFK keeps accounts in game while you are away.",
        to: "antiAfk.enabled",
      },
      "Grid Arrange tiles every Roblox window on a monitor, in the order you pick.",
      "Linux: launch, multiple clients and auto-reconnect through Sober.",
    ],
    improved: [
      {
        text: "File transfer in remote access is off until you turn it on.",
        to: "remote.files",
      },
      {
        text: "Letting a friend add accounts explains its limits: no 2-step verification, and Roblox checks where the login comes from.",
        to: "friend.canAdd",
      },
      "The tutorial explains friend remote in more detail, and you can skip it from any step.",
      "Friend remote shows when an account is in game on another computer, and has Select all and Clear all.",
      "Smoother remote access picture with H.264 video on Windows and macOS.",
    ],
  },
];
