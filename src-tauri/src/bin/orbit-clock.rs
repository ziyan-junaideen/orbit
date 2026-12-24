// SPDX-License-Identifier: MPL-2.0
use std::net::SocketAddr;

use anyhow::{Context, Result};
use clap::Parser;
use orbit_lib::camera_clock::{Camera, Clock, DEFAULT_ADDRESS, sync};
use time::{OffsetDateTime, UtcOffset, macros::format_description};

/// Set an Insta360 camera's clock from this computer.
///
/// Turn on the camera's Wi-Fi and connect this computer to it first.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Show the camera's clock without changing it.
    #[arg(long)]
    check: bool,
    /// Address of the camera on its Wi-Fi network.
    #[arg(long, default_value = DEFAULT_ADDRESS)]
    address: SocketAddr,
}

/// Uses the given offset if the camera does not report its own.
fn describe(clock: Clock, fallback: UtcOffset) -> Result<String> {
    let offset = clock
        .utc_offset
        .map_or(Ok(fallback), UtcOffset::from_whole_seconds);
    let time = OffsetDateTime::from_unix_timestamp(clock.unix_time)
        .ok()
        .zip(offset.ok())
        .and_then(|(time, offset)| time.checked_to_offset(offset))
        .with_context(|| format!("the camera reported an unexpected time: {clock:?}"))?;
    Ok(time.format(format_description!(
        "[year]-[month]-[day] [hour]:[minute]:[second] [offset_hour sign:mandatory]:[offset_minute]"
    ))?)
}

fn main() -> Result<()> {
    let args = Args::parse();
    let offset =
        UtcOffset::current_local_offset().context("could not read this computer's time zone")?;
    let hint = "Connect this computer to the camera's Wi-Fi network, then try again";
    match Camera::connect(args.address).context(hint)?.clock()? {
        Some(clock) => println!("Camera clock: {}", describe(clock, offset)?),
        None => println!("Camera clock: not reported by this camera"),
    }
    if args.check {
        return Ok(());
    }
    match sync(args.address, offset.whole_seconds())? {
        Some(clock) => println!("Now set to:   {}", describe(clock, offset)?),
        None => {
            println!("The camera accepted the new time, but does not report its clock.");
            println!("Take a photo and check the date in its filename.");
        }
    }
    Ok(())
}
