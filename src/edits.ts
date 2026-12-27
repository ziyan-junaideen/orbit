// SPDX-License-Identifier: MPL-2.0
import type { Adjustments } from "./adjustments";
import type { Correction } from "./correction";
import type { Cover } from "./cover";

/** What the user changed about a photo. Matches `Edits` in Rust. */
export type Edits = { correction: Correction | null; cover: Cover | null; adjustments: Adjustments | null };
