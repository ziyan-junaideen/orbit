// SPDX-License-Identifier: MPL-2.0
use std::path::PathBuf;

use clap::Parser;
use orbit_lib::video::{VideoOptions, export_insv};

#[derive(Parser)]
#[command(
    about = "Stitch a legacy Insta360 ONE INSV video into a spherical MP4",
    version
)]
struct Args {
    input: PathBuf,
    output: PathBuf,
    /// Output width, divisible by four (defaults to the source width).
    #[arg(long)]
    width: Option<u32>,
    /// Start time in seconds.
    #[arg(long, default_value_t = 0.0)]
    start: f64,
    /// Export at most this many seconds.
    #[arg(long)]
    duration: Option<f64>,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let (width, height) = export_insv(
        &args.input,
        &args.output,
        VideoOptions {
            width: args.width,
            start: args.start,
            duration: args.duration,
        },
        |progress| eprint!("\rExporting video: {:5.1}%", progress * 100.0),
    )?;
    eprintln!();
    println!(
        "Exported {width} × {height} panorama to {}",
        args.output.display()
    );
    Ok(())
}
