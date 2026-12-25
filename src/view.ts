// SPDX-License-Identifier: MPL-2.0
export const aspects = { "16:9": 16 / 9, "1:1": 1, "9:16": 9 / 16 };
export type Aspect = keyof typeof aspects;

/** The part of a panorama inside the frame, in degrees. `fov` is vertical. */
export type FlatView = { yaw: number; pitch: number; fov: number; aspect: Aspect };
export type SavedView = { output: string; width: number; height: number };

/** Size of the saved photo. Keep in step with `FlatView::size` in Rust. */
export function outputSize(panoramaWidth: number, fov: number, aspect: Aspect): [number, number] {
  const height = panoramaWidth / Math.PI * Math.tan(fov * Math.PI / 360);
  return [Math.round(height * aspects[aspect]), Math.round(height)];
}
