// SPDX-License-Identifier: MPL-2.0
use std::path::PathBuf;

use clap::Parser;
use orbit_lib::stitching::{Adjustments, Correction, Cover, StitchOptions, export_insp};

#[derive(Parser)]
#[command(about = "Stitch an Insta360 ONE INSP photo into a 360° JPEG", version)]
struct Args {
    /// Source INSP file.
    input: PathBuf,
    /// Destination JPEG file. Must not already exist.
    output: PathBuf,
    /// Even panorama width in pixels (defaults to the source width).
    #[arg(long)]
    width: Option<u32>,
    /// Skip the seam's optical flow and colour matching, for comparisons.
    #[arg(long)]
    no_flow: bool,
    /// Preserve the camera's original tilt for comparison.
    #[arg(long)]
    no_level: bool,
    /// Degrees to turn the front clockwise.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    heading: f32,
    /// Degrees to raise the front, which lowers the scene there.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    tilt: f32,
    /// Degrees to turn the scene clockwise at the front.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    roll: f32,
    /// Stops to brighten the photo, from -3 to 3.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    exposure: f32,
    /// Change the contrast, from -100 to 100.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    contrast: f32,
    /// Make colours cooler or warmer, from -100 to 100.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    temperature: f32,
    /// Make colours greener or more magenta, from -100 to 100.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    tint: f32,
    /// Hide the bottom with a round blur of this many degrees, from 10 to 120.
    #[arg(long, value_name = "DEGREES")]
    cover: Option<f32>,
    /// PNG or JPEG image to show on the cover.
    #[arg(long, value_name = "IMAGE", requires = "cover")]
    logo: Option<PathBuf>,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let (width, height) = export_insp(
        &args.input,
        &args.output,
        StitchOptions {
            width: args.width,
            optical_flow: !args.no_flow,
            level_horizon: !args.no_level,
            correction: Correction {
                heading: args.heading,
                tilt: args.tilt,
                roll: args.roll,
            },
            adjustments: Adjustments {
                exposure: args.exposure,
                contrast: args.contrast,
                temperature: args.temperature,
                tint: args.tint,
            },
            cover: args.cover.map(|size| Cover {
                size,
                logo: args.logo,
            }),
        },
    )?;
    println!(
        "Exported {} × {} panorama to {}",
        width,
        height,
        args.output.display()
    );
    Ok(())
}
