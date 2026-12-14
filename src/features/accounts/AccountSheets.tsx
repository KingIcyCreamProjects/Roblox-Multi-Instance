import { ImportSheet } from "@/features/import/ImportSheet";
import { ToolsSheet } from "@/features/tools/ToolsSheet";
import { AddSheet } from "./AddSheet";

/** Shared account sheets helper for screen tests (production Shell lazy-loads each sheet on first open). */
export function AccountSheets() {
  return (
    <>
      <AddSheet />
      <ImportSheet />
      <ToolsSheet />
    </>
  );
}
