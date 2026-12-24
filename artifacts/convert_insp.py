#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Reference stitcher for legacy Insta360 ONE dual-fisheye INSP photos."""

import argparse
from dataclasses import dataclass
import ctypes
import os
from pathlib import Path
import re
import tempfile

import cv2
import numpy as np
from PIL import Image


@dataclass(frozen=True)
class Calibration:
    left_radius: float
    left_x: float
    left_y: float
    right_radius: float
    right_x: float
    right_y: float
    width: int
    height: int

    @classmethod
    def read(cls, path: Path) -> "Calibration":
        with path.open("rb") as file:
            file.seek(max(0, path.stat().st_size - 100_000))
            trailer = file.read()
        match = re.search(rb"n2_[\d._-]+", trailer)
        if not match:
            raise ValueError(f"Legacy n2 lens calibration not found in {path.name}")
        values = [float(value) for value in match.group().decode().split("_")[1:]]
        if len(values) < 14:
            raise ValueError(f"Incomplete lens calibration in {path.name}")
        width, height = int(values[12]), int(values[13])
        if width != 2 * height or min(width, height) <= 0:
            raise ValueError(f"Unsupported source dimensions in {path.name}")
        if min(values[0], values[6]) <= 0:
            raise ValueError(f"Invalid lens radius in {path.name}")
        return cls(*values[:3], *values[6:9], width, height)


class Stitcher:
    """Remap both fisheye views and correct the overlap using optical flow."""

    strip_width = 2048
    strip_height = 97
    strip_angle = np.deg2rad(7)
    seam_angle = np.deg2rad(5.7)
    blend_angle = np.deg2rad(1.8)

    def __init__(self, calibration: Calibration, width: int, fov: float):
        self.calibration = calibration
        self.width = width
        self.height = width // 2
        self.focal = calibration.height / 2 / np.deg2rad(fov / 2)
        self.mean_radius = (calibration.left_radius + calibration.right_radius) / 2

        strip_alpha = (np.arange(self.strip_width, dtype=np.float32) / self.strip_width * 2 * np.pi - np.pi)[None, :]
        strip_beta = np.linspace(-self.strip_angle, self.strip_angle, self.strip_height, dtype=np.float32)[:, None]
        self.strip_maps = self.lens_maps(strip_alpha, strip_beta)
        self.prepare_projection()

    def lens_maps(self, alpha, beta):
        # Coordinates follow the circular seam around the shared lens boundary.
        x = np.cos(beta) * np.cos(alpha)
        y = np.cos(beta) * np.sin(alpha)
        z = np.sin(beta)

        def project(radius, center_x, center_y, sign):
            angle = np.arccos(np.clip(z * sign, -1, 1))
            radial = angle * self.focal * radius / self.mean_radius
            scale = radial / np.maximum(np.hypot(x, y), 1e-8)
            return (
                (center_x - sign * y * scale).astype(np.float32),
                (center_y - x * scale).astype(np.float32),
            )

        cal = self.calibration
        # The two raw lenses have opposite orientations on this camera family.
        return (
            project(cal.left_radius, cal.left_x, cal.left_y, -1),
            project(cal.right_radius, cal.right_x, cal.right_y, 1),
        )

    def prepare_projection(self):
        longitude = (np.arange(self.width, dtype=np.float32) + 0.5) / self.width * (2 * np.pi) - np.pi
        latitude = np.pi / 2 - (np.arange(self.height, dtype=np.float32) + 0.5) / self.height * np.pi
        x = np.cos(latitude[:, None]) * np.sin(longitude[None, :])
        y = np.broadcast_to(np.sin(latitude[:, None]), x.shape)
        z = np.cos(latitude[:, None]) * np.cos(longitude[None, :])
        alpha = np.arctan2(y, x)
        beta = np.arcsin(np.clip(z, -1, 1))
        left, right = self.lens_maps(alpha, beta)

        self.seam = np.flatnonzero(np.abs(beta.ravel()) < self.seam_angle)
        self.alpha = alpha.ravel()[self.seam]
        self.beta = beta.ravel()[self.seam]
        self.strip_x = ((self.alpha + np.pi) / (2 * np.pi) * self.strip_width).astype(np.float32)
        self.strip_y = ((self.beta + self.strip_angle) / (2 * self.strip_angle) * (self.strip_height - 1)).astype(np.float32)
        blend = np.clip((self.beta / self.blend_angle + 1) * 0.5, 0, 1)
        self.blend = blend * blend * (3 - 2 * blend)
        self.base = tuple(np.where(beta < 0, ll, rr).astype(np.float32) for ll, rr in zip(left, right))

    def seam_displacement(self, image):
        strips = [cv2.cvtColor(cv2.remap(image, *mapping, cv2.INTER_LINEAR), cv2.COLOR_BGR2GRAY) for mapping in self.strip_maps]
        # The seam is circular, so padding wraps its horizontal edges.
        pads = [cv2.copyMakeBorder(strip, 0, 0, 48, 48, cv2.BORDER_WRAP) for strip in strips]
        dis = cv2.DISOpticalFlow_create(cv2.DISOPTICAL_FLOW_PRESET_MEDIUM)
        forward = dis.calc(pads[0], pads[1], None)[:, 48:-48]
        backward = dis.calc(pads[1], pads[0], None)[:, 48:-48]
        flow = np.clip(cv2.GaussianBlur((forward - backward) * 0.5, (0, 0), 2.0), -18, 18)

        dx = np.empty(len(self.strip_x), np.float32)
        dy = np.empty_like(dx)
        # OpenCV remap has a 32767-pixel axis limit, including flattened maps.
        for start in range(0, len(dx), 24000):
            end = min(start + 24000, len(dx))
            displacement = cv2.remap(
                flow, self.strip_x[start:end, None], self.strip_y[start:end, None],
                cv2.INTER_LINEAR, borderMode=cv2.BORDER_WRAP,
            )[:, 0]
            dx[start:end], dy[start:end] = displacement[:, 0], displacement[:, 1]
        fade = np.clip(1 - np.abs(self.beta) / self.seam_angle, 0, 1)
        return (
            dx * 2 * np.pi / self.strip_width * fade,
            dy * 2 * self.strip_angle / (self.strip_height - 1) * fade,
        )

    def render(self, image, optical_flow=True):
        if image.shape[:2] != (self.calibration.height, self.calibration.width):
            raise ValueError("Source image dimensions do not match lens calibration")
        out = cv2.remap(image, *self.base, cv2.INTER_CUBIC)
        da, db = self.seam_displacement(image) if optical_flow else (0, 0)
        left = self.lens_maps(self.alpha - da * self.blend, self.beta - db * self.blend)[0]
        right = self.lens_maps(self.alpha + da * (1 - self.blend), self.beta + db * (1 - self.blend))[1]
        pixels = out.reshape(-1, 3)
        for start in range(0, len(self.seam), 24000):
            end = min(start + 24000, len(self.seam))
            samples = [
                cv2.remap(image, mapping[0][start:end, None], mapping[1][start:end, None], cv2.INTER_CUBIC)[:, 0].astype(np.float32)
                for mapping in (left, right)
            ]
            weight = self.blend[start:end, None]
            pixels[self.seam[start:end]] = np.clip(samples[0] * (1 - weight) + samples[1] * weight, 0, 255).astype(np.uint8)
        return out


def panorama_metadata(width: int, height: int) -> bytes:
    values = {
        "UsePanoramaViewer": "True",
        "ProjectionType": "equirectangular",
        "CroppedAreaImageWidthPixels": str(width),
        "CroppedAreaImageHeightPixels": str(height),
        "FullPanoWidthPixels": str(width),
        "FullPanoHeightPixels": str(height),
        "CroppedAreaLeftPixels": "0",
        "CroppedAreaTopPixels": "0",
        "CaptureSoftware": "Insta360",
        "StitchingSoftware": "Orbit prototype",
    }
    attributes = " ".join(f'GPano:{key}="{value}"' for key, value in values.items())
    return (
        '<x:xmpmeta xmlns:x="adobe:ns:meta/">'
        '<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">'
        '<rdf:Description rdf:about="" xmlns:GPano="http://ns.google.com/photos/1.0/panorama/" '
        f'{attributes}/></rdf:RDF></x:xmpmeta>'
    ).encode()


def rename_without_overwriting(source: Path, destination: Path) -> None:
    # Linux renameat2 protects existing exports, including concurrent conversions.
    libc = ctypes.CDLL(None, use_errno=True)
    rename = libc.renameat2
    rename.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
    rename.restype = ctypes.c_int
    if rename(-100, os.fsencode(source), -100, os.fsencode(destination), 1) != 0:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error), destination)


def convert(path: Path, destination: Path, stitcher: Stitcher, optical_flow: bool):
    if destination.exists():
        raise FileExistsError(destination)
    with Image.open(path) as source:
        exif = source.getexif()
        exif[274] = 1
        exif[270] = path.stem
        exif[305] = "Orbit prototype"
        exif_ifd = exif.get_ifd(34665)
        exif_ifd[40962] = stitcher.width
        exif_ifd[40963] = stitcher.height
        image = cv2.cvtColor(np.array(source.convert("RGB")), cv2.COLOR_RGB2BGR)
        result = stitcher.render(image, optical_flow)
        photo = Image.fromarray(cv2.cvtColor(result, cv2.COLOR_BGR2RGB))
        with tempfile.NamedTemporaryFile(suffix=".jpg", dir=destination.parent, delete=False) as handle:
            temp = Path(handle.name)
        try:
            photo.save(temp, format="JPEG", quality=95, subsampling=0, exif=exif.tobytes(), xmp=panorama_metadata(stitcher.width, stitcher.height))
            with Image.open(temp) as check:
                check.verify()
            stat = path.stat()
            os.utime(temp, (stat.st_atime, stat.st_mtime))
            rename_without_overwriting(temp, destination)
        finally:
            temp.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path, help="INSP photo or folder of INSP photos")
    parser.add_argument("output", type=Path, help="Directory for converted JPEG photos")
    parser.add_argument("--width", type=int, help="Output panorama width (default: source width)")
    parser.add_argument("--fov", type=float, default=202, help="Effective lens field of view in degrees (prototype default: 202)")
    parser.add_argument("--no-flow", action="store_true", help="Disable seam optical flow for comparison or faster conversion")
    args = parser.parse_args()
    if args.width is not None and (args.width < 2 or args.width % 2 or args.width > 16384):
        parser.error("--width must be an even number from 2 to 16384")
    if not 185 <= args.fov <= 220:
        parser.error("--fov must be between 185 and 220 degrees")
    if args.input.is_dir():
        files = sorted(path for path in args.input.iterdir() if path.is_file() and not path.name.startswith('.') and path.suffix.lower() == '.insp')
    elif args.input.is_file() and args.input.suffix.lower() == '.insp':
        files = [args.input]
    else:
        parser.error("Input must be an INSP photo or an existing folder")
    if not files:
        parser.error("No INSP photos found")

    args.output.mkdir(parents=True, exist_ok=True)
    cv2.setNumThreads(4)
    previous_calibration = stitcher = None
    failures = 0
    for index, path in enumerate(files, 1):
        try:
            calibration = Calibration.read(path)
            if calibration != previous_calibration:
                stitcher = Stitcher(calibration, args.width or calibration.width, args.fov)
                previous_calibration = calibration
            destination = args.output / (path.stem + '.jpg')
            convert(path, destination, stitcher, not args.no_flow)
            print(f"{index}/{len(files)} {destination.name}", flush=True)
        except (OSError, ValueError, cv2.error) as error:
            failures += 1
            print(f"{index}/{len(files)} {path.name}: {error}", flush=True)
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
