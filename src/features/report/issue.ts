import type { ProblemReport } from "@/lib/ipc";

const NEW = "https://github.com/KingIcyCreamProjects/Roblox-Multi-Instance/issues/new";
/** GitHub and some browsers stop reading a link not far above this. */
const URL_MAX = 7500;

/** The report as the text the owner reads and may change. */
export const reportText = (r: ProblemReport) =>
  [...r.info, ...(r.log.length ? ["", "Log:", ...r.log] : [])].join("\n");

/** The filled-in issue. Too long for a link: the oldest log lines (the ones after "Log:") go
 * first, then the end of the rest. */
export function issueUrl(what: string, text: string) {
  const first = what.trim().split("\n")[0]!;
  const title = first ? [...first].slice(0, 80).join("") : "RMI problem";
  const link = (lines: string[]) =>
    `${NEW}?${new URLSearchParams({
      title,
      // a longer fence than any inside keeps the text one block
      body: `${what.trim()}\n\n~~~~~~\n${lines.join("\n")}\n~~~~~~\n`,
    })}`;
  const lines = text.split("\n");
  let cut = false;
  while (link(lines).length > URL_MAX && lines.length > 1) {
    const log = lines.indexOf("Log:");
    lines.splice(log >= 0 && log + 1 < lines.length ? log + 1 : lines.length - 1, 1);
    cut = true;
  }
  return { url: link(lines), cut };
}
