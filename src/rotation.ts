// SPDX-License-Identifier: MPL-2.0
import { Euler, MathUtils, Quaternion, Vector3 } from "three";
import type { Correction } from "./correction";

const up = new Vector3(0, 1, 0);

/**
 * Rotates a direction in the corrected panorama into the levelled one, with
 * the front at -z. Keep in step with `Correction::level_direction` in Rust.
 */
export function rotation({ heading, tilt, roll }: Correction) {
  return new Quaternion().setFromEuler(new Euler(
    MathUtils.degToRad(tilt), MathUtils.degToRad(-heading), MathUtils.degToRad(roll), "YXZ",
  ));
}

/**
 * Turns the front to a heading in the corrected panorama. Tilt and roll act
 * around the front, so they change with it to leave the horizon in place.
 */
export function turnFront(correction: Correction, yaw: number): Correction {
  const turned = rotation(correction).multiply(new Quaternion().setFromAxisAngle(up, MathUtils.degToRad(-yaw)));
  const { x, y, z } = new Euler().setFromQuaternion(turned, "YXZ");
  // Match the precision of the controls. Adding zero avoids a negative zero.
  const degrees = (angle: number) => Math.round(MathUtils.radToDeg(angle) * 10) / 10 + 0;
  return { heading: degrees(-y), tilt: degrees(x), roll: degrees(z) };
}
