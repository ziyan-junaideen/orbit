<script lang="ts">
  import { onMount } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { invoke } from "@tauri-apps/api/core";
  import { open } from "@tauri-apps/plugin-dialog";
  import ExportDialog from "./ExportDialog.svelte";

  type Source = { name: string; mountPath: string; browsePath: string };
  type Entry = { name: string; path: string; kind: "folder" | "insp" | "insv" | "jpeg"; size: number };
  type Folder = { path: string; parent: string | null; entries: Entry[] };
  type Preview = { url: string; width: number; height: number; isPanorama: boolean };
  type ViewMode = "sphere" | "flat" | "original";
  type PreviewKind = "original" | "panorama";
  type PreviewJob = { request: number; entry: Entry; kind: PreviewKind };

  let sources = $state<Source[]>([]);
  let folder = $state<Folder | null>(null);
  let selected = $state<Entry | null>(null);
  const checkedPaths = new SvelteSet<string>();
  let exportEntries = $state<Entry[] | null>(null);
  let exportDestination = $state("");
  let original = $state<Preview | null>(null);
  let panorama = $state<Preview | null>(null);
  let viewMode = $state<ViewMode>("original");
  let expanded = $state(false);
  let sourceError = $state("");
  let folderError = $state("");
  let originalError = $state("");
  let panoramaError = $state("");
  let loadingFolder = $state(false);
  let folderRequest = 0;
  let previewRequest = 0;
  let pendingPreview: PreviewJob | null = null;
  let processingPreview = false;

  const previewKind = $derived<PreviewKind>(selected?.kind === "insp" && viewMode !== "original" ? "panorama" : "original");
  const preview = $derived(previewKind === "panorama" ? panorama : original);
  const previewError = $derived(previewKind === "panorama" ? panoramaError : originalError);
  const loadingPreview = $derived(!!selected && selected.kind !== "insv" && !preview && !previewError);
  const hasPanorama = $derived(selected?.kind === "insp" || original?.isPanorama === true);
  const inspEntries = $derived(folder?.entries.filter(entry => entry.kind === "insp") ?? []);
  const checkedEntries = $derived(inspEntries.filter(entry => checkedPaths.has(entry.path)));
  const exportable = $derived(checkedEntries.length ? checkedEntries : selected?.kind === "insp" ? [selected] : []);

  async function refreshSources() {
    try {
      sources = await invoke<Source[]>("mounted_sources");
      sourceError = "";
    } catch (error) {
      sourceError = String(error);
    }
  }

  async function browse(path: string) {
    const request = ++folderRequest;
    resetPreview();
    selected = null;
    checkedPaths.clear();
    expanded = false;
    folderError = "";
    loadingFolder = true;
    try {
      const result = await invoke<Folder>("list_folder", { path });
      if (request === folderRequest) folder = result;
    } catch (error) {
      if (request === folderRequest) folderError = String(error);
    } finally {
      if (request === folderRequest) loadingFolder = false;
    }
  }

  async function chooseFolder() {
    try {
      const path = await open({ directory: true, multiple: false, title: "Open a media folder" });
      if (typeof path === "string") await browse(path);
    } catch (error) {
      folderError = String(error);
    }
  }

  function resetPreview() {
    ++previewRequest;
    pendingPreview = null;
    original = null;
    panorama = null;
    originalError = "";
    panoramaError = "";
  }

  function select(entry: Entry) {
    if (entry.kind === "folder") return browse(entry.path);
    resetPreview();
    selected = entry;
    viewMode = entry.kind === "insp" ? "sphere" : "original";
    if (entry.kind === "insv") return;
    requestPreview(entry.kind === "insp" ? "panorama" : "original");
  }

  function toggleChecked(path: string, checked: boolean) {
    if (checked) checkedPaths.add(path);
    else checkedPaths.delete(path);
  }

  function selectAll(checked: boolean) {
    checkedPaths.clear();
    if (checked) for (const entry of inspEntries) checkedPaths.add(entry.path);
  }

  function changeView(mode: ViewMode) {
    viewMode = mode;
    requestPreview(selected?.kind === "insp" && mode !== "original" ? "panorama" : "original");
  }

  function requestPreview(kind: PreviewKind) {
    if (!selected || selected.kind === "insv") return;
    if (kind === "panorama" ? panorama : original) {
      pendingPreview = null;
      return;
    }
    if (kind === "panorama") panoramaError = "";
    else originalError = "";
    pendingPreview = { request: previewRequest, entry: selected, kind };
    if (!processingPreview) void processPreviews();
  }

  async function processPreviews() {
    processingPreview = true;
    // Keep only the latest pending selection while a native stitch is running.
    // Stale results cannot replace the photo currently selected by the user.
    while (pendingPreview) {
      const job: PreviewJob = pendingPreview;
      pendingPreview = null;
      if (job.request !== previewRequest || (job.kind === "panorama" ? panorama : original)) continue;
      try {
        const command = job.kind === "panorama" ? "panorama_preview" : "photo_preview";
        const result = await invoke<Preview>(command, { path: job.entry.path });
        if (job.request !== previewRequest) continue;
        if (job.kind === "panorama") panorama = result;
        else {
          original = result;
          if (job.entry.kind === "jpeg" && result.isPanorama) viewMode = "sphere";
        }
      } catch (error) {
        if (job.request !== previewRequest) continue;
        if (job.kind === "panorama") panoramaError = String(error);
        else originalError = String(error);
      }
    }
    processingPreview = false;
  }

  function sizeLabel(size: number) {
    return size >= 1024 * 1024
      ? `${(size / (1024 * 1024)).toFixed(1)} MB`
      : `${Math.max(1, Math.round(size / 1024))} KB`;
  }

  onMount(() => {
    void refreshSources();
    window.addEventListener("focus", refreshSources);
    return () => window.removeEventListener("focus", refreshSources);
  });
</script>

<svelte:head>
  <title>Orbit — 360° media</title>
</svelte:head>
<svelte:window onkeydown={(event) => {
  if (event.key === "Escape" && expanded && !exportEntries) expanded = false;
}} />

<div class="app">
  <header class="toolbar">
    <div class="brand"><img src="/favicon.png" alt="" /> <span>Orbit</span></div>
    <span class="subtitle">360° media workspace</span>
    <button class="secondary" onclick={chooseFolder}>Open folder</button>
    <button class="primary" disabled={!exportable.length || loadingFolder} onclick={() => exportEntries = [...exportable]}>{checkedEntries.length ? `Export ${checkedEntries.length} selected` : exportable.length ? "Export photo" : "Export"}</button>
  </header>

  <div class={["workspace", { expanded }]}>
    <aside class="sidebar">
      <div class="section-heading"><h2>Devices</h2><button class="text-button" onclick={refreshSources} title="Refresh mounted devices">Refresh</button></div>
      {#if sourceError}
        <p class="error" role="alert">{sourceError}</p>
      {:else if sources.length === 0}
        <p class="muted source-empty">Connect a camera or mount a memory card to browse it here.</p>
      {:else}
        {#each sources as source (source.mountPath)}
          <button class={["source", { active: folder?.path.startsWith(source.mountPath + "/") || folder?.path === source.mountPath }]} onclick={() => browse(source.browsePath)}>
            <span class="device-symbol" aria-hidden="true">▣</span>
            <span class="source-label"><strong>{source.name}</strong><small title={source.mountPath}>{source.mountPath}</small></span>
          </button>
        {/each}
      {/if}
      <div class="sidebar-footer"><span class="status-dot"></span> Local library</div>
    </aside>

    <section class="browser" aria-label="Media browser">
      <div class="browser-header">
        <h2>Library</h2>
        {#if folder}
          <p class="path" title={folder.path}>{folder.path}</p>
          <div class="browser-actions">
            <button class="text-button" disabled={!folder.parent || loadingFolder} onclick={() => folder?.parent && browse(folder.parent)}>↑ Parent folder</button>
            <button class="text-button" disabled={loadingFolder} onclick={() => folder && browse(folder.path)}>Refresh</button>
          </div>
          {#if inspEntries.length}
            <label class="select-all"><input type="checkbox" checked={checkedEntries.length === inspEntries.length} indeterminate={checkedEntries.length > 0 && checkedEntries.length < inspEntries.length} disabled={loadingFolder} onchange={event => selectAll(event.currentTarget.checked)} /> Select all INSP photos</label>
          {/if}
        {/if}
      </div>
      {#if folderError}
        <p class="error" role="alert">{folderError}</p>
      {/if}
      <div class="items" aria-busy={loadingFolder}>
        {#if loadingFolder}
          <p class="muted padded">Reading folder…</p>
        {:else if !folder}
          <p class="muted padded">Open a folder or select a mounted device.</p>
        {:else if folder.entries.length === 0}
          <p class="muted padded">No supported media in this folder.</p>
        {:else}
          {#each folder.entries as entry (entry.path)}
            <div class="file-row">
              {#if entry.kind === "insp"}
                <input class="file-check" type="checkbox" checked={checkedPaths.has(entry.path)} aria-label={`Select ${entry.name} for export`} onchange={event => toggleChecked(entry.path, event.currentTarget.checked)} />
              {:else if inspEntries.length}<span class="selection-spacer" aria-hidden="true"></span>{/if}
              <button class={["file", { active: selected?.path === entry.path }]} onclick={() => select(entry)}>
                <span class={["file-icon", { directory: entry.kind === "folder" }]} aria-hidden="true">{entry.kind === "folder" ? "DIR" : entry.kind === "jpeg" ? "JPG" : entry.kind.toUpperCase()}</span>
                <span class="file-label"><strong title={entry.name}>{entry.name}</strong><small>{entry.kind === "folder" ? "Folder" : sizeLabel(entry.size)}</small></span>
              </button>
            </div>
          {/each}
        {/if}
      </div>
      <footer class="browser-footer">{folder ? `${folder.entries.length} items${checkedEntries.length ? ` · ${checkedEntries.length} selected` : ""}` : "No folder selected"}</footer>
    </section>

    <main class="viewer" aria-label="Photo preview">
      <div class="viewer-header">
        <h2>Preview</h2>
        <div class="viewer-actions">
          {#if hasPanorama}
            <div class="view-modes" role="group" aria-label="Preview mode">
              <button class={{ active: viewMode === "sphere" }} aria-pressed={viewMode === "sphere"} onclick={() => changeView("sphere")}>360°</button>
              <button class={{ active: viewMode === "flat" }} aria-pressed={viewMode === "flat"} onclick={() => changeView("flat")}>Flat</button>
              {#if selected?.kind === "insp"}
                <button class={{ active: viewMode === "original" }} aria-pressed={viewMode === "original"} onclick={() => changeView("original")}>Original</button>
              {/if}
            </div>
          {:else if selected}
            <span class="kind">{selected.kind.toUpperCase()}</span>
          {/if}
          {#if selected || expanded}
            <button class="text-button expand" aria-pressed={expanded} title={expanded ? "Restore library (Esc)" : "Expand preview"} onclick={() => expanded = !expanded}>{expanded ? "Library" : "Expand"}</button>
          {/if}
        </div>
      </div>
      <div class={["canvas", { spherical: viewMode === "sphere" && !!preview }]} aria-busy={loadingPreview}>
        {#if loadingPreview}
          <div class="empty" role="status"><span class="spinner"></span><p>{previewKind === "panorama" ? "Stitching 360° preview…" : "Loading photo…"}</p></div>
        {:else if previewError}
          <div class="empty">
            <p class="error" role="alert">{previewError}</p>
            <button class="text-button" onclick={() => requestPreview(previewKind)}>Retry</button>
            {#if previewKind === "panorama"}<button class="text-button" onclick={() => changeView("original")}>View original</button>{/if}
          </div>
        {:else if preview && selected}
          {#if viewMode === "sphere" && preview.isPanorama}
            {#key preview.url}
              {#await import("./PanoramaViewer.svelte")}
                <div class="empty" role="status"><p>Loading 360° viewer…</p></div>
              {:then { default: PanoramaViewer }}
                <PanoramaViewer url={preview.url} name={selected.name} />
              {:catch}
                <div class="empty"><p class="error" role="alert">Could not load the 360° viewer.</p><button class="text-button" onclick={() => changeView("flat")}>View flat panorama</button></div>
              {/await}
            {/key}
          {:else}
            <img class="photo" src={preview.url} alt={`Preview of ${selected.name}`} />
          {/if}
        {:else if selected?.kind === "insv"}
          <div class="empty"><div class="empty-icon" aria-hidden="true">▷</div><h3>Video selected</h3><p>INSV video playback is planned.</p></div>
        {:else}
          <div class="empty"><div class="empty-icon" aria-hidden="true">◉</div><h3>No photo selected</h3><p>Select an INSP or JPEG photo from the library.</p></div>
        {/if}
      </div>
      {#if selected}
        <div class="photo-info">
          <strong title={selected.name}>{selected.name}</strong>
          <span>{preview ? `${preview.width} × ${preview.height} px${previewKind === "panorama" ? " preview" : ""} · ` : ""}{sizeLabel(selected.size)}</span>
          {#if selected.kind === "insp"}
            <span class="notice">{viewMode === "original" ? "Original dual-fisheye photo" : "Stitched panorama"}</span>
          {/if}
        </div>
      {/if}
    </main>
  </div>
</div>

{#if exportEntries}
  <ExportDialog photos={exportEntries} destination={exportDestination} onDestinationChange={path => exportDestination = path} onClose={() => exportEntries = null} />
{/if}

<style>
  :global(*) { box-sizing: border-box; }
  :global(html) { color-scheme: dark; background: #11151b; }
  :global(body) { margin: 0; font-family: Inter, system-ui, sans-serif; color: #e0e5ef; font-size: 13px; }
  :global(button) { font: inherit; cursor: pointer; color: inherit; }
  :global(button:focus-visible) { outline: 2px solid #8ca9ff; outline-offset: -2px; }
  :global(button:disabled) { cursor: default; opacity: .45; }
  .app { height: 100vh; display: flex; flex-direction: column; overflow: hidden; }
  .toolbar { display: flex; align-items: center; gap: 14px; height: 58px; flex-shrink: 0; padding: 0 20px; background: #171c24; border-bottom: 1px solid #303844; }
  .brand { display: flex; align-items: center; gap: 9px; font-size: 20px; font-weight: 700; letter-spacing: -.04em; }
  .brand img { width: 30px; height: 30px; }
  .subtitle { color: #a0aabb; margin-right: auto; }
  .primary { border: 0; border-radius: 5px; background: #a9c0ff; color: #152344; font-weight: 650; padding: 9px 16px; }
  .primary:hover { background: #c2d1ff; }
  .secondary { border: 1px solid #415068; border-radius: 5px; background: #242e3d; color: #d8dfe9; font-weight: 600; padding: 8px 15px; }
  .secondary:hover { background: #303e51; }
  .workspace { display: grid; grid-template-columns: 206px 300px minmax(0, 1fr); flex: 1; min-height: 0; }
  .workspace.expanded { grid-template-columns: minmax(0, 1fr); }
  .expanded .sidebar, .expanded .browser { display: none; }
  .sidebar, .browser, .viewer { min-width: 0; min-height: 0; display: flex; flex-direction: column; }
  .sidebar { background: #171c24; border-right: 1px solid #303844; padding: 15px 10px 10px; overflow: auto; }
  .section-heading, .browser-actions { display: flex; align-items: center; justify-content: space-between; gap: 5px; }
  .section-heading { padding: 0 7px 12px; }
  h2 { margin: 0; color: #d8dfe9; font-size: 12px; font-weight: 650; letter-spacing: .07em; text-transform: uppercase; }
  .text-button { border: 0; background: transparent; color: #9db7ff; padding: 4px; font-size: 12px; }
  .text-button:hover:not(:disabled) { text-decoration: underline; }
  .source, .file { display: flex; align-items: center; text-align: left; border: 1px solid transparent; background: transparent; border-radius: 5px; width: 100%; min-width: 0; gap: 10px; padding: 9px; }
  .source:hover, .file:hover { background: #242e3d; }
  .source.active, .file.active { background: #263957; border-color: #415b91; }
  .source-label, .file-label { display: flex; flex: 1; flex-direction: column; gap: 4px; min-width: 0; }
  .source-label strong, .source-label small, .file-label strong, .photo-info strong { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  strong { font-weight: 550; }
  small, .muted, .path { color: #98a5b9; }
  small { font-size: 11px; }
  .device-symbol { color: #9db7ff; font-size: 19px; }
  .source-empty { padding: 0 7px; line-height: 1.6; }
  .sidebar-footer { display: flex; align-items: center; padding: 12px 8px 3px; gap: 7px; margin-top: auto; color: #98a5b9; font-size: 11px; }
  .status-dot { background: #88cbb0; width: 7px; height: 7px; border-radius: 50%; }
  .browser { background: #1b2029; border-right: 1px solid #303844; }
  .browser-header { border-bottom: 1px solid #303844; padding: 17px 15px 12px; }
  .path { margin: 10px 0 3px; font-size: 11px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; direction: rtl; text-align: left; }
  .items { overflow-y: auto; flex: 1; padding: 8px; }
  .padded { margin: 8px; line-height: 1.6; }
  .select-all { display: flex; align-items: center; gap: 7px; margin: 10px 0 0; color: #b9c5d8; font-size: 12px; }
  input[type="checkbox"] { margin: 0; width: 15px; height: 15px; flex-shrink: 0; accent-color: #a9c0ff; cursor: pointer; }
  .file-row { display: flex; align-items: center; gap: 5px; }
  .file-row .file { flex: 1; }
  .file-row .file-check { margin-left: 4px; }
  .selection-spacer { flex: 0 0 19px; }
  .file-icon { display: grid; place-items: center; flex: 0 0 38px; height: 32px; font-size: 10px; letter-spacing: .02em; font-weight: 650; color: #bad0ff; background: #2b364a; border: 1px solid #3e4d67; border-radius: 4px; }
  .file-icon.directory { color: #b1d7cd; background: #263c3c; border-color: #3b5351; }
  .browser-footer { border-top: 1px solid #303844; padding: 11px 15px; color: #98a5b9; font-size: 11px; }
  .viewer { background: #11151b; }
  .viewer-header { display: flex; align-items: center; justify-content: space-between; gap: 8px; min-height: 59px; padding: 10px 20px; border-bottom: 1px solid #303844; }
  .viewer-actions { display: flex; align-items: center; gap: 9px; }
  .expand { white-space: nowrap; }
  .view-modes { display: flex; gap: 2px; background: #202733; padding: 3px; border: 1px solid #35404f; border-radius: 6px; }
  .view-modes button { background: transparent; border: 0; padding: 6px 11px; border-radius: 4px; color: #a0aabb; font-size: 12px; }
  .view-modes button:hover { color: #e0e5ef; }
  .view-modes button.active { background: #384c70; color: #e1ebff; }
  .kind { font-size: 10px; color: #bdcce8; background: #293443; padding: 3px 7px; border-radius: 3px; }
  .canvas { flex: 1; min-height: 0; display: grid; grid-template: minmax(0, 1fr) / minmax(0, 1fr); place-items: center; padding: 22px; overflow: hidden; }
  .canvas.spherical { padding: 0; }
  .photo { display: block; max-width: 100%; max-height: 100%; object-fit: contain; }
  .empty { text-align: center; max-width: 290px; color: #98a5b9; line-height: 1.65; }
  .empty h3 { color: #d8dfe9; font-size: 16px; margin: 13px 0 4px; font-weight: 600; }
  .empty p { margin: 0; }
  .empty-icon { color: #a9c0ff; font-size: 36px; margin: 0 auto; width: 70px; height: 70px; line-height: 67px; border-radius: 50%; border: 1px solid #35465e; background: #1b2433; }
  .spinner { display: block; width: 24px; height: 24px; margin: 0 auto 12px; border: 2px solid #35465e; border-top-color: #a9c0ff; border-radius: 50%; animation: spin .8s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .spinner { animation: none; } }
  .photo-info { display: flex; flex-direction: column; gap: 6px; padding: 15px 20px; border-top: 1px solid #303844; color: #98a5b9; font-size: 12px; }
  .photo-info strong { color: #e1e6ef; font-size: 13px; }
  .notice { color: #aec4ff; }
  .error { color: #ffb4a9; overflow-wrap: anywhere; padding: 7px 12px; }
  @media (max-width: 900px) { .workspace { grid-template-columns: 160px 238px minmax(0, 1fr); } .subtitle { display: none; } .brand { margin-right: auto; } .canvas { padding: 12px; } .canvas.spherical { padding: 0; } .viewer-header { padding-inline: 12px; } }
</style>
