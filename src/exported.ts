// SPDX-License-Identifier: MPL-2.0

/**
 * The latest export of a file. This is a record of what Orbit did, so it
 * remains when the output is moved or deleted.
 */
export type ExportRecord = { output: string; date: number };

const prefix = "orbit.exported|";

/** Exports by the `fileKey` of their originals. */
export function savedExports(): Map<string, ExportRecord> {
  const records = new Map<string, ExportRecord>();
  try {
    for (const name of Object.keys(localStorage)) {
      if (!name.startsWith(prefix)) continue;
      try {
        const { output, date } = JSON.parse(localStorage.getItem(name) ?? "{}") as Partial<ExportRecord>;
        if (typeof output === "string" && Number.isFinite(date)) {
          records.set(name.slice(prefix.length), { output, date } as ExportRecord);
        }
      } catch { /* Ignore a damaged record and keep the others. */ }
    }
  } catch { /* Orbit works without webview storage. */ }
  return records;
}

export function saveExport(key: string, record: ExportRecord) {
  // One item per file, so that windows exporting at the same time don't
  // overwrite each other's records.
  try {
    localStorage.setItem(prefix + key, JSON.stringify(record));
  } catch { /* Keep it for this session. */ }
}
