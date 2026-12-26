// SPDX-License-Identifier: MPL-2.0

/**
 * Recognizes a file on the camera and in copies of it, in any folder. Cameras
 * reuse filenames, for example after a clock reset, so the name isn't enough.
 */
export function fileKey(file: { name: string; size: number }) {
  return `${file.name}|${file.size}`;
}
