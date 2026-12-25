// SPDX-License-Identifier: MPL-2.0

/** A manual front and horizon in degrees, on top of automatic levelling. */
export type Correction = { heading: number; tilt: number; roll: number };

const storageName = "orbit.corrections";

/** Recognizes a photo on the camera and in copies of it, in any folder. */
export function correctionKey(photo: { name: string; size: number }) {
  return `${photo.name}|${photo.size}`;
}

export function savedCorrections(): Map<string, Correction> {
  const corrections = new Map<string, Correction>();
  try {
    const saved: Record<string, Partial<Correction> | null> = JSON.parse(localStorage.getItem(storageName) ?? "{}");
    for (const [key, value] of Object.entries(saved)) {
      const { heading, tilt, roll } = value ?? {};
      if (Number.isFinite(heading) && Number.isFinite(tilt) && Number.isFinite(roll)) {
        corrections.set(key, { heading, tilt, roll } as Correction);
      }
    }
  } catch { /* Orbit works without webview storage. */ }
  return corrections;
}

export function saveCorrection(key: string, correction: Correction | null) {
  // Read again, as another Orbit window may have saved other photos.
  const saved = savedCorrections();
  if (correction) saved.set(key, correction);
  else saved.delete(key);
  try {
    localStorage.setItem(storageName, JSON.stringify(Object.fromEntries(saved)));
  } catch { /* Keep it for this session. */ }
}
