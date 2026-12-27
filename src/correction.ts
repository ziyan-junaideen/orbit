// SPDX-License-Identifier: MPL-2.0
import { savePhotoSetting, savedPhotoSettings } from "./photoSettings";

/** A manual front and horizon in degrees, on top of automatic levelling. */
export type Correction = { heading: number; tilt: number; roll: number };

const storageName = "orbit.corrections";

function readCorrection(value: unknown): Correction | null {
  const { heading, tilt, roll } = (value ?? {}) as Partial<Correction>;
  return Number.isFinite(heading) && Number.isFinite(tilt) && Number.isFinite(roll)
    ? { heading, tilt, roll } as Correction : null;
}

/** Corrections by the `fileKey` of their photos. */
export function savedCorrections() {
  return savedPhotoSettings(storageName, readCorrection);
}

export function saveCorrection(key: string, correction: Correction | null) {
  savePhotoSetting(storageName, readCorrection, [key], correction);
}
