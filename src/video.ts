// SPDX-License-Identifier: MPL-2.0
export type VideoDetails = {
  dimensions: [number, number];
  captureDate: string | null;
  duration: number;
  frameRate: number;
};

type Vector = [number, number, number];
type Lens = { x: number; y: number; radius: number; rotation: [Vector, Vector, Vector] };

export type VideoGeometry = {
  calibration: { left: Lens; right: Lens; width: number; height: number };
  horizon: { right: Vector; up: Vector; forward: Vector };
  lensCurve: [number, number, number, number];
  leveled: boolean;
};

export type VideoSession = {
  token: string;
  url: string;
  details: VideoDetails;
  geometry: VideoGeometry | null;
  projectionError: string | null;
};

export function formatDuration(seconds: number) {
  const time = Math.max(0, Math.floor(seconds));
  const hours = Math.floor(time / 3600);
  const minutes = Math.floor(time / 60) % 60;
  const remainder = String(time % 60).padStart(2, "0");
  return hours ? `${hours}:${String(minutes).padStart(2, "0")}:${remainder}` : `${minutes}:${remainder}`;
}
