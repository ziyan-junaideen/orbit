// SPDX-License-Identifier: MPL-2.0
import { savePhotoSetting, savedPhotoSettings } from "./photoSettings";

/**
 * A round blur that hides the bottom of a panorama. `size` is the angle from
 * one edge to the other in degrees. `logo` is the path of an image on top.
 */
export type Cover = { size: number; logo: string | null };

export const minCoverSize = 20;
export const maxCoverSize = 120;
/** Hides a hand holding the camera, in photos taken at arm's length. */
export const defaultCover: Cover = { size: 60, logo: null };

const storageName = "orbit.covers";

export function readCover(value: unknown): Cover | null {
  const { size, logo } = (value ?? {}) as Partial<Cover>;
  if (typeof size !== "number" || !(size >= minCoverSize && size <= maxCoverSize)) return null;
  return { size, logo: typeof logo === "string" ? logo : null };
}

/** Covers by the `fileKey` of their photos. */
export function savedCovers() {
  return savedPhotoSettings(storageName, readCover);
}

export function saveCover(key: string, cover: Cover | null) {
  savePhotoSetting(storageName, readCover, [key], cover);
}

export function coverLabel({ size, logo }: Cover) {
  return logo ? `the logo ${logo.split("/").pop()} on a blur ${size}° wide` : `a blur ${size}° wide`;
}
