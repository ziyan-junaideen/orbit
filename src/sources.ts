// SPDX-License-Identifier: MPL-2.0
export type Source = {
  id: string;
  name: string;
  isCamera: boolean;
  canEject: boolean;
  mountPath: string | null;
  browsePath: string | null;
  devicePath: string | null;
};

export function withinMount(path: string | null | undefined, mount: string | null) {
  return !!path && !!mount && (path === mount || path.startsWith(mount + "/"));
}
