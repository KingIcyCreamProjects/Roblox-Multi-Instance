import { registerMessages } from "../i18n";

export const addMessages = {
  "add.title": "Add accounts",
  "add.body": "Sessions go straight into the encrypted vault.",
  "add.tab.signin": "Sign in",
  "add.tab.cookies": "Paste cookies",
  "add.tab.pending": "Username:password",
  "add.tab.import": "Import",
  "add.signin.body":
    "A Roblox sign-in window opens. Sign in as usual, including 2-step verification; RMI saves the session when you are done.",
  "add.signin.hint": "Username (optional)",
  "add.signin.savePw": "Save password",
  "add.signin.pw": "Roblox password",
  "add.signin.pwNote":
    "Stored in the vault with the account after sign-in. Type it in the Roblox window too; Roblox Multi Instance never fills the form.",
  "add.signin.hintPlaceholder": "Shown in the sign-in window title",
  "add.signin.waiting": "Waiting for sign-in…",
  "add.signin.waitingBody": "Finish signing in in the Roblox window. This sheet can stay open.",
  "add.cookies.body": "One .ROBLOSECURITY cookie per line.",
  "add.cookies.placeholder": "_|WARNING:-DO-NOT-SHARE-THIS…",
  "add.pending.body":
    "One username:password per line. Each account is saved as not signed in; sign in to each one later.",
  "add.pending.placeholder": "username:password",
  "add.import.body": "Import accounts from another account manager's data folder.",
  "add.import.cta": "Choose folder",
  "add.cta": "Add accounts",
  "add.adding": "Adding…",
  "add.results": "Results",
  "add.res.none": "Nothing to add: every line was blank.",
  "add.res.line": "Line {n}",
  "add.res.added": "Added",
  "add.res.updated": "Updated",
  "add.res.invalid": "Not added",
  "add.res.skipped": "Skipped",
  "add.toast": "Added {n} accounts",
  "add.toast1": "Added 1 account",
  "add.toastBad": "{n} lines were not added",
  "add.toastBad1": "1 line was not added",
} as const;

registerMessages(addMessages);
