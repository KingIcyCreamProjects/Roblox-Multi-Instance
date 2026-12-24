import { coreMessages, t, type MsgKey } from "./i18n";

test("t fills each placeholder once and never reads a value as a replacement pattern", () => {
  expect(t("launch.ok", { name: "a$&b", game: "Money $$$ Tycoon" })).toBe(
    "Launched a$&b into Money $$$ Tycoon",
  );
  // a value that looks like a placeholder is not substituted again
  expect(t("launch.failed", { name: "{why}", why: "boom" })).toBe("{why}: boom");
});

test("lazy i18n slices are disjoint and register every message on demand", async () => {
  const mods = await Promise.all([
    import("./i18n/accounts").then((m) => ["accounts", m.accountsMessages] as const),
    import("./i18n/add").then((m) => ["add", m.addMessages] as const),
    import("./i18n/automation").then((m) => ["automation", m.automationMessages] as const),
    import("./i18n/devices").then((m) => ["devices", m.devicesMessages] as const),
    import("./i18n/discover").then((m) => ["discover", m.discoverMessages] as const),
    import("./i18n/grid").then((m) => ["grid", m.gridMessages] as const),
    import("./i18n/history").then((m) => ["history", m.historyMessages] as const),
    import("./i18n/import").then((m) => ["import", m.importMessages] as const),
    import("./i18n/presets").then((m) => ["presets", m.presetsMessages] as const),
    import("./i18n/report").then((m) => ["report", m.reportMessages] as const),
    import("./i18n/settings").then((m) => ["settings", m.settingsMessages] as const),
    import("./i18n/tools").then((m) => ["tools", m.toolsMessages] as const),
    import("./i18n/tour").then((m) => ["tour", m.tourMessages] as const),
    import("./i18n/wall").then((m) => ["wall", m.wallMessages] as const),
  ]);

  const seen = new Map<string, string>();
  for (const k of Object.keys(coreMessages)) seen.set(k, "core");

  for (const [name, slice] of mods) {
    for (const [k, v] of Object.entries(slice)) {
      expect(seen.has(k), `duplicate i18n key ${k} in ${name} and ${seen.get(k)}`).toBe(false);
      seen.set(k, name);
      expect(t(k as MsgKey)).toBe(v);
    }
  }
  expect(seen.size).toBe(1553);
});
