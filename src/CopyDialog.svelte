<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { Channel, invoke } from "@tauri-apps/api/core";
  import { open } from "@tauri-apps/plugin-dialog";
  import { sizeLabel } from "./file";
  import { withinMount, type Source } from "./sources";

  type Original = { name: string; path: string; size: number };
  type CopyResult =
    | { status: "copied" | "skipped"; output: string }
    | { status: "failed"; error: string }
    | { status: "cancelled" };
  type Item = Original & { fraction: number; result: CopyResult | { status: "pending" | "checking" | "copying" } };
  type CopyUpdate =
    | { type: "checking"; index: number }
    | { type: "started"; index: number }
    | { type: "progress"; index: number; fraction: number }
    | { type: "finished"; index: number; result: CopyResult };

  let { originals, source, destination, deviceRemoved, onDestinationChange, onEject, onClose }: {
    originals: Original[];
    /** The device that holds the originals. */
    source: Source;
    destination: string;
    deviceRemoved: boolean;
    onDestinationChange: (path: string) => void;
    onEject: () => Promise<void>;
    onClose: () => void;
  } = $props();

  // The device leaves the list of sources when it is ejected.
  const device = untrack(() => source);
  let dialog: HTMLDialogElement;
  let items = $state<Item[]>(untrack(() => originals.map(item => ({ ...item, fraction: 0, result: { status: "pending" } }))));
  let folder = $state(untrack(() => destination));
  let choosing = $state(false);
  let running = $state(false);
  let started = $state(false);
  let stopping = $state(false);
  let attempted = $state(false);
  let ejecting = $state(false);
  let ejected = $state(false);
  let error = $state("");
  let run = 0;

  const count = (status: Item["result"]["status"]) => items.filter(item => item.result.status === status).length;
  const copied = $derived(count("copied"));
  const skipped = $derived(count("skipped"));
  const failed = $derived(count("failed"));
  const cancelled = $derived(count("cancelled"));
  const remaining = $derived(items.length - copied - skipped);
  const otherResults = $derived([[skipped, "already copied"], [failed, "failed"], [cancelled, "cancelled"]]
    .filter(([count]) => count).map(([count, label]) => `${count} ${label}`).join(" · "));
  // Files differ in size, from photos to long videos, so measure bytes.
  const copying = $derived(items.filter(item => item.result.status !== "skipped"));
  const totalSize = $derived(copying.reduce((total, item) => total + item.size, 0));
  const finishedSize = $derived(copying.reduce((total, item) => total + item.size * (item.result.status === "copied" || item.result.status === "failed" ? 1 : item.fraction), 0));
  const active = $derived(items.find(item => item.result.status === "copying"));
  const checking = $derived(items.findIndex(item => item.result.status === "checking"));
  const activity = $derived(stopping ? "Cancelling copy…"
    : active ? `Copying and verifying ${active.name}… ${Math.round(active.fraction * 100)}%`
    : checking >= 0 ? `Checking for earlier copies… ${checking + 1} of ${items.length}` : "Preparing copy…");
  const onDevice = $derived(withinMount(folder, device.mountPath));
  const busy = $derived(running || choosing || ejecting);
  const noun = (count: number) => count === 1 ? "original" : "originals";

  onMount(() => dialog.showModal());

  // Wait for native progress before cancelling so the copy worker has
  // registered its cancellation token.
  $effect(() => {
    if (deviceRemoved && running && started) {
      untrack(() => {
        if (!stopping) void stopCopy();
      });
    }
  });

  async function chooseDestination() {
    choosing = true;
    error = "";
    try {
      const path = await open({ directory: true, multiple: false, title: "Choose backup folder", defaultPath: folder || undefined });
      if (typeof path !== "string" || path === folder) return;
      folder = path;
      // Another folder is another backup, so it needs every file.
      for (const item of items) { item.result = { status: "pending" }; item.fraction = 0; }
      attempted = false;
      if (!onDevice) onDestinationChange(path);
    } catch (reason) {
      error = String(reason);
    } finally {
      choosing = false;
    }
  }

  async function openFolder() {
    error = "";
    try {
      await invoke("open_folder", { path: folder });
    } catch (reason) {
      error = String(reason);
    }
  }

  async function startCopy() {
    if (deviceRemoved || busy || !folder || onDevice || !remaining) return;
    const pending = items.filter(item => item.result.status !== "copied" && item.result.status !== "skipped");
    for (const item of pending) { item.result = { status: "pending" }; item.fraction = 0; }
    const request = ++run;
    running = true;
    started = false;
    stopping = false;
    attempted = true;
    error = "";
    const onUpdate = new Channel<CopyUpdate>();
    onUpdate.onmessage = update => {
      if (!running || run !== request) return;
      const item = pending[update.index];
      started = true;
      if (update.type === "checking") {
        // Files without an earlier copy wait for their turn.
        const previous = pending[update.index - 1];
        if (previous?.result.status === "checking") previous.result = { status: "pending" };
        item.result = { status: "checking" };
      } else if (update.type === "started") item.result = { status: "copying" };
      else if (update.type === "progress") item.fraction = update.fraction;
      else item.result = update.result;
    };
    try {
      const results = await invoke<CopyResult[]>("copy_originals", { inputs: pending.map(item => item.path), destination: folder, onUpdate });
      results.forEach((result, index) => pending[index].result = result);
    } catch (reason) {
      // Nothing was copied, for example because the files don't fit.
      error = String(reason);
    } finally {
      running = false;
      stopping = false;
      for (const item of pending) if (item.result.status === "checking" || item.result.status === "copying") item.result = { status: "pending" };
    }
  }

  async function stopCopy() {
    stopping = true;
    try {
      await invoke("cancel_export");
    } catch (reason) {
      error = String(reason);
      stopping = false;
    }
  }

  async function eject() {
    ejecting = true;
    error = "";
    try {
      await onEject();
      ejected = true;
    } catch (reason) {
      error = String(reason);
    } finally {
      ejecting = false;
    }
  }

  function closeDialog() {
    if (busy) return;
    dialog.close();
    onClose();
  }

  function dismiss(event: Event) {
    event.preventDefault();
    closeDialog();
  }
</script>

<dialog bind:this={dialog} aria-labelledby="copy-title" oncancel={dismiss}>
  <header>
    <div>
      <h2 id="copy-title">Copy {items.length === 1 ? "original" : `${items.length} originals`}</h2>
      <p>Unchanged files from {device.name} · {sizeLabel(items.reduce((total, item) => total + item.size, 0))}</p>
    </div>
    <button class="close" aria-label="Close copy" disabled={busy} onclick={closeDialog}>×</button>
  </header>

  <section class="destination">
    <h3>Backup folder</h3>
    <div class="folder-picker">
      <span class="folder-path" title={folder || undefined}>{folder || "Choose where to keep your originals"}</span>
      <button class="secondary" disabled={busy || ejected || deviceRemoved} onclick={chooseDestination}>{choosing ? "Choosing…" : folder ? "Change" : "Choose folder"}</button>
    </div>
    <p>Sorted into a folder for each capture date, such as 2026-12-24. Files that are already copied are skipped, and every new copy is verified. Nothing on the device is changed.</p>
  </section>

  {#if attempted}
    <section class="progress" aria-live="polite">
      <div class="progress-heading"><strong>{copied} of {items.length} copied</strong><span>{otherResults}</span></div>
      <progress max={totalSize || 1} value={totalSize ? finishedSize : remaining ? 0 : 1} aria-label="Data copied"></progress>
      {#if running}<p>{activity}</p>{/if}
    </section>
  {/if}

  <div class="files" aria-label="Files to copy">
    {#each items as item (item.path)}
      <div class="file-row">
        <div class="file-details">
          <strong title={item.name}>{item.name}</strong>
          {#if item.result.status === "copied" || item.result.status === "skipped"}
            <small title={item.result.output}>{withinMount(item.result.output, folder) ? item.result.output.slice(folder.length + 1) : item.result.output}</small>
          {:else if item.result.status === "failed"}
            <small class="failure">{item.result.error}</small>
          {:else}
            <small>{sizeLabel(item.size)}</small>
          {/if}
        </div>
        <span class={["status", item.result.status]}>
          {#if item.result.status === "copied"}Verified
          {:else if item.result.status === "skipped"}Already copied
          {:else if item.result.status === "failed"}Failed
          {:else if item.result.status === "checking"}Checking…
          {:else if item.result.status === "copying"}Copying…
          {:else if item.result.status === "cancelled"}Cancelled
          {:else}Pending{/if}
        </span>
      </div>
    {/each}
  </div>

  {#if onDevice}<p class="error" role="alert">This folder is on {device.name} itself. Choose a folder on another disk.</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if ejected}
    <p class="note done" role="status">{device.name} was ejected. You can unplug it now.</p>
  {:else if deviceRemoved && !ejecting}
    <p class="error" role="alert">Storage was disconnected or unmounted. Finished copies are kept. Reconnect the storage and copy again to continue.</p>
  {:else if attempted && !running && remaining > 0}
    <p class="note">{remaining} {noun(remaining)} not copied. Finished copies are kept when you try again.</p>
  {/if}

  <footer>
    {#if copied + skipped > 0}<button class="secondary open-folder" title={folder} onclick={openFolder}>Open folder</button>{/if}
    {#if running}
      <button class="secondary" disabled={!started || stopping} onclick={stopCopy}>{stopping ? "Cancelling…" : "Cancel copy"}</button>
    {:else}
      <button class="secondary" disabled={busy} onclick={closeDialog}>{attempted ? "Close" : "Cancel"}</button>
      {#if attempted && device.canEject && !ejected && !deviceRemoved}
        <button class={remaining ? "secondary" : "primary"} disabled={busy} title={`Unmount ${device.name} so that it can be unplugged`} onclick={eject}>{ejecting ? "Ejecting…" : "Eject"}</button>
      {/if}
      {#if remaining > 0 && !ejected}
        <button class="primary" disabled={!folder || onDevice || busy || deviceRemoved} onclick={startCopy}>{attempted ? "Retry" : "Copy"} {remaining} {noun(remaining)}</button>
      {/if}
    {/if}
  </footer>
</dialog>

<style>
  dialog { width: min(580px, calc(100vw - 32px)); max-height: calc(100vh - 36px); padding: 0; color: var(--text, #e0e5ef); background: var(--panel, #1b2029); border: 1px solid var(--border-strong, #415068); border-radius: 10px; box-shadow: 0 20px 70px #0009; }
  dialog[open] { display: flex; flex-direction: column; }
  dialog::backdrop { background: #080b12b8; }
  header, footer { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 18px 20px; }
  header { border-bottom: 1px solid var(--border, #303844); }
  h2 { font-size: 19px; font-weight: 650; margin: 0 0 5px; }
  h3 { font-size: 12px; font-weight: 600; margin: 0 0 8px; }
  p { color: var(--text-muted, #98a5b9); margin: 0; font-size: 12px; line-height: 1.5; overflow-wrap: anywhere; }
  button { font-size: 12px; white-space: nowrap; }
  .close { align-self: flex-start; background: none; border: 0; border-radius: 4px; font-size: 23px; color: var(--text-muted, #a0aabb); line-height: 1; padding: 2px 6px; }
  .secondary, .primary { padding: 9px 14px; border-radius: 5px; font-weight: 600; }
  .secondary { background: var(--control, #242e3d); border: 1px solid var(--border-strong, #415068); color: var(--text, #d8dfe9); }
  .secondary:hover:not(:disabled) { background: var(--control-hover, #303e51); }
  .primary { background: var(--accent, #a9c0ff); color: var(--on-accent, #152344); border: 1px solid var(--accent, #a9c0ff); }
  .primary:hover:not(:disabled) { background: var(--accent-hover, #c2d1ff); }
  .destination { padding: 16px 20px; }
  .folder-picker { display: flex; gap: 8px; align-items: center; margin-bottom: 8px; }
  .folder-path { flex: 1; min-width: 0; padding: 10px 11px; border-radius: 5px; border: 1px solid var(--border, #35404f); background: var(--background, #11151b); overflow: hidden; white-space: nowrap; text-overflow: ellipsis; font-size: 12px; }
  .progress { padding: 0 20px 14px; }
  .progress-heading { display: flex; justify-content: space-between; gap: 8px; font-size: 12px; }
  .progress-heading span { color: var(--text-muted, #a0aabb); }
  progress { display: block; width: 100%; height: 8px; accent-color: var(--accent, #a9c0ff); margin: 10px 0 6px; }
  .files { min-height: 0; overflow-y: auto; margin: 0 20px; border: 1px solid var(--border, #35404f); border-radius: 6px; }
  .file-row { display: flex; align-items: flex-start; gap: 14px; padding: 11px 12px; background: var(--surface, #171c24); }
  .file-row + .file-row { border-top: 1px solid var(--border, #303844); }
  .file-details { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 5px; }
  .file-details strong, .file-details small:not(.failure) { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .file-details strong { font-size: 13px; font-weight: 550; }
  .file-details small { color: var(--text-muted, #98a5b9); font-size: 11px; }
  .file-details .failure, .error { color: var(--error, #ffb4a9); overflow-wrap: anywhere; }
  .status { font-size: 11px; padding: 3px 6px; border-radius: 4px; background: var(--control, #293443); color: var(--text-secondary, #bdcce8); white-space: nowrap; }
  .status.copied { color: var(--success, #a5dfc7); background: var(--success-background, #233c35); }
  .status.failed { color: var(--error, #ffb4a9); background: var(--error-background, #462d30); }
  .status.checking, .status.copying { color: var(--link, #c9d8ff); background: var(--selected-strong, #324a73); }
  .note, .error { padding: 12px 20px 0; }
  .note.done { color: var(--success, #a5dfc7); }
  .open-folder { margin-right: auto; }
  footer { justify-content: flex-end; margin-top: 16px; border-top: 1px solid var(--border, #303844); }
</style>
