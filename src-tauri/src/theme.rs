// SPDX-License-Identifier: MPL-2.0
//! Orbit's colours, taken from the current Omarchy theme.
//!
//! Themes only agree on a few colours, and those are chosen for terminals. The
//! accent of a light theme can be too pale for text, for example. Backgrounds and
//! borders are therefore mixed from the theme's background, foreground and accent,
//! and text is darkened or lightened until it is readable on all of them.
use std::{collections::BTreeMap, fs, path::PathBuf};

/// The lowest contrast ratios WCAG AA allows for text and for controls.
const TEXT: f64 = 4.5;
const CONTROL: f64 = 3.0;

const BLACK: Rgb = [0.0; 3];
const WHITE: Rgb = [255.0; 3];

type Rgb = [f64; 3];

/// CSS custom properties by name. Orbit's own colours apply without them.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Theme {
    light: bool,
    colors: BTreeMap<&'static str, String>,
}

/// The theme of the desktop, or nothing on other desktops.
pub fn current() -> Option<Theme> {
    parse(&fs::read_to_string(directory()?.join("theme/colors.toml")).ok()?)
}

/// Omarchy replaces the `theme` folder in here when the theme changes.
fn directory() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join(".local/state/omarchy/current"))
}

/// Emits `theme-changed` when the theme changes. Must run on the main thread.
#[cfg(target_os = "linux")]
pub fn watch(app: tauri::AppHandle) {
    use gio::{glib, prelude::*};
    use std::{cell::Cell, rc::Rc, time::Duration};
    use tauri::Emitter;

    let Some(directory) = directory().filter(|path| path.is_dir()) else {
        return;
    };
    let Ok(monitor) = gio::File::for_path(directory)
        .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
    else {
        return;
    };
    // A switch causes several events, and the theme is missing for a moment.
    let latest = Rc::new(Cell::new(0_u32));
    monitor.connect_changed(move |_, _, _, _| {
        let event = latest.get().wrapping_add(1);
        latest.set(event);
        let (app, latest) = (app.clone(), latest.clone());
        glib::timeout_add_local_once(Duration::from_millis(100), move || {
            if latest.get() == event {
                let _ = app.emit("theme-changed", current());
            }
        });
    });
    // Dropping the monitor stops it, and it is needed until Orbit closes.
    std::mem::forget(monitor);
}

fn parse(source: &str) -> Option<Theme> {
    let colors: BTreeMap<_, _> = source.lines().filter_map(entry).collect();
    let color = |names: &[&str]| names.iter().find_map(|name| colors.get(name)).copied();
    // Hand-made themes can use the older names.
    Some(derive(
        color(&["background", "bg", "color0"])?,
        color(&["foreground", "fg", "color7"])?,
        color(&["accent", "blue", "color4"])?,
        color(&["red", "color1"])?,
        color(&["green", "color2"])?,
    ))
}

/// A `name = "#rrggbb"` line. Themes also leave out the quotes, which is not
/// valid TOML.
fn entry(line: &str) -> Option<(&str, Rgb)> {
    let (name, value) = line.split_once('=')?;
    let value = value.trim().trim_start_matches(['"', '\'']);
    let hex = value.strip_prefix('#')?;
    let end = hex
        .find(|character: char| !character.is_ascii_hexdigit())
        .unwrap_or(hex.len());
    if end != 6 {
        return None;
    }
    let value = u32::from_str_radix(&hex[..end], 16).ok()?;
    let channel = |shift: u32| f64::from(value >> shift & 0xff);
    Some((name.trim(), [channel(16), channel(8), channel(0)]))
}

fn derive(background: Rgb, foreground: Rgb, accent: Rgb, red: Rgb, green: Rgb) -> Theme {
    let light = contrast(background, BLACK) > contrast(background, WHITE);
    let ink = if light { BLACK } else { WHITE };
    let neutral = |amount| mix(background, foreground, amount);
    let tint = |color, amount| mix(background, color, amount);

    let surface = neutral(0.03);
    let panel = neutral(0.05);
    let control = neutral(0.1);
    let control_hover = neutral(0.16);
    let selected = tint(accent, 0.2);
    let selected_strong = tint(accent, 0.32);
    let success_background = tint(green, 0.18);
    let error_background = tint(red, 0.18);

    let fills = [
        background,
        surface,
        panel,
        control,
        selected,
        control_hover,
        selected_strong,
    ];
    // Quiet text is never on a hovered button or a pressed one.
    let quiet = &fills[..5];
    let with = |fill| [quiet, &[fill]].concat();

    let button = readable(accent, ink, quiet, CONTROL);
    let on_button = if contrast(button, BLACK) > contrast(button, WHITE) {
        BLACK
    } else {
        WHITE
    };
    // Move away from the label, so that it gets easier to read.
    let button_hover = mix(button, if on_button == BLACK { WHITE } else { BLACK }, 0.15);

    let colors = [
        ("--background", background),
        ("--surface", surface),
        ("--panel", panel),
        ("--control", control),
        ("--control-hover", control_hover),
        ("--selected", selected),
        ("--selected-strong", selected_strong),
        ("--selected-border", tint(accent, 0.6)),
        ("--border", neutral(0.18)),
        ("--border-strong", neutral(0.3)),
        ("--text", readable(foreground, ink, &fills, TEXT)),
        ("--text-secondary", readable(neutral(0.8), ink, quiet, TEXT)),
        ("--text-muted", readable(neutral(0.65), ink, quiet, TEXT)),
        ("--link", readable(accent, ink, &fills, TEXT)),
        ("--focus", readable(accent, ink, &fills, CONTROL)),
        ("--accent", button),
        ("--accent-hover", button_hover),
        ("--on-accent", on_button),
        (
            "--success",
            readable(green, ink, &with(success_background), TEXT),
        ),
        ("--success-background", success_background),
        ("--error", readable(red, ink, &with(error_background), TEXT)),
        ("--error-background", error_background),
    ];
    Theme {
        light,
        colors: colors
            .into_iter()
            .map(|(name, color)| (name, hex(color)))
            .collect(),
    }
}

/// Mixes in just enough `ink` to reach the contrast ratio on every fill.
fn readable(color: Rgb, ink: Rgb, fills: &[Rgb], ratio: f64) -> Rgb {
    (0..100)
        .map(|step| mix(color, ink, f64::from(step) / 100.0))
        .find(|&color| fills.iter().all(|&fill| contrast(color, fill) >= ratio))
        .unwrap_or(ink)
}

/// Rounded to the colour that is shown, so that contrast is measured on it.
fn mix(from: Rgb, to: Rgb, amount: f64) -> Rgb {
    std::array::from_fn(|index| (from[index] + (to[index] - from[index]) * amount).round())
}

/// The WCAG contrast ratio, from 1 to 21.
fn contrast(one: Rgb, other: Rgb) -> f64 {
    let luminance = |color: Rgb| {
        let [red, green, blue] = color.map(|channel| {
            let channel = channel / 255.0;
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * red + 0.7152 * green + 0.0722 * blue + 0.05
    };
    let (one, other) = (luminance(one), luminance(other));
    one.max(other) / one.min(other)
}

fn hex([red, green, blue]: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", red as u8, green as u8, blue as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Background, foreground, accent, red and green of the themes in Omarchy 4.
    const SHIPPED: &str = "
        anduril-bluechip #0a0b0c #d6d4cd #3d7bff #d8414f #8fa67a
        catppuccin #1e1e2e #cdd6f4 #89b4fa #f38ba8 #a6e3a1
        catppuccin-latte #eff1f5 #4c4f69 #1e66f5 #d20f39 #40a02b
        ethereal #060b1e #ffcead #7d82d9 #ed5b5a #92a593
        everforest #2d353b #d3c6aa #7fbbb3 #e67e80 #a7c080
        flexoki-light #fffcf0 #100f0f #205ea6 #d14d41 #879a39
        gruvbox #282828 #d4be98 #7daea3 #ea6962 #a9b665
        hackerman #0b0c16 #ddf7ff #82fb9c #50f872 #4fe88f
        jade-horse #142620 #dfede5 #8bcbb1 #d88d91 #8bcbb1
        kanagawa #1f1f28 #dcd7ba #dcd7ba #c34043 #76946a
        last-horizon #0c0b0c #fafcfb #b59790 #c38b7b #87a9b0
        lumon #16242d #d6e2ee #8bc9eb #4d86b0 #5e95bc
        lupine #fafafa #212121 #3264eb #c900c4 #4a2fd0
        matte-black #121212 #bebebe #e68e0d #d35f5f #ffc107
        miasma #222222 #c2c2b0 #78824b #685742 #5f875f
        nord #2e3440 #d8dee9 #81a1c1 #bf616a #a3be8c
        retro-82 #05182e #f6dcac #faa968 #f85525 #028391
        ristretto #2c2525 #e6d9db #f38d70 #fd6883 #adda78
        rose-pine #faf4ed #575279 #56949f #b4637a #286983
        solitude #101315 #cacccc #798186 #565d60 #9fa5a9
        starship #1c1c1e #f5f5f7 #ff9f0a #ff5f4a #ff9f0a
        tokyo-night #1a1b26 #a9b1d6 #7aa2f7 #f7768e #9ece6a
        vantablack #000000 #ffffff #8d8d8d #a4a4a4 #b6b6b6
        white #ffffff #000000 #6e6e6e #2a2a2a #3a3a3a
    ";

    fn color(theme: &Theme, name: &str) -> Rgb {
        let line = format!("{name} = {}", theme.colors[name]);
        entry(&line).unwrap().1
    }

    #[test]
    fn text_controls_and_focus_are_readable_in_the_shipped_themes() {
        let fills = ["--background", "--surface", "--panel", "--control"];
        let strong = ["--selected", "--control-hover", "--selected-strong"];
        let all = [&fills[..], &strong].concat();
        let quiet = &all[..5];
        let with = |fill| [quiet, &[fill]].concat();
        let pairs = [
            ("--text", all.clone(), TEXT),
            ("--link", all.clone(), TEXT),
            ("--text-secondary", quiet.to_vec(), TEXT),
            ("--text-muted", quiet.to_vec(), TEXT),
            ("--success", with("--success-background"), TEXT),
            ("--error", with("--error-background"), TEXT),
            ("--on-accent", vec!["--accent", "--accent-hover"], TEXT),
            ("--accent", quiet.to_vec(), CONTROL),
            ("--focus", all.clone(), CONTROL),
        ];
        let mut light = Vec::new();
        for line in SHIPPED.trim().lines() {
            let mut fields = line.split_whitespace();
            let name = fields.next().unwrap();
            let [background, foreground, accent, red, green] = std::array::from_fn(|_| {
                entry(&format!("x = {}", fields.next().unwrap())).unwrap().1
            });
            let theme = derive(background, foreground, accent, red, green);
            if theme.light {
                light.push(name);
            }
            for (text, fills, ratio) in &pairs {
                for fill in fills {
                    let actual = contrast(color(&theme, text), color(&theme, fill));
                    assert!(actual >= *ratio, "{name}: {text} on {fill} is {actual:.2}");
                }
            }
        }
        assert_eq!(
            light,
            [
                "catppuccin-latte",
                "flexoki-light",
                "lupine",
                "rose-pine",
                "white"
            ]
        );
    }

    #[test]
    fn keeps_theme_colours_that_are_readable() {
        let theme = parse(
            "mode = \"dark\"\nbackground = \"#1a1b26\"\nforeground = \"#c0caf5\"\n\
             accent = \"#7aa2f7\"\nred = \"#f7768e\"\ngreen = \"#9ece6a\"\n",
        )
        .unwrap();
        assert!(!theme.light);
        assert_eq!(theme.colors["--background"], "#1a1b26");
        assert_eq!(theme.colors["--text"], "#c0caf5");
        assert_eq!(theme.colors["--accent"], "#7aa2f7");
    }

    #[test]
    fn reads_the_ways_themes_write_colours() {
        assert_eq!(
            entry("accent = '#0A0b0C' # blue"),
            Some(("accent", [10.0, 11.0, 12.0]))
        );
        assert_eq!(
            entry("accent=#0a0b0c"),
            Some(("accent", [10.0, 11.0, 12.0]))
        );
        for line in [
            "",
            "# red",
            "mode = \"dark\"",
            "red = \"#12345\"",
            "red = \"#é12345\"",
        ] {
            assert_eq!(entry(line), None, "{line}");
        }
    }

    #[test]
    fn needs_a_complete_palette() {
        assert_eq!(parse(""), None);
        assert_eq!(
            parse("background = \"#000000\"\nforeground = \"#ffffff\""),
            None
        );
        let older = "color0 = \"#000000\"\ncolor1 = \"#ff0000\"\ncolor2 = \"#00ff00\"\n\
                     color4 = \"#0000ff\"\ncolor7 = \"#ffffff\"";
        assert!(parse(older).is_some());
    }
}
