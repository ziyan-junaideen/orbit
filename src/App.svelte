<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { version } from "../package.json";
  import licenseText from "../LICENSE?raw";
  import notices from "../THIRD_PARTY_NOTICES.md?raw";
  import { onMount } from "svelte";
  import { SvelteMap, SvelteSet } from "svelte/reactivity";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import ExportDialog from "./ExportDialog.svelte";
  import { formatDuration, type VideoDetails } from "./video";

  let about: HTMLDialogElement;

  type Source = { id: string; name: string; mountPath: string | null; browsePath: string | null; devicePath: string | null };
  type MediaDetails = { dimensions: [number, number]; captureDate: string | null; duration?: number; frameRate?: number };
  type Entry = { name: string; path: string; kind: "folder" | "insp" | "insv" | "jpeg"; size: number; modifiedAt: number | null } & Partial<MediaDetails>;
  type Thumbnail = { url: string; details: MediaDetails };
  type Folder = { path: string; parent: string | null; entries: Entry[] };
  type Preview = { url: string; width: number; height: number; isPanorama: boolean };
  type ViewMode = "sphere" | "flat" | "original";
  type PreviewKind = "original" | "panorama";
  type PreviewJob = { request: number; entry: Entry; kind: PreviewKind };
  type MediaFilter = "all" | "insp" | "jpeg" | "insv";
  type SortMode = "name-asc" | "name-desc" | "date-desc" | "date-asc" | "size-desc" | "size-asc";

  let sources = $state<Source[]>([]);
  let folder = $state<Folder | null>(null);
  let selected = $state<Entry | null>(null);
  const checkedPaths = new SvelteSet<string>();
  const thumbnails = new SvelteMap<string, string | null>();
  const thumbnailNodes = new Map<HTMLElement, string>();
  const visibleThumbnails = new Set<string>();
  const indexedPaths = new Set<string>();
  let metadataCount = $state(0);
  let metadataCursor = 0;
  const thumbnailCacheLimit = 256;
  let thumbnailObserver: IntersectionObserver | null = null;
  let processingLibrary = false;
  let itemsElement: HTMLDivElement;
  let search = $state("");
  let mediaFilter = $state<MediaFilter>("all");
  let sortMode = $state<SortMode>("name-asc");
  const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
  let exportEntries = $state<Entry[] | null>(null);
  let exportDestination = $state("");
  let exportDeviceRemoved = $state(false);
  let original = $state<Preview | null>(null);
  let panorama = $state<Preview | null>(null);
  let viewMode = $state<ViewMode>("original");
  let expanded = $state(false);
  let sourceError = $state("");
  let mountError = $state("");
  let mountingDevice = $state<string | null>(null);
  let refreshingSources = false;
  let sourcesRefreshPending = false;
  let folderError = $state("");
  let originalError = $state("");
  let panoramaError = $state("");
  let loadingFolder = $state(false);
  let folderRequest = 0;
  let pendingFolderPath: string | null = null;
  let previewRequest = 0;
  let pendingPreview: PreviewJob | null = null;
  let processingPreview = false;

  const previewKind = $derived<PreviewKind>(selected?.kind === "insp" && viewMode !== "original" ? "panorama" : "original");
  const preview = $derived(previewKind === "panorama" ? panorama : original);
  const previewError = $derived(previewKind === "panorama" ? panoramaError : originalError);
  const loadingPreview = $derived(!!selected && selected.kind !== "insv" && !preview && !previewError);
  const hasPanorama = $derived(selected?.kind === "insp" || original?.isPanorama === true);
  const filtered = $derived(!!search.trim() || mediaFilter !== "all");
  const mediaEntries = $derived(folder?.entries.filter(entry => entry.kind !== "folder") ?? []);
  const entriesByPath = $derived(new Map((folder?.entries ?? []).map(entry => [entry.path, entry])));
  const metadataComplete = $derived(metadataCount === mediaEntries.length);
  const shownEntries = $derived.by(() => {
    const query = search.trim().toLocaleLowerCase();
    // Keep date ordering stable during incremental metadata reads, then
    // switch from filesystem dates to capture dates when indexing finishes.
    const useCaptureDates = metadataComplete;
    return (folder?.entries ?? []).filter(entry =>
      entry.name.toLocaleLowerCase().includes(query) && (entry.kind === "folder" || mediaFilter === "all" || entry.kind === mediaFilter)
    ).sort((a, b) => compareEntries(a, b, sortMode, useCaptureDates));
  });
  const convertibleEntries = $derived(folder?.entries.filter(entry => entry.kind === "insp" || entry.kind === "insv") ?? []);
  const shownConvertibleEntries = $derived(shownEntries.filter(entry => entry.kind === "insp" || entry.kind === "insv"));
  const checkedEntries = $derived(convertibleEntries.filter(entry => checkedPaths.has(entry.path)));
  const checkedShownCount = $derived(shownConvertibleEntries.filter(entry => checkedPaths.has(entry.path)).length);
  const exportable = $derived(checkedEntries.length ? checkedEntries : (selected?.kind === "insp" || selected?.kind === "insv") ? [selected] : []);

  function withinMount(path: string | null | undefined, mount: string | null) {
    return !!path && !!mount && (path === mount || path.startsWith(mount + "/"));
  }

  async function refreshSources() {
    sourcesRefreshPending = true;
    if (refreshingSources) return;
    refreshingSources = true;
    try {
      while (sourcesRefreshPending) {
        sourcesRefreshPending = false;
        try {
          const next = await invoke<Source[]>("mounted_sources");
          const ids = new Set(next.map(source => source.id));
          const removed = sources.filter(source => source.mountPath && !ids.has(source.id));
          sources = next;
          sourceError = "";
          const active = removed.find(source => withinMount(pendingFolderPath ?? folder?.path, source.mountPath));
          if (active) {
            ++folderRequest;
            pendingFolderPath = null;
            loadingFolder = false;
            clearLibrary();
            folderError = `${active.name} was disconnected or unmounted. Reconnect it to browse its media.`;
          }
          if (exportEntries && removed.some(source =>
            exportEntries?.some(entry => withinMount(entry.path, source.mountPath)) ||
            withinMount(exportDestination, source.mountPath)
          )) exportDeviceRemoved = true;
        } catch (error) {
          sourceError = String(error);
        }
      }
    } finally {
      refreshingSources = false;
    }
  }

  async function openSource(source: Source) {
    mountError = "";
    if (source.browsePath) return browse(source.browsePath);
    if (!source.devicePath || mountingDevice) return;
    const request = folderRequest;
    mountingDevice = source.id;
    try {
      const path = await invoke<string>("mount_device", { devicePath: source.devicePath });
      await refreshSources();
      if (request === folderRequest) await browse(path);
    } catch (error) {
      mountError = String(error);
      void refreshSources();
    } finally {
      mountingDevice = null;
    }
  }

  function clearLibrary() {
    resetPreview();
    selected = null;
    folder = null;
    checkedPaths.clear();
    thumbnails.clear();
    visibleThumbnails.clear();
    indexedPaths.clear();
    metadataCount = 0;
    metadataCursor = 0;
    expanded = false;
  }

  async function browse(path: string, file: string | null = null) {
    const request = ++folderRequest;
    pendingFolderPath = path;
    if (path !== folder?.path) {
      search = "";
      mediaFilter = "all";
    }
    clearLibrary();
    folderError = "";
    loadingFolder = true;
    try {
      const result = await invoke<Folder>("list_folder", { path });
      if (request !== folderRequest) return;
      folder = result;
      if (file) {
        const entry = result.entries.find(item => item.path === file);
        if (entry) select(entry);
        else folderError = "The requested file is no longer available.";
      }
    } catch (error) {
      if (request === folderRequest) folderError = String(error);
    } finally {
      if (request === folderRequest) {
        pendingFolderPath = null;
        loadingFolder = false;
        void processLibraryMedia();
      }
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
    for (const entry of shownConvertibleEntries) toggleChecked(entry.path, checked);
  }

  function compareEntries(a: Entry, b: Entry, mode: SortMode, useCaptureDates: boolean) {
    const nameOrder = collator.compare(a.name, b.name);
    // Keep subfolders first in every sort order.
    if (a.kind === "folder" || b.kind === "folder") {
      if (a.kind !== b.kind) return a.kind === "folder" ? -1 : 1;
      return mode === "name-desc" ? -nameOrder : nameOrder;
    }
    if (mode === "name-desc") return -nameOrder;
    if (mode === "size-asc" || mode === "size-desc") {
      return (mode === "size-asc" ? a.size - b.size : b.size - a.size) || nameOrder;
    }
    if (mode === "date-asc" || mode === "date-desc") {
      const aDate = dateValue(a, useCaptureDates), bDate = dateValue(b, useCaptureDates);
      if (aDate === null) return bDate === null ? nameOrder : 1;
      if (bDate === null) return -1;
      return (mode === "date-asc" ? aDate - bDate : bDate - aDate) || nameOrder;
    }
    return nameOrder;
  }

  function dateValue(entry: Entry, useCaptureDates: boolean): number | null {
    const captured = useCaptureDates && entry.captureDate ? Date.parse(entry.captureDate.replace(" ", "T")) : NaN;
    return Number.isFinite(captured) ? captured : entry.modifiedAt ?? null;
  }

  function dateLabel(entry: Entry, detailed = false) {
    if (entry.captureDate) return detailed ? `Captured ${entry.captureDate}` : entry.captureDate.slice(0, 16);
    if (entry.modifiedAt != null) {
      const date = new Date(entry.modifiedAt);
      return `Modified ${detailed ? date.toLocaleString() : date.toLocaleDateString()}`;
    }
    return "";
  }

  function dimensionsLabel(entry: Entry) {
    return entry.dimensions ? `${entry.dimensions[0]} × ${entry.dimensions[1]}` : "";
  }

  function watchThumbnail(node: HTMLElement, path: string) {
    thumbnailNodes.set(node, path);
    thumbnailObserver?.observe(node);
    return () => {
      thumbnailObserver?.unobserve(node);
      thumbnailNodes.delete(node);
      visibleThumbnails.delete(path);
    };
  }

  function indexDetails(path: string, details?: MediaDetails) {
    const entry = entriesByPath.get(path);
    if (!entry) return;
    if (details) Object.assign(entry, details);
    if (indexedPaths.has(path)) return;
    indexedPaths.add(path);
    metadataCount = indexedPaths.size;
  }

  async function processLibraryMedia() {
    if (processingLibrary) return;
    processingLibrary = true;
    // One background library read at a time. Prioritize nearby thumbnails,
    // then index the remaining headers for capture-date sorting. Preview
    // and export requests pause the queue after the current read.
    try {
      while (!loadingFolder && !processingPreview && !exportEntries && !expanded && selected?.kind !== "insv") {
        const request = folderRequest;
        const thumbnailPath = [...visibleThumbnails].find(path => !thumbnails.has(path));
        const evict = thumbnails.size >= thumbnailCacheLimit ? [...thumbnails.keys()].find(path => !visibleThumbnails.has(path)) : undefined;
        if (thumbnailPath && (thumbnails.size < thumbnailCacheLimit || evict)) {
          if (evict) thumbnails.delete(evict);
          let result: Thumbnail | null = null;
          try {
            const command = entriesByPath.get(thumbnailPath)?.kind === "insv" ? "video_thumbnail" : "photo_thumbnail";
            result = await invoke<Thumbnail>(command, { path: thumbnailPath });
          } catch {
            // A corrupt or disconnected photo retains its file-type icon.
          }
          if (request === folderRequest) {
            thumbnails.set(thumbnailPath, result?.url ?? null);
            if (result) indexDetails(thumbnailPath, result.details);
          }
          continue;
        }
        while (metadataCursor < mediaEntries.length && indexedPaths.has(mediaEntries[metadataCursor].path)) metadataCursor++;
        const entry = mediaEntries[metadataCursor];
        if (!entry) break;
        metadataCursor++;
        let details: MediaDetails | undefined;
        try {
          details = await invoke<MediaDetails>(entry.kind === "insv" ? "video_metadata" : "photo_metadata", { path: entry.path });
        } catch {
          // Unreadable metadata leaves the filesystem date available.
        }
        if (request === folderRequest) indexDetails(entry.path, details);
      }
    } finally {
      processingLibrary = false;
    }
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
    void processLibraryMedia();
  }

  function sizeLabel(size: number) {
    return size >= 1024 * 1024
      ? `${(size / (1024 * 1024)).toFixed(1)} MB`
      : `${Math.max(1, Math.round(size / 1024))} KB`;
  }

  onMount(() => {
    thumbnailObserver = new IntersectionObserver(entries => {
      for (const entry of entries) {
        const path = thumbnailNodes.get(entry.target as HTMLElement);
        if (!path) continue;
        if (entry.isIntersecting) visibleThumbnails.add(path);
        else visibleThumbnails.delete(path);
      }
      void processLibraryMedia();
    }, { root: itemsElement, rootMargin: "200px 0px" });
    for (const node of thumbnailNodes.keys()) thumbnailObserver.observe(node);
    let disposed = false;
    let unlisten: (() => void) | undefined;
    let fallback: ReturnType<typeof setInterval> | undefined;
    void invoke<{ folder: string; file: string | null } | null>("launch_target")
      .then(target => {
        if (!disposed && folderRequest === 0 && target) return browse(target.folder, target.file);
      })
      .catch(error => {
        if (!disposed && folderRequest === 0) folderError = String(error);
      });
    // Register before reading the initial device list to avoid missing a
    // connection or unmount between the first query and subscription.
    void listen("devices-changed", refreshSources).then(stop => {
      if (disposed) stop();
      else unlisten = stop;
    }).catch(() => {
      if (!disposed) fallback = setInterval(refreshSources, 2000);
    }).finally(() => {
      if (!disposed) void refreshSources();
    });
    window.addEventListener("focus", refreshSources);
    return () => {
      disposed = true;
      unlisten?.();
      if (fallback) clearInterval(fallback);
      thumbnailObserver?.disconnect();
      window.removeEventListener("focus", refreshSources);
    };
  });
</script>

<svelte:head>
  <title>Orbit — 360° media</title>
</svelte:head>
<svelte:window onkeydown={(event) => {
  if (event.key === "Escape" && !about.open && expanded && !exportEntries) expanded = false;
}} />

<dialog bind:this={about} aria-labelledby="about-title">
  <h2 id="about-title">Orbit {version}</h2>
  <p>360° media workspace by Ziyan Junaideen</p>
  <p>Source code · github.com/ziyan-junaideen/orbit</p>
  <details>
    <summary>Mozilla Public License 2.0</summary>
    <pre>{licenseText}</pre>
  </details>
  <details>
    <summary>Third-party notices</summary>
    <pre>{notices}</pre>
  </details>
  <form method="dialog"><button class="secondary">Close</button></form>
</dialog>

<div class="app">
  <header class="toolbar">
    <button class="brand" aria-label="About Orbit" title="About Orbit" onclick={() => about.showModal()}>
      <img src="/favicon.png" alt="" /> <span>Orbit</span>
    </button>
    <span class="subtitle">360° media workspace</span>
    <button class="secondary" onclick={chooseFolder}>Open folder</button>
    <button class="primary" disabled={!exportable.length || loadingFolder} onclick={() => { exportDeviceRemoved = false; exportEntries = [...exportable]; }}>{checkedEntries.length ? `Export ${checkedEntries.length} selected` : exportable.length ? selected?.kind === "insv" ? "Export video" : "Export photo" : "Export"}</button>
  </header>

  <div class={["workspace", { expanded }]}>
    <aside class="sidebar">
      <div class="section-heading"><h2>Devices</h2><button class="text-button" onclick={refreshSources} title="Refresh mounted devices">Refresh</button></div>
      {#if sourceError}
        <p class="error" role="alert">{sourceError}</p>
      {/if}
      {#if mountError}<p class="error" role="alert">{mountError}</p>{/if}
      {#if sources.length === 0}
        <p class="muted source-empty">Connect a camera or memory card to browse it here.</p>
      {:else}
        {#each sources as source (source.id)}
          <button class={["source", { active: withinMount(folder?.path, source.mountPath) }]} disabled={!source.browsePath && !!mountingDevice} onclick={() => openSource(source)}>
            <span class="device-symbol" aria-hidden="true">▣</span>
            <span class="source-label"><strong>{source.name}</strong><small title={source.mountPath ?? undefined}>{source.mountPath ?? (mountingDevice === source.id ? "Mounting…" : "Click to mount")}</small></span>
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
          <div class="library-controls">
            <input class="search" type="search" aria-label="Search library" placeholder="Search filenames" bind:value={search} disabled={loadingFolder} />
            <div class="filters">
              <select aria-label="Media type" bind:value={mediaFilter} disabled={loadingFolder}>
                <option value="all">All media</option><option value="insp">INSP photos</option><option value="jpeg">JPEG photos</option><option value="insv">INSV videos</option>
              </select>
              <select aria-label="Sort library" bind:value={sortMode} disabled={loadingFolder}>
                <option value="name-asc">Name A–Z</option><option value="name-desc">Name Z–A</option><option value="date-desc">Newest first</option><option value="date-asc">Oldest first</option><option value="size-desc">Largest first</option><option value="size-asc">Smallest first</option>
              </select>
            </div>
          </div>
          {#if shownConvertibleEntries.length || checkedEntries.length}
            <div class="selection-actions">
              {#if shownConvertibleEntries.length}
                <label class="select-all"><input type="checkbox" checked={checkedShownCount === shownConvertibleEntries.length} indeterminate={checkedShownCount > 0 && checkedShownCount < shownConvertibleEntries.length} disabled={loadingFolder} onchange={event => selectAll(event.currentTarget.checked)} /> {shownConvertibleEntries.some(entry => entry.kind === "insv") ? (filtered ? "Select shown INSP/INSV files" : "Select all INSP/INSV files") : (filtered ? "Select shown INSP photos" : "Select all INSP photos")}</label>
              {/if}
              {#if checkedEntries.length}<button class="text-button" onclick={() => checkedPaths.clear()}>Clear</button>{/if}
            </div>
          {/if}
        {/if}
      </div>
      {#if folderError}
        <p class="error" role="alert">{folderError}</p>
      {/if}
      <div class="items" bind:this={itemsElement} aria-busy={loadingFolder}>
        {#if loadingFolder}
          <p class="muted padded">Reading folder…</p>
        {:else if !folder}
          <p class="muted padded">Open a folder or select a mounted device.</p>
        {:else if folder.entries.length === 0}
          <p class="muted padded">No supported media in this folder.</p>
        {:else if shownEntries.length === 0}
          <div class="padded"><p class="muted">No matching media.</p><button class="text-button" onclick={() => { search = ""; mediaFilter = "all"; }}>Clear filters</button></div>
        {:else}
          {#each shownEntries as entry (entry.path)}
            <div class="file-row">
              {#if entry.kind === "insp" || entry.kind === "insv"}
                <input class="file-check" type="checkbox" checked={checkedPaths.has(entry.path)} aria-label={`Select ${entry.name} for export`} onchange={event => toggleChecked(entry.path, event.currentTarget.checked)} />
              {:else if convertibleEntries.length}<span class="selection-spacer" aria-hidden="true"></span>{/if}
              <button class={["file", { active: selected?.path === entry.path }]} onclick={() => select(entry)}>
                {#if entry.kind !== "folder"}
                  <span class="file-thumbnail" {@attach node => watchThumbnail(node, entry.path)} aria-hidden="true">
                    {#if thumbnails.get(entry.path)}<img src={thumbnails.get(entry.path) ?? ""} alt="" />{:else}<span class="file-icon">{entry.kind === "jpeg" ? "JPG" : entry.kind.toUpperCase()}</span>{/if}
                  </span>
                {:else}
                  <span class={["file-icon", "file-thumbnail", { directory: entry.kind === "folder" }]} aria-hidden="true">DIR</span>
                {/if}
                <span class="file-label">
                  <strong title={entry.name}>{entry.name}</strong>
                  {#if entry.kind === "folder"}<small>Folder</small>{:else}
                    <small title={`${entry.kind.toUpperCase()} · ${dimensionsLabel(entry) ? `${dimensionsLabel(entry)} px · ` : ""}${sizeLabel(entry.size)}`}>{dimensionsLabel(entry) ? `${dimensionsLabel(entry)} · ` : ""}{sizeLabel(entry.size)}{entry.duration != null ? ` · ${formatDuration(entry.duration)}` : ""}</small>
                    {#if dateLabel(entry)}<small title={dateLabel(entry, true)}>{dateLabel(entry)}</small>{/if}
                  {/if}
                </span>
              </button>
            </div>
          {/each}
        {/if}
      </div>
      <footer class="browser-footer">
        {#if folder}
          <span>{filtered ? `${shownEntries.length} of ${folder.entries.length}` : folder.entries.length} items</span>
          {#if checkedEntries.length}<span>{checkedEntries.length} selected{checkedEntries.length > checkedShownCount ? ` (${checkedEntries.length - checkedShownCount} hidden)` : ""}</span>{/if}
          {#if !metadataComplete && !loadingFolder}<span class="index-status">Reading media details… {metadataCount}/{mediaEntries.length}</span>{/if}
        {:else}No folder selected{/if}
      </footer>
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
      <div class={["canvas", { spherical: (viewMode === "sphere" && !!preview) || selected?.kind === "insv" }]} aria-busy={loadingPreview}>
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
          {#key selected.path}
            {#await import("./VideoPreview.svelte")}
              <div class="empty" role="status"><p>Loading video viewer…</p></div>
            {:then { default: VideoPreview }}
              <VideoPreview path={selected.path} name={selected.name} suspended={!!exportEntries} onDetails={(details: VideoDetails) => selected && indexDetails(selected.path, details)} />
            {:catch}
              <div class="empty" role="alert">Could not load the video viewer.</div>
            {/await}
          {/key}
        {:else}
          <div class="empty"><div class="empty-icon" aria-hidden="true">◉</div><h3>No photo selected</h3><p>Select a photo or INSV video from the library.</p></div>
        {/if}
      </div>
      {#if selected}
        <div class="photo-info">
          <strong title={selected.name}>{selected.name}</strong>
          <span>{selected.dimensions ? `${dimensionsLabel(selected)} px · ` : preview && previewKind === "original" ? `${preview.width} × ${preview.height} px · ` : ""}{sizeLabel(selected.size)}{selected.duration != null ? ` · ${formatDuration(selected.duration)}` : ""}</span>
          {#if dateLabel(selected)}<span>{dateLabel(selected, true)}</span>{/if}
          {#if selected.kind === "insp"}
            <span class="notice">{viewMode === "original" ? "Original dual-fisheye photo" : `Stitched panorama${preview ? ` · ${preview.width} × ${preview.height} preview` : ""}`}</span>
          {/if}
        </div>
      {/if}
    </main>
  </div>
</div>

{#if exportEntries}
  <ExportDialog media={exportEntries} destination={exportDestination} deviceRemoved={exportDeviceRemoved} onDestinationChange={path => exportDestination = path} onClose={() => { exportEntries = null; void processLibraryMedia(); }} />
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
  dialog { width: min(550px, 85vw); color: #e0e5ef; background: #1b2029; border: 1px solid #415068; border-radius: 10px; padding: 22px; }
  dialog::backdrop { background: #080b12b8; }
  dialog h2 { margin: 0; font-size: 22px; }
  dialog p { user-select: text; }
  dialog summary { color: #a9c0ff; cursor: pointer; padding: 6px 0; }
  dialog pre { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 28vh; overflow: auto; font: 13px/1.5 monospace; user-select: text; }
  dialog form { text-align: right; margin-top: 16px; }
  .brand { background: transparent; border: 0; padding: 0; display: flex; align-items: center; gap: 9px; font-size: 20px; font-weight: 700; letter-spacing: -.04em; }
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
  .library-controls { display: grid; gap: 7px; margin-top: 10px; }
  .filters { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); gap: 6px; }
  .library-controls input, .library-controls select { min-width: 0; width: 100%; font: inherit; font-size: 12px; color: #d8dfe9; border: 1px solid #35404f; border-radius: 5px; background: #11151b; padding: 8px 7px; }
  .library-controls input::placeholder { color: #98a5b9; }
  .library-controls input:focus-visible, .library-controls select:focus-visible { outline: 2px solid #8ca9ff; outline-offset: -1px; }
  .path { margin: 10px 0 3px; font-size: 11px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; direction: rtl; text-align: left; }
  .items { overflow-y: auto; flex: 1; padding: 8px; }
  .padded { margin: 8px; line-height: 1.6; }
  .selection-actions { display: flex; align-items: center; justify-content: space-between; gap: 6px; margin-top: 10px; }
  .select-all { display: flex; align-items: center; gap: 7px; color: #b9c5d8; font-size: 12px; }
  input[type="checkbox"] { margin: 0; width: 15px; height: 15px; flex-shrink: 0; accent-color: #a9c0ff; cursor: pointer; }
  .file-row { display: flex; align-items: center; gap: 5px; }
  .file-row .file { flex: 1; }
  .file-row .file-check { margin-left: 4px; }
  .selection-spacer { flex: 0 0 19px; }
  .file-icon { display: grid; place-items: center; flex: 0 0 38px; height: 32px; font-size: 10px; letter-spacing: .02em; font-weight: 650; color: #bad0ff; background: #2b364a; border: 1px solid #3e4d67; border-radius: 4px; }
  .file-thumbnail { display: grid; place-items: center; flex: 0 0 76px; height: 45px; overflow: hidden; border-radius: 4px; background: #11151b; }
  .file-thumbnail img { width: 100%; height: 100%; object-fit: contain; }
  .file-thumbnail .file-icon { width: 100%; height: 100%; }
  .file-icon.file-thumbnail { background: #2b364a; }
  .file-icon.directory { color: #b1d7cd; background: #263c3c; border-color: #3b5351; }
  .browser-footer { display: flex; justify-content: space-between; flex-wrap: wrap; gap: 4px; border-top: 1px solid #303844; padding: 11px 15px; color: #98a5b9; font-size: 11px; }
  .index-status { flex-basis: 100%; color: #aec4ff; }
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
  @media (max-width: 900px) { .workspace { grid-template-columns: 160px 238px minmax(0, 1fr); } .subtitle { display: none; } .brand { margin-right: auto; } .canvas { padding: 12px; } .canvas.spherical { padding: 0; } .viewer-header { padding-inline: 12px; } .file-thumbnail { flex-basis: 58px; height: 40px; } }
</style>
