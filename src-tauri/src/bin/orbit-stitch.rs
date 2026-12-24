// SPDX-License-Identifier: MPL-2.0
use std::path::PathBuf;

use clap::Parser;
use orbit_lib::stitching::{StitchOptions, export_insp};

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
    /// Effective lens field of view in degrees.
    #[arg(long, default_value_t = 202.0)]
    fov: f32,
    /// Disable optical flow for quicker comparisons.
    #[arg(long)]
    no_flow: bool,
    /// Preserve the camera's original tilt for comparison.
    #[arg(long)]
    no_level: bool,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let (width, height) = export_insp(
        &args.input,
        &args.output,
        StitchOptions {
            width: args.width,
            fov: args.fov,
            optical_flow: !args.no_flow,
            level_horizon: !args.no_level,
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
