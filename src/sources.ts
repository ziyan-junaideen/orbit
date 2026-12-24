// SPDX-License-Identifier: MPL-2.0
export type Source = {
  id: string;
  name: string;
  deviceModel: string | null;
  photoCameraModel: string | null;
  mountPath: string | null;
  browsePath: string | null;
  devicePath: string | null;
};

export function sourceDetails(source: Source) {
  return [
    source.deviceModel === source.name ? null : source.deviceModel,
    source.photoCameraModel ? `Sample photo from ${source.photoCameraModel}` : null,
  ].filter(Boolean).join(" · ");
}

export function withinMount(path: string | null | undefined, mount: string | null) {
  return !!path && !!mount && (path === mount || path.startsWith(mount + "/"));
}
