# INSP conversion prototype

This Python proof of concept is the reference for Orbit's [Rust stitching engine](../README.md#stitching-photos). It is derived from the algorithm used to stitch a batch of 25 legacy Insta360 ONE photos into full-resolution, 6080 × 3040 JPEG photo spheres. The repository contains the algorithm and scripts. Photos, camera serial numbers, and personal paths are excluded.

Orbit has since replaced the lens model and seam correction described here. See [Lens model and seam](../docs/stitching.md) for the current ones and how they were measured.

## Run locally (Linux)

```sh
python -m venv .venv
source .venv/bin/activate
pip install -r artifacts/requirements.txt
python artifacts/convert_insp.py /path/to/camera/DCIM/Camera01 /path/to/exports
```

For quick previews, pass `--width 1600`. A single `.insp` file is also accepted as the input. Use `--fov` to experiment with the effective lens field of view and `--no-flow` to compare the fixed projection with the optical-flow-corrected result. The converter reports individual failures and returns a nonzero exit status if any file fails. Originals and existing exports are protected.

For lens tuning, `python artifacts/estimate_fov.py /path/to/photos` compares image structure across the seam at a range of trial FOVs. Use the resulting scores as a starting point and check the visual seams before selecting the final FOV.

## Algorithm

1. Decode the source JPEG and read the legacy `n2_` lens calibration from the file trailer.
2. Build spherical-to-fisheye coordinate maps from the lens centers and relative radii. Account for the opposing sensor orientations and use an empirical equidistant projection (202° effective FOV for the camera used in the prototype).
3. Estimate bidirectional DIS optical flow on a strip around the shared lens seam. Correct each image in the overlap, fade the displacement away from the seam, and blend both lens views.
4. Render a full 2:1 equirectangular panorama and encode a high-quality JPEG, preserving capture metadata and embedding Google's [Photo Sphere XMP metadata](https://developers.google.com/streetview/spherical-metadata).
5. Verify and atomically publish the export without overwriting an existing file.

## Limitations and next steps

The prototype targets the original Insta360 ONE camera's side-by-side fisheye layout. Its approximate lens model and seam correction can leave visible stitching artifacts, especially for objects close to the camera. The Rust engine applies the relative lens rotation and a measured lens curve, which this prototype lacks. Newer camera layouts need further research. INSV video stitching is outside the scope of this prototype.

The Rust engine also levels the horizon before projecting each spherical ray. Legacy ONE photos store a shutter-time acceleration and gyroscope sample in EXIF MakerNote as six underscore-separated values. The first three are acceleration in g. The camera's IMU axes are mapped to the prototype's panorama axes as `(-az, -ax, -ay)` to obtain the up vector, and the level output basis is constructed using that vector and the projected right-lens optical axis. This mapping was checked on multiple original ONE photos with different tilts. The [raw360 format notes](https://github.com/freeKC/raw360-formats/blob/main/docs/insta360.md#the-imu-record-id-3) describe the same MakerNote sample representation in later camera models. The Python prototype retains its original camera orientation for comparison with the Rust converter's `--no-level` option.

Compare the Rust processing library's output with trusted camera exports. Actual Google Photos rendering should be validated in the mobile app.
