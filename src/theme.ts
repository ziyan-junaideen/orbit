// SPDX-License-Identifier: MPL-2.0
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Theme = { light: boolean; colors: Record<string, string> };

// Styles name a theme colour with Orbit's own as the fallback, such as
// var(--text, #e0e5ef), so removing the properties restores Orbit's colours.
let applied: string[] = [];

function apply(theme: Theme | null) {
  const { style } = document.documentElement;
  for (const name of applied) style.removeProperty(name);
  applied = Object.keys(theme?.colors ?? {});
  for (const name of applied) style.setProperty(name, theme!.colors[name]);
  style.colorScheme = theme?.light ? "light" : "";
}

/** Uses the colours of the Omarchy theme, now and whenever it changes. */
export async function followTheme() {
  // Register first to avoid missing a change after reading the theme.
  await listen<Theme | null>("theme-changed", ({ payload }) => apply(payload));
  apply(await invoke<Theme | null>("desktop_theme"));
}
