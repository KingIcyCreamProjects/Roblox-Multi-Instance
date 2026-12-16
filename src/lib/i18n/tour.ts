import { registerMessages } from "../i18n";

export const tourMessages = {
  "tour.step": "Step {n} of {total}",
  "tour.close": "Close tutorial",
  "tour.back": "Back",
  "tour.next": "Next",
  "tour.start": "Start playing",
  "tour.skip": "Skip the tutorial",
  "tour.welcome.title": "Welcome to RMI",
  "tour.welcome.sub": "Run several Roblox accounts at once, from one place.",
  "tour.welcome.vault": "Accounts stay on this computer",
  "tour.welcome.vaultD": "Saved in an encrypted vault on this computer.",
  "tour.welcome.play": "One Play bar",
  "tour.welcome.playD": "Pick where to go (game, server) and launch every selected account.",
  "tour.welcome.grid": "Grid Arrange",
  "tour.welcome.gridD": "Tiles all the Roblox windows on your monitor.",
  "tour.add.title": "Add your accounts",
  "tour.add.sub": "Pick how to get your first account in.",
  "tour.add.signIn": "Sign in with Roblox",
  "tour.add.signInD": "Opens the Roblox login. One account at a time.",
  "tour.add.import": "Import",
  "tour.add.importD": "From the data folder of Roblox Account Manager.",
  "tour.add.note": "You can add more anytime from Accounts.",
  "tour.pick.title": "Pick what you want",
  "tour.pick.sub": "Set it up your way. Nothing here is locked in.",
  "tour.pick.note": "Change any of these later in Settings.",
  "tour.pick.multi": "Run multiple Roblox at once",
  "tour.pick.multiD": "Lets more than one Roblox window run together.",
  "tour.pick.reconnect": "Auto-reconnect",
  "tour.pick.reconnectD": "Rejoins after a disconnect without touching your mouse.",
  "tour.pick.hide": "Hide usernames",
  "tour.pick.hideD": "For streaming or screenshots.",
  "tour.pick.startup": "Start on login",
  "tour.pick.startupD": "Opens RMI when you sign in to your computer.",
  "tour.pick.tray": "Keep running when closed",
  "tour.pick.trayD":
    "Closing the window leaves RMI running, with its icon in the tray or menu bar.",
  "tour.tabs.title": "Arrange your tabs",
  "tour.tabs.sub":
    "Put the pages you use most first. RMI opens on the first one, skipping Automation while it is off.",
  "tour.friend.title": "Let a friend restart their accounts",
  "tour.friend.sub":
    "Optional. One link lets a friend disconnect and reconnect the accounts you pick, for example when a client freezes while you are away.",
  "tour.friend.pick": "You choose the accounts",
  "tour.friend.pickD":
    "Only accounts you switch on can be touched. Nothing else on this computer is shared.",
  "tour.friend.browser": "Your friend only needs a browser",
  "tour.friend.browserD":
    "They open your link and log in with the username and password you give them. Nothing to install.",
  "tour.friend.off": "Off until you turn it on",
  "tour.friend.offD":
    "The link runs through your own free Tailscale account. Without the password only the login page loads.",
  "tour.friend.where": "Set it up in Settings",
  "tour.friend.whereD":
    "Settings > Friend remote walks you through it in a few minutes, whenever you want. Letting your friend add their own accounts is a separate switch there.",
  "tour.remote.title": "Use your other computers from here",
  "tour.remote.sub": "Optional. Skip this if you only use one PC.",
  "tour.remote.find": "The Devices tab",
  "tour.remote.findD":
    "Lists your computers on Tailscale. Pair once with a code, then connect to see and control the screen.",
  "tour.remote.safe": "Off until you switch it on",
  "tour.remote.safeD":
    "Each computer decides in Settings > Remote access, and shows a bar with Stop while it is controlled.",
  "tour.remote.safeD.linux":
    "This computer can view and control your others. Being controlled needs Windows or macOS.",
  "tour.perf.title": "Graphics and FPS",
  "tour.perf.sub": "Every Roblox starts light so many can run at once. Change it anytime.",
  "tour.perf.fps": "Frame rate",
  "tour.perf.fpsRoblox": "Roblox decides",
  "tour.perf.fpsCap": "Cap at {n} FPS",
  "tour.perf.gfx": "Graphics quality",
  "tour.perf.gfxRoblox": "Roblox decides",
  "tour.perf.gfxLevel": "Level {n}",
  "tour.perf.low": "Lightest",
  "tour.perf.high": "Best looking",
  "tour.perf.note": "Set a different FPS or graphics level per account in its side panel.",
  "tour.mac.title": "A heads-up about macOS",
  "tour.mac.sub": "Two Mac things worth knowing before you start.",
  "tour.mac.why":
    "RMI is free and open source, but it isn't signed by Apple, which costs a yearly fee. If macOS stopped RMI from opening, you're already past that part.",
  "tour.mac.axWhy":
    "Grid Arrange moves and resizes your Roblox windows. macOS only lets apps do that once you turn them on under Privacy & Security > Accessibility.",
  "tour.mac.ax": "Allow window control",
  "tour.mac.check": "Check again",
  "tour.mac.axOk": "Allowed. Grid Arrange can move your windows.",
  "tour.mac.axTodo":
    "Turn on Roblox Multi Instance in System Settings > Privacy & Security > Accessibility, then press Check again.",
  "tour.mac.update":
    "After each update macOS forgets this, even though RMI still shows as on. If Grid Arrange stops working, remove RMI from the list with the minus button and add it again.",
  "tour.def.title": "A heads-up about Windows Security",
  "tour.def.sub": "Defender may flag RMI. Here is why, and a quick fix.",
  "tour.def.why":
    "RMI is free and open source, but it is not code-signed. A signing certificate costs money every year. Defender's AI is wary of new unsigned apps that launch Roblox and handle login cookies. Anyone can read the code on GitHub.",
  "tour.def.add": "Add RMI to Windows Security",
  "tour.def.fine": "Asks for admin once. Adds the RMI folder ({dir}) as an exclusion.",
  "tour.def.fineNoDir": "Asks for admin once. Adds the RMI folder as an exclusion.",
  "tour.def.copyFail": "Could not copy. Select the command and copy it by hand.",
  "tour.def.show": "Show the command",
  "tour.def.copy": "Copy",
  "tour.def.copied": "Copied",
  "tour.def.pending": "Waiting for the admin prompt…",
  "tour.def.ok": "Added. Windows Security won't touch RMI's folder.",
  "tour.def.err": "Could not add the exclusion: {err}",
  "tour.def.fallback":
    "If Windows ever removes RMI: Windows Security, Protection history, click the RMI entry, Allow on device.",
} as const;

registerMessages(tourMessages);
