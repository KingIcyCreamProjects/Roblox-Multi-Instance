import { registerMessages } from "../i18n";

export const historyMessages = {
  "history.week": "played in the last 7 days",
  "history.none": "Not played in the last 7 days.",
  "history.day": "{day}: {time}",
  "history.dayDrops": "{day}: {time}, dropped {n}×",
  "history.idle": "Kicked for idling and put right back {n}×",
  "history.drops": "Drops",
  "history.all": "Show all {n}",
  "history.less": "Show fewer",
  "history.back": "back after {time}",
  "history.away": "not back",
  "history.sec": "{s} s",
  "history.why.idle": "Idle for 20 minutes",
  "history.why.connection": "Connection lost",
  "history.why.elsewhere": "Used on another device",
  "history.why.server": "Kicked, or the server closed",
  "history.why.rule": "Closed by a watcher rule",
  "history.why.unknown": "Roblox gave no reason",
  "recap.title": "Your last week",
  "recap.close": "Close recap",
  "recap.total": "played by all accounts",
  "recap.more": "{time} more than the week before",
  "recap.less": "{time} less than the week before",
  "recap.same": "As much as the week before",
  "recap.dropped": "Dropped {n}×",
  "recap.clean": "Never dropped",
} as const;

registerMessages(historyMessages);
