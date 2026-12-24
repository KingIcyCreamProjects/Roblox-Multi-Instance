import { registerMessages } from "../i18n";

export const wallMessages = {
  "wall.title": "Wall",
  "wall.desc": "Every running client, live. Click one to bring it to the front.",
  "wall.empty": "No client is running",
  "wall.empty.d": "Play an account and its live picture shows up here.",
  "wall.empty.go": "Go to Accounts",
  "wall.unknown": "Not one of your accounts",
  "wall.running": "Running",
  "wall.check": "Waits at the bot check",
  "wall.lost": "Disconnected",
  "wall.front": "In front",
  "wall.quiet": "Quiet",
  "wall.quiet.d": "Quiet AFK: no sound. It runs at full while you see it here.",
  "wall.away": "Minimized. Click to bring it back.",
  "wall.private": "Privacy mode is on, so the pictures are hidden.",
  "wall.old.windows": "This Windows is too old for live pictures. A click still works.",
  "wall.old.macos": "Live pictures need macOS 12.3 or newer. A click still works.",
  "wall.wayland":
    "A window that runs on Wayland itself shows to no other program, so its picture stays empty.",
  "wall.allow": "macOS asks you before RMI may see other windows. RMI only looks at Roblox.",
  "wall.allow.go": "Allow pictures",
  "wall.allowed": "Switch on RMI in the Screen Recording list, then restart RMI.",
  "wall.allowed.go": "Open the list",
} as const;

registerMessages(wallMessages);
