import { registerMessages } from "../i18n";

export const reportMessages = {
  "rep.title": "Send a problem",
  "rep.sub":
    "This opens a new issue on RMI's GitHub page, where everybody can read it. You post it yourself, with your own GitHub account.",
  "rep.what": "What went wrong?",
  "rep.what.ph": "What did you do, what did you expect, and what happened instead?",
  "rep.with": "What goes along",
  "rep.with.d":
    "Names, cookies, links, addresses and folders are taken out. Read it, and change or delete what you like.",
  "rep.locked": "RMI is locked, so its log stays out. Unlock it first to send that too.",
  "rep.loading": "Collecting the details",
  "rep.open": "Open GitHub",
  "rep.copy": "Copy the text",
  "rep.copied": "Copied",
  "rep.cut": "The text is too long for a link: GitHub gets the newest lines. Copy has it all.",
  "rep.crash": "RMI crashed last time. Do you want to send what happened?",
  "rep.crash.yes": "Look at it",
  "rep.crash.no": "No thanks",
  "rep.back": "Version {bad} did not start here, so RMI put {now} back. Nothing of yours was lost.",
  "rep.back.ok": "OK",
} as const;

registerMessages(reportMessages);
