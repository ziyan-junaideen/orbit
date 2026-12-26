# Lens model and seam

How Orbit joins the two fisheye images of an Insta360 ONE X, and the measurements behind it ([issue #7](https://github.com/ziyan-junaideen/orbit/issues/7)). The code is in `src-tauri/src/stitching`.

The measurements use 233 photos and 2 videos from one camera: rooms, gardens and streets, 180 of them tilted by more than 20°, many with a person or wall close to the seam. They are private and not in the repository. Every file from that camera has the same calibration record.

## The `n2_` record

Each lens has six values, followed by the canvas width and height and a packed word:

```
n2_<radius>_<x>_<y>_<yaw>_<pitch>_<roll>_<radius>_<x>_<y>_<yaw>_<pitch>_<roll>_<width>_<height>_<word>
```

The three values that Orbit used to ignore are angles in degrees. The [raw360 format notes](https://github.com/freeKC/raw360-formats/blob/main/docs/insta360.md#the-calibration-strings) list the same fields for later cameras, and the photos confirm them. The left lens has zeros. The right lens has a yaw of -0.095, a pitch of -0.099 and a roll of 179.081, so it is 0.919° away from exactly opposing the left one.

To test this, about 14,800 small patches were matched between the lenses in the overlap. With no rotation, the lenses disagree by a median of 0.95° along the seam, or 16 pixels in a full-size export. With the recorded angles, 0.047° remains. A rotation fitted freely, without using the record, gives a roll of 0.94 to 0.95°.

The roll makes nearly all of the difference. Yaw and pitch are only 0.1°. Their signs were chosen because they fit both halves of the photos best, but the gain is small. Orbit ignores angles more than 5° from an opposing pair, since they would mean a different convention.

## The lens curve

A fixed 202° field of view with evenly spaced angles does not suit either lens. The image is compressed towards its edge, so distant objects were about 2° out of place across the seam. No single field of view fixes both the edge and the middle.

Orbit now uses one curve for both lenses. For an angle `a` in radians from the optical axis, the distance from the lens centre as a share of the recorded radius is:

```
0.5773 a + 0.0194 a³ - 0.0009 a⁵ - 0.0020 a⁷
```

| Angle from the axis | 9.9° | 29.5° | 48.6° | 67.2° | 87.0° | 100° |
|---|---|---|---|---|---|---|
| Share of the radius | 0.1 | 0.3 | 0.5 | 0.7 | 0.9 | 1.0 |

Three constraints fix it:

- Distant objects have to line up in the overlap. Closer ones can only shift one way, because the lenses sit apart along their shared axis.
- Straight edges, such as door frames, have to stay straight.
- Edges in rooms have to meet at right angles. The other two constraints still allow the middle of the lens to be stretched, and this one settles it.

Curves fitted to each half of the photos agree within 0.02° up to 77° from the axis, and within 0.3° at the edge. A separate curve for each lens was no better. Moving the lens centres by a few pixels reduces the remaining 0.047° to 0.016°, but that would only suit this one camera, so Orbit keeps the recorded centres.

## Video

Videos have the photo calibration, but are recorded from the central 2880 of the sensor's 3040 rows. Scaling the photo calibration to the frame, as Orbit used to, puts the seam in the wrong place by several degrees. Accounting for the crop aligns both test clips. Cropping by 2880 pixels gives the best match, and slightly different sizes give shifts that are physically impossible.

Video has no optical flow, since it would flicker between frames. Objects close to the camera still show a seam.

## Alignment

What remains is parallax from objects close to the camera, which differs around the seam. Orbit measures it in each photo with DIS optical flow and limits it to shifts that the geometry allows. It then spreads the correction over 10° on each side of the seam. It used to be squeezed into less than 2°, which bent straight lines and could cut off a hand holding the camera.

## Colour

Both lenses share an exposure. The right lens is typically 0.03 stops brighter in green and 0.1 in blue, and the images stay even almost to the edge, so no vignette correction is needed. Lens flare causes larger differences in some photos, up to about 0.35 stops in blue. Orbit compares the aligned lenses around the seam and changes each by half of the difference, by up to 8%, fading out over 20°. Highlights are left alone so that a white sky stays white.

## Results

Both lenses are compared where they blend, within 1.8° of the seam. Levels are from 0 to 255 and the values are averages.

| Photos | Difference in level | Difference in detail | Correlation of detail | Difference in tone |
|---|---|---|---|---|
| All 233 | 11.6 → 5.1 | 9.0 → 4.0 | 0.34 → 0.75 | 6.2 → 2.3 |
| 132 tilted by more than 45° | 10.6 → 4.6 | 8.1 → 3.6 | 0.34 → 0.75 | 5.9 → 2.1 |
| 20 with most of the seam close to the camera | 11.2 → 4.5 | 7.8 → 3.5 | 0.25 → 0.69 | 6.7 → 2.2 |

No photo is noticeably worse. Every photo improves in level, correlation and tone. One is unchanged in detail (2.01 → 2.02). These figures come from a Python prototype of both versions, whose output is within about 2 levels of the Rust engine on the 8 photos compared. A full-size export takes about 1.1 seconds instead of 0.7.

## Limits

- The curve was measured on one ONE X. Other units use their own recorded radius, centres and angles with the same curve. Photos from another ONE X would be a useful check.
- Objects almost touching the camera, such as a finger beside the lens, still show a seam.
- There were no exports from the Insta360 app to compare with.
