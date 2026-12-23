import { registerMessages } from "../i18n";

export const devicesMessages = {
  "dev.title": "Devices",
  "dev.desc": "Your other computers on Tailscale. Pair once, then see and control them from here.",
  "dev.refresh": "Refresh",
  "dev.loading": "Looking for your computers…",
  "dev.tsIntro":
    "Devices finds your computers through Tailscale, a free private network. Set it up on this computer and on the others.",
  "dev.empty": "No other computers yet",
  "dev.empty.d":
    "Install RMI on your other computer, sign in to the same Tailscale, then switch on Remote access there.",
  "dev.offline": "Offline",
  "dev.checking": "Online · Checking for RMI…",
  "dev.noRmi": "Online · Remote access and account sync are off, or RMI is not running",
  "dev.cantHost": "Online · Can't be controlled from RMI",
  "dev.paired": "Online · Paired",
  "dev.pairedSync": "Online · Paired · Account sync only, no screen",
  "dev.inUse": "Online · Paired · In use",
  "dev.unpaired": "Online · Ready to pair",
  "dev.pair": "Pair",
  "dev.pairing": "Pairing…",
  "dev.connect": "Connect",
  "dev.connectNamed": "Connect to {name}",
  "dev.connecting": "Connecting…",
  "dev.remove": "Remove",
  "dev.removeNamed": "Remove {name}",
  "dev.removeAsk": "Remove {name}? Connecting again needs a new pairing code from it.",
  "dev.removedThere": "Pairing was removed on {name}. Pair again.",
  "dev.pairTitle": "Pair with {name}",
  "dev.pairedTitle": "Paired with {name}",
  "dev.pairedDesc": "You won't need a code for it again. Connect now, or later from Devices.",
  "dev.done": "Done",
  "dev.pairDesc":
    "On that computer, open Settings > Automation > Remote access and choose Show pairing code. Type the code here.",
  "dev.code": "Pairing code",
  "dev.codePlaceholder": "ABCD 2345",
  "dev.hint":
    "Missing a computer? Switch on Remote access or account sync in its Settings, then Refresh.",
  "dev.sessionTitle": "Remote session with {name}",
  "dev.viewerMissing":
    "The remote viewer is missing from this build of RMI. Update RMI and try again.",
  "dev.previewOnly":
    "This browser preview does not connect to other computers. Open RMI to connect.",
} as const;

registerMessages(devicesMessages);
