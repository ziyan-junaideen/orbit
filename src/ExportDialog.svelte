<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { Channel, invoke } from "@tauri-apps/api/core";
  import { open } from "@tauri-apps/plugin-dialog";

  import { coverLabel, type Cover } from "./cover";
  import type { Edits } from "./edits";

  type Media = { name: string; path: string; kind: string; size: number } & Edits;
  type ExportResult =
    | { status: "exported"; output: string; width: number; height: number }
    | { status: "skipped"; output: string }
    | { status: "failed"; error: string }
    | { status: "cancelled" };
  type Item = Media & { fraction?: number; result: ExportResult | { status: "pending" | "exporting" } };
  type ExportUpdate =
    | { type: "started"; index: number }
    | { type: "finished"; index: number; result: ExportResult }
    | { type: "progress"; index: number; fraction: number };

  let { media, latestCover, destination, deviceRemoved, onDestinationChange, onExported, onClose }: {
    media: Media[];
    latestCover: Cover;
    destination: string;
    deviceRemoved: boolean;
    onDestinationChange: (path: string) => void;
    onExported: (file: Media, output: string) => void;
    onClose: () => void;
  } = $props();

  let dialog: HTMLDialogElement;
  let items = $state<Item[]>(untrack(() => media.map(item => ({ ...item, result: { status: "pending" } }))));
  let folder = $state(untrack(() => destination));
  let existing = $state<"skip" | "keepBoth">("skip");
  let coverAll = $state(false);
  let choosing = $state(false);
  let running = $state(false);
  let started = $state(false);
  let stopping = $state(false);
  let attempted = $state(false);
  let error = $state("");
  // The destination can change before a retry, so remember where files went.
  let exportedFolder = $state("");
  let run = 0;

  const exported = $derived(items.filter(item => item.result.status === "exported").length);
  const skipped = $derived(items.filter(item => item.result.status === "skipped").length);
  const failed = $derived(items.filter(item => item.result.status === "failed").length);
  const cancelled = $derived(items.filter(item => item.result.status === "cancelled").length);
  // Several photos are stitched together, but only one video at a time.
  const active = $derived(items.filter(item => item.result.status === "exporting"));
  const activeFraction = $derived(active.reduce((total, item) => total + (item.fraction ?? 0), 0));
  const activity = $derived.by(() => {
    if (stopping) return "Cancelling export…";
    if (active.length === 0) return "Preparing export…";
    if (active.length > 1) return `Stitching ${active.length} photos…`;
    const [item] = active;
    return `Stitching ${item.name}…${item.kind === "insv" ? ` ${Math.round((item.fraction ?? 0) * 100)}%` : ""}`;
  });
  const remaining = $derived(items.length - exported - skipped);
  const otherResults = $derived([[skipped, "skipped"], [failed, "failed"], [cancelled, "cancelled"]]
    .filter(([count]) => count).map(([count, label]) => `${count} ${label}`).join(" · "));
  const videos = $derived(items.filter(item => item.kind === "insv").length);
  const covered = $derived(items.filter(item => item.cover).length);
  const photos = $derived(items.length - videos);
  const noun = $derived(videos === 0 ? "photo" : videos === items.length ? "video" : "file");

  onMount(() => dialog.showModal());

  // Wait for native progress before cancelling so the export worker has
  // registered its cancellation token. Preserve completed results in the dialog.
  $effect(() => {
    if (deviceRemoved && running && started) {
      untrack(() => {
        if (!stopping) void stopExport();
      });
    }
  });

  async function chooseDestination() {
    choosing = true;
    error = "";
    try {
      const path = await open({ directory: true, multiple: false, title: "Choose export folder", defaultPath: folder || undefined });
      if (typeof path === "string") {
        folder = path;
        onDestinationChange(path);
      }
    } catch (reason) {
      error = String(reason);
    } finally {
      choosing = false;
    }
  }

  // Progress updates and the final results both report finished files.
  function finish(item: Item, result: ExportResult) {
    if (result.status === "exported" && item.result.status !== "exported") {
      exportedFolder = folder;
      onExported(item, result.output);
    }
    item.result = result;
  }

  async function openFolder() {
    error = "";
    try {
      await invoke("open_folder", { path: exportedFolder });
    } catch (reason) {
      error = String(reason);
    }
  }

  // Photos with a cover of their own keep it.
  function coverFor(item: Item) {
    return item.kind === "insp" ? item.cover ?? (coverAll ? latestCover : null) : null;
  }

  async function startExport() {
    if (deviceRemoved || running || choosing || !folder || !remaining) return;
    const isDone = (item: Item) => item.result.status === "exported" || item.result.status === "skipped";
    const pending = items.filter(item => !isDone(item));
    // Send every file, as the names of the others depend on finished ones.
    const inputs = items.map(item => ({ path: item.path, correction: item.correction, cover: coverFor(item), adjustments: item.adjustments, done: isDone(item) }));
    for (const item of pending) { item.result = { status: "pending" }; item.fraction = 0; }
    const request = ++run;
    running = true;
    started = false;
    stopping = false;
    attempted = true;
    error = "";
    const onUpdate = new Channel<ExportUpdate>();
    onUpdate.onmessage = update => {
      if (!running || run !== request) return;
      const item = items[update.index];
      if (update.type === "started") {
        started = true;
        item.result = { status: "exporting" };
      } else if (update.type === "progress") {
        item.fraction = Math.max(0, Math.min(1, update.fraction));
      } else {
        finish(item, update.result);
      }
    };
    try {
      const results = await invoke<(ExportResult | null)[]>("export_batch", {
        inputs,
        destination: folder,
        existing,
        onUpdate,
      });
      results.forEach((result, index) => { if (result) finish(items[index], result); });
    } catch (reason) {
      error = String(reason);
      for (const item of pending) {
        if (item.result.status === "exporting") item.result = { status: "failed", error };
      }
    } finally {
      running = false;
      stopping = false;
    }
  }

  async function stopExport() {
    stopping = true;
    try {
      await invoke("cancel_export");
    } catch (reason) {
      error = String(reason);
      stopping = false;
    }
  }

  function closeDialog() {
    if (running || choosing) return;
    dialog.close();
    onClose();
  }

  function dismiss(event: Event) {
    event.preventDefault();
    closeDialog();
  }
</script>

<dialog bind:this={dialog} aria-labelledby="export-title" oncancel={dismiss}>
  <header>
    <div>
      <h2 id="export-title">Export {items.length === 1 ? noun : `${items.length} ${noun}s`}</h2>
      <p>{videos === 0 ? "Full-resolution 360° JPEG · Automatic horizon leveling" : videos === items.length ? "Full-resolution 360° MP4 · Audio and initial horizon leveling" : "Full-resolution 360° JPEG and MP4"}</p>
    </div>
    <button class="close" aria-label="Close export" disabled={running || choosing} onclick={closeDialog}>×</button>
  </header>

  <section class="destination">
    <h3>Destination folder</h3>
    <div class="folder-picker">
      <span class="folder-path" title={folder || undefined}>{folder || "Choose where to save your exports"}</span>
      <button class="secondary" disabled={running || choosing || remaining === 0} onclick={chooseDestination}>{choosing ? "Choosing…" : folder ? "Change" : "Choose folder"}</button>
    </div>
    <fieldset disabled={running || choosing || remaining === 0}>
      <legend>If a file already exists</legend>
      <label><input type="radio" value="skip" bind:group={existing} /> Skip</label>
      <label><input type="radio" value="keepBoth" bind:group={existing} /> Keep both</label>
    </fieldset>
    <p>{existing === "skip" ? "Files that are already in the folder are not exported again." : "A new export gets a number if its name is taken, such as photo-2.jpg."} Existing files are never replaced.</p>
    {#if photos > covered}
      <fieldset disabled={running || choosing || remaining === 0}>
        <legend>Hide the bottom</legend>
        <label><input type="radio" value={false} bind:group={coverAll} /> {photos === 1 ? "No" : "Only where set"}</label>
        <label><input type="radio" value={true} bind:group={coverAll} /> {photos === 1 ? "Yes" : "All photos"}</label>
      </fieldset>
      <p>{#if coverAll}{covered ? "Photos without a cover of their own get" : photos === 1 ? "The photo gets" : "Every photo gets"} {coverLabel(latestCover)}. Change it with Hide bottom… in the 360° preview.
        {:else if covered}{covered} of {photos} photos {covered === 1 ? "has" : "have"} a cover.
        {:else}Covers the tripod or hand with a round blur or your logo.{/if}</p>
    {/if}
  </section>

  {#if attempted}
    <section class="progress" aria-live="polite">
      <div class="progress-heading"><strong>{exported} of {items.length} exported</strong><span>{otherResults}</span></div>
      <progress max={items.length} value={exported + skipped + failed + activeFraction} aria-label="Files processed"></progress>
      {#if running}<p>{activity}</p>{/if}
    </section>
  {/if}

  <div class="photos" aria-label="Files to export">
    {#each items as item (item.path)}
      <div class="photo-row">
        <div class="file-details">
          <strong title={item.name}>{item.name}</strong>
          {#if item.result.status === "exported"}
            <small title={item.result.output}>{item.result.width} × {item.result.height} · {item.result.output}</small>
          {:else if item.result.status === "skipped"}
            <small title={item.result.output}>Already exists · {item.result.output}</small>
          {:else if item.result.status === "failed"}
            <small class="failure">{item.result.error}</small>
          {:else}
            <small>{item.name.replace(/\.(insp|insv)$/i, item.kind === "insv" ? ".mp4" : ".jpg")}</small>
          {/if}
        </div>
        <span class={["status", item.result.status]}>
          {#if item.result.status === "exported"}Saved
          {:else if item.result.status === "skipped"}Skipped
          {:else if item.result.status === "failed"}Failed
          {:else if item.result.status === "exporting"}Stitching…
          {:else if item.result.status === "cancelled"}Cancelled
          {:else}Pending{/if}
        </span>
      </div>
    {/each}
  </div>

  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if deviceRemoved}<p class="error" role="alert">Export storage was disconnected or unmounted. Completed exports are kept. Reconnect the storage and select your files again.</p>{/if}
  {#if attempted && !running && remaining > 0 && !deviceRemoved}<p class="retry-note">You can change the destination and retry unfinished files. Completed exports will be kept.</p>{/if}

  <footer>
    {#if exportedFolder}<button class="secondary open-folder" title={exportedFolder} onclick={openFolder}>Open folder</button>{/if}
    {#if running}
      <button class="secondary" disabled={!started || stopping} onclick={stopExport}>{stopping ? "Cancelling…" : "Cancel export"}</button>
    {:else}
      <button class="secondary" disabled={choosing} onclick={closeDialog}>{attempted ? "Close" : "Cancel"}</button>
      {#if remaining > 0}
        <button class="primary" disabled={!folder || choosing || deviceRemoved} onclick={startExport}>{attempted ? `Retry ${remaining} ${noun}${remaining === 1 ? "" : "s"}` : `Export ${remaining === 1 ? noun : `${remaining} ${noun}s`}`}</button>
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
  fieldset { display: flex; align-items: center; gap: 16px; margin: 14px 0 6px; padding: 0; border: 0; font-size: 12px; }
  legend { float: left; padding: 0; font-weight: 600; }
  fieldset label { display: flex; align-items: center; gap: 6px; cursor: pointer; }
  fieldset input { margin: 0; accent-color: var(--accent, #a9c0ff); }
  fieldset:disabled label { cursor: default; opacity: .6; }
  .progress { padding: 0 20px 14px; }
  .progress-heading { display: flex; justify-content: space-between; gap: 8px; font-size: 12px; }
  .progress-heading span { color: var(--text-muted, #a0aabb); }
  progress { display: block; width: 100%; height: 8px; accent-color: var(--accent, #a9c0ff); margin: 10px 0 6px; }
  .photos { min-height: 0; overflow-y: auto; margin: 0 20px; border: 1px solid var(--border, #35404f); border-radius: 6px; }
  .photo-row { display: flex; align-items: flex-start; gap: 14px; padding: 11px 12px; background: var(--surface, #171c24); }
  .photo-row + .photo-row { border-top: 1px solid var(--border, #303844); }
  .file-details { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 5px; }
  .file-details strong, .file-details small:not(.failure) { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .file-details strong { font-size: 13px; font-weight: 550; }
  .file-details small { color: var(--text-muted, #98a5b9); font-size: 11px; }
  .file-details .failure, .error { color: var(--error, #ffb4a9); overflow-wrap: anywhere; }
  .status { font-size: 11px; padding: 3px 6px; border-radius: 4px; background: var(--control, #293443); color: var(--text-secondary, #bdcce8); white-space: nowrap; }
  .status.exported { color: var(--success, #a5dfc7); background: var(--success-background, #233c35); }
  .status.failed { color: var(--error, #ffb4a9); background: var(--error-background, #462d30); }
  .status.exporting { color: var(--link, #c9d8ff); background: var(--selected-strong, #324a73); }
  .retry-note, .error { padding: 12px 20px 0; }
  .open-folder { margin-right: auto; }
  footer { justify-content: flex-end; margin-top: 16px; border-top: 1px solid var(--border, #303844); }
</style>
