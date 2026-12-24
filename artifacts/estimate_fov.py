#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Score trial field-of-view values for a set of legacy INSP photos."""

import argparse
from pathlib import Path

import cv2
import numpy as np

from convert_insp import Calibration, Stitcher


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path, help="Folder of INSP photos from one calibrated camera")
    parser.add_argument("--min-fov", type=int, default=192)
    parser.add_argument("--max-fov", type=int, default=210)
    parser.add_argument("--step", type=int, default=2)
    parser.add_argument("--samples", type=int, default=9, help="Maximum number of images to sample evenly")
    args = parser.parse_args()
    if not args.folder.is_dir():
        parser.error("Input must be an existing folder")
    if not 185 <= args.min_fov <= args.max_fov <= 220 or args.step < 1 or args.samples < 1:
        parser.error("Provide a valid field-of-view range, step and sample count")

    files = sorted(path for path in args.folder.iterdir() if path.is_file() and not path.name.startswith('.') and path.suffix.lower() == '.insp')
    if not files:
        parser.error("No INSP photos found")
    indices = np.linspace(0, len(files) - 1, min(args.samples, len(files)), dtype=int)
    samples = [(files[index], Calibration.read(files[index])) for index in indices]
    calibration = samples[0][1]
    if any(value != calibration for _, value in samples):
        parser.error("Sample photos must share the same lens calibration")

    alpha = np.linspace(-np.pi, np.pi, 1440, endpoint=False, dtype=np.float32)[None, :]
    beta = np.deg2rad(np.linspace(-3, 3, 25, dtype=np.float32))[:, None]
    candidates = list(range(args.min_fov, args.max_fov + 1, args.step))
    maps = {fov: Stitcher(calibration, 2, fov).lens_maps(alpha, beta) for fov in candidates}
    scores = {fov: [] for fov in candidates}
    cv2.setNumThreads(4)
    for path, _ in samples:
        image = cv2.imread(str(path), cv2.IMREAD_COLOR)
        if image is None:
            parser.error(f"Could not decode {path.name}")
        for fov in candidates:
            a, b = [cv2.cvtColor(cv2.remap(image, *mapping, cv2.INTER_LINEAR), cv2.COLOR_BGR2GRAY).astype(np.float32) for mapping in maps[fov]]
            ga, gb = (cv2.Sobel(strip, cv2.CV_32F, 1, 0) for strip in (a, b))
            # Correlation of horizontal gradients reduces the influence of exposure differences.
            scores[fov].append(np.sum(ga * gb) / np.sqrt(np.sum(ga ** 2) * np.sum(gb ** 2) + 1e-6))

    print("FOV  Median   Mean")
    for fov, values in scores.items():
        print(f"{fov:3d}  {np.median(values):.4f}  {np.mean(values):.4f}")
    best = max(scores, key=lambda fov: np.mean(scores[fov]))
    print(f"Highest mean overlap correlation: {best}°. Verify seams visually before export.")


if __name__ == "__main__":
    main()
