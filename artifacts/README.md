# INSP conversion prototype

This Python proof of concept is the reference for Orbit's future Rust stitching engine. It is derived from the algorithm used to stitch a batch of 25 legacy Insta360 ONE photos into full-resolution, 6080 × 3040 JPEG photo spheres. The repository contains the algorithm and scripts. Photos, camera serial numbers, and personal paths are excluded.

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

The prototype targets the original Insta360 ONE camera's side-by-side fisheye layout. Its approximate lens model and seam correction can leave visible stitching artifacts, especially for objects close to the camera. Factory distortion coefficients, relative lens rotations, automatic horizon leveling, and newer camera layouts need further research. INSV video stitching is outside the scope of this prototype.

Build automated fixtures for synthetic lens geometry and metadata, port the projection and blending to the Rust processing library, and compare the output with trusted camera exports. Actual Google Photos rendering should be validated in the mobile app.
