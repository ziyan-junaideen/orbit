// SPDX-License-Identifier: MPL-2.0
import { mount } from "svelte";
import App from "./App.svelte";
import { followTheme } from "./theme";

// Wait for the theme, so that Orbit does not open in other colours.
await followTheme().catch(error => console.error("Could not follow the desktop theme:", error));
mount(App, { target: document.getElementById("app")! });
