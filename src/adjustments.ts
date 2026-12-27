// SPDX-License-Identifier: MPL-2.0
import { savePhotoSetting, savedPhotoSettings } from "./photoSettings";

/**
 * Changes to the tones and colours of a photo. `exposure` is in stops. The
 * others go from -100 to 100, towards more contrast, warmer and more magenta.
 */
export type Adjustments = { exposure: number; contrast: number; temperature: number; tint: number };

export const adjustmentLimits: Adjustments = { exposure: 3, contrast: 100, temperature: 100, tint: 100 };
export const unadjusted: Adjustments = { exposure: 0, contrast: 0, temperature: 0, tint: 0 };

const names = Object.keys(unadjusted) as (keyof Adjustments)[];
const storageName = "orbit.adjustments";

function readAdjustments(value: unknown): Adjustments | null {
  const saved = (value ?? {}) as Adjustments;
  if (!names.every(name => Math.abs(saved[name]) <= adjustmentLimits[name])) return null;
  const { exposure, contrast, temperature, tint } = saved;
  return { exposure, contrast, temperature, tint };
}

export function sameAdjustments(a: Adjustments | null, b: Adjustments | null) {
  return names.every(name => (a ?? unadjusted)[name] === (b ?? unadjusted)[name]);
}

/** Adjustments by the `fileKey` of their photos. */
export function savedAdjustments() {
  return savedPhotoSettings(storageName, readAdjustments);
}

export function saveAdjustments(keys: string[], adjustments: Adjustments | null) {
  savePhotoSetting(storageName, readAdjustments, keys, adjustments);
}

const toLinear = (level: number) => level <= 0.04045 ? level / 12.92 : ((level + 0.055) / 1.055) ** 2.4;
const fromLinear = (light: number) => light <= 0.0031308 ? light * 12.92 : 1.055 * light ** (1 / 2.4) - 0.055;

/**
 * The new red, green and blue for every level, as RGBA pixels. Keep in step
 * with `src-tauri/src/stitching/adjustments.rs`, which explains the maths and
 * applies the same curves in exports.
 */
export function curves({ exposure, contrast, temperature, tint }: Adjustments) {
  const warmth = temperature / 100 * 0.75;
  const balance = [2 ** warmth, 2 ** (-tint / 100 * 0.5), 2 ** -warmth];
  const brightness = 0.2126 * balance[0] + 0.7152 * balance[1] + 0.0722 * balance[2];
  const output = new Uint8Array(256 * 4).fill(255);
  for (let channel = 0; channel < 3; channel++) {
    const gain = 2 ** exposure * balance[channel] / brightness;
    for (let level = 0; level < 256; level++) {
      const light = toLinear(level / 255);
      const tone = fromLinear(gain * light / (1 + (gain - 1) * light));
      const curve = tone * tone * (3 - 2 * tone);
      output[level * 4 + channel] = Math.round((tone + contrast / 100 * (curve - tone)) * 255);
    }
  }
  return output;
}
