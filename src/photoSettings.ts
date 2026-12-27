// SPDX-License-Identifier: MPL-2.0

/** Settings by the `fileKey` of their photos. `read` returns null if invalid. */
export function savedPhotoSettings<T>(storageName: string, read: (value: unknown) => T | null): Map<string, T> {
  const settings = new Map<string, T>();
  try {
    const saved: Record<string, unknown> = JSON.parse(localStorage.getItem(storageName) ?? "{}");
    for (const [key, value] of Object.entries(saved)) {
      const setting = read(value);
      if (setting) settings.set(key, setting);
    }
  } catch { /* Orbit works without webview storage. */ }
  return settings;
}

export function savePhotoSetting<T>(storageName: string, read: (value: unknown) => T | null, keys: string[], setting: T | null) {
  // Read again, as another Orbit window may have saved other photos.
  const saved = savedPhotoSettings(storageName, read);
  for (const key of keys) {
    if (setting) saved.set(key, setting);
    else saved.delete(key);
  }
  try {
    localStorage.setItem(storageName, JSON.stringify(Object.fromEntries(saved)));
  } catch { /* Keep it for this session. */ }
}
