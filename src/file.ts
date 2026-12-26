// SPDX-License-Identifier: MPL-2.0

/**
 * Recognizes a file on the camera and in copies of it, in any folder. Cameras
 * reuse filenames, for example after a clock reset, so the name isn't enough.
 */
export function fileKey(file: { name: string; size: number }) {
  return `${file.name}|${file.size}`;
}

export function sizeLabel(size: number) {
  const megabytes = size / (1024 * 1024);
  return megabytes >= 1024 ? `${(megabytes / 1024).toFixed(1)} GB`
    : megabytes >= 1 ? `${megabytes.toFixed(1)} MB`
    : `${Math.max(1, Math.round(size / 1024))} KB`;
}
