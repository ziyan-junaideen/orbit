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
  import Breadcrumbs from "./Breadcrumbs.svelte";
  import CameraClockDialog from "./CameraClockDialog.svelte";
  import CopyDialog from "./CopyDialog.svelte";
  import ExportDialog from "./ExportDialog.svelte";
  import SourceMenu from "./SourceMenu.svelte";
  import StartScreen from "./StartScreen.svelte";
  import { sameAdjustments, saveAdjustments, savedAdjustments, type Adjustments } from "./adjustments";
  import { saveCorrection, savedCorrections, type Correction } from "./correction";
  import { defaultCover, readCover, saveCover, savedCovers, type Cover } from "./cover";
  import type { Edits } from "./edits";
  import { saveExport, savedExports, type ExportRecord } from "./exported";
  import { fileKey, sizeLabel } from "./file";
  import { withinMount, type Source } from "./sources";
  import { formatDuration, type VideoDetails } from "./video";
  import type { FlatView, SavedView } from "./view";

  let about: HTMLDialogElement;

  type MediaDetails = { dimensions: [number, number]; captureDate: string | null; duration?: number; frameRate?: number };
  type Entry = { name: string; path: string; kind: "folder" | "insp" | "insv" | "jpeg"; size: number; modifiedAt: number | null } & Partial<MediaDetails>;
  type Thumbnail = { url: string; details: MediaDetails };
  type Folder = { path: string; parent: string | null; entries: Entry[] };
  type Preview = { url: string; width: number; height: number; isPanorama: boolean };
  type ViewMode = "sphere" | "flat" | "original";
  // The 360° viewer corrects the levelled panorama itself. The flat preview
  // shows one that was stitched with every edit, like an export.
  type PreviewKind = "original" | "panorama" | "edited";
  type PreviewJob = { request: number; entry: Entry; kind: PreviewKind; edits: Edits | null };
  type MediaFilter = "all" | "insp" | "jpeg" | "insv";
  type SortMode = "name-asc" | "name-desc" | "date-desc" | "date-asc" | "size-desc" | "size-asc";

  let sources = $state<Source[]>([]);
  let sourcesLoaded = false;
  // Devices connected while browsing, offered in a notice until opened or dismissed.
  const announcedSources = new SvelteSet<string>();
  let disconnected = $state<Source | null>(null);
  let launching = $state(true);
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
  let search = $state("");
  let mediaFilter = $state<MediaFilter>("all");
  let hideExported = $state(false);
  let sortMode = $state<SortMode>("name-asc");
  const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
  let exportEntries = $state<(Entry & Edits)[] | null>(null);
  let copyJob = $state<{ originals: { name: string; path: string; size: number }[]; source: Source } | null>(null);
  let copyDestination = $state(readSetting("copy-destination") ?? "");
  let copyDeviceRemoved = $state(false);
  let listingOriginals = $state(false);
  let ejecting = $state<Source | null>(null);
  let ejected = $state<Source | null>(null);
  let settingClock = $state(false);
  let exportDestination = $state("");
  let exportDeviceRemoved = $state(false);
  let savingView = $state(false);
  let savedView = $state<SavedView | null>(null);
  let saveViewError = $state("");
  let previews = $state.raw<Partial<Record<PreviewKind, Preview>>>({});
  let previewErrors = $state.raw<Partial<Record<PreviewKind, string>>>({});
  const corrections = new SvelteMap(savedCorrections());
  const covers = new SvelteMap(savedCovers());
  const adjustments = new SvelteMap(savedAdjustments());
  let latestCover = $state(readLatestCover());
  let latestLogo = $state(readSetting("logo"));
  const exportRecords = new SvelteMap(savedExports());
  let viewMode = $state<ViewMode>("original");
  let expanded = $state(false);
  let infoOpen = $state(false);
  let gridView = $state(readSetting("library-view") === "grid");
  const defaultLibraryWidth = 300;
  const minLibraryWidth = 240;
  const minViewerWidth = 480;
  let libraryWidth = $state(Number(readSetting("library-width")) || defaultLibraryWidth);
  let libraryElement = $state<HTMLElement>();
  let itemsElement = $state<HTMLElement>();
  let sourceError = $state("");
  let mountError = $state("");
  let mountingDevice = $state<string | null>(null);
  let refreshingSources = false;
  let sourcesRefreshPending = false;
  let folderError = $state("");
  let loadingFolder = $state(false);
  let folderRequest = 0;
  let pendingFolderPath = $state<string | null>(null);
  let previewRequest = 0;
  let pendingPreview: PreviewJob | null = null;
  let processingPreview = false;

  const browsing = $derived(!!folder || loadingFolder);
  const currentPath = $derived(pendingFolderPath ?? folder?.path ?? null);
  const activeSource = $derived(sources.find(source => withinMount(currentPath, source.mountPath)) ?? null);
  const activeMount = $derived(activeSource?.mountPath ?? null);
  const newSource = $derived(sources.find(source => announcedSources.has(source.id)));
  const startMessage = $derived(folderError || (disconnected && !sources.some(source => source.mountPath === disconnected?.mountPath)
    ? `${disconnected.name} was disconnected or unmounted. Reconnect it to browse its media.` : ""));
  const startNotice = $derived(ejecting ? `Ejecting ${ejecting.name}…`
    : ejected && !sources.some(source => source.mountPath === ejected?.mountPath) ? `${ejected.name} was ejected. You can unplug it now.` : "");
  // A new object for every change, which marks older previews as stale.
  const edits = $derived(selected ? editsFor(selected) : null);
  const edited = $derived(!!edits && Object.values(edits).some(Boolean));
  const selectedExport = $derived(selected ? exportOf(selected) : undefined);
  const previewKind = $derived<PreviewKind>(selected?.kind !== "insp" || viewMode === "original" ? "original"
    : viewMode === "flat" && edited ? "edited" : "panorama");
  const preview = $derived(previews[previewKind]);
  const previewError = $derived(previewErrors[previewKind]);
  const loadingPreview = $derived(!!selected && selected.kind !== "insv" && !preview && !previewError);
  const hasPanorama = $derived(selected?.kind === "insp" || previews.original?.isPanorama === true);
  const filtered = $derived(!!search.trim() || mediaFilter !== "all" || hideExported);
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
      && !(hideExported && (entry.kind === "jpeg" || exportOf(entry)))
    ).sort((a, b) => compareEntries(a, b, sortMode, useCaptureDates));
  });
  const convertibleEntries = $derived(folder?.entries.filter(entry => entry.kind === "insp" || entry.kind === "insv") ?? []);
  const shownConvertibleEntries = $derived(shownEntries.filter(entry => entry.kind === "insp" || entry.kind === "insv"));
  const checkedEntries = $derived(convertibleEntries.filter(entry => checkedPaths.has(entry.path)));
  const otherCheckedPhotos = $derived(checkedEntries.filter(entry => entry.kind === "insp" && entry.path !== selected?.path));
  const checkedShownCount = $derived(shownConvertibleEntries.filter(entry => checkedPaths.has(entry.path)).length);

  // Layout preferences are optional. Orbit works without webview storage.
  function readSetting(name: string) {
    try { return localStorage.getItem(`orbit.${name}`); } catch { return null; }
  }

  function saveSetting(name: string, value: string) {
    try { localStorage.setItem(`orbit.${name}`, value); } catch { /* Keep it for this session. */ }
  }

  function toggleGrid() {
    gridView = !gridView;
    saveSetting("library-view", gridView ? "grid" : "list");
  }

  function resizeLibrary(width: number) {
    const available = libraryElement?.parentElement?.clientWidth ?? Infinity;
    libraryWidth = Math.round(Math.max(minLibraryWidth, Math.min(available - minViewerWidth, width)));
  }

  function saveLibraryWidth() {
    saveSetting("library-width", String(libraryWidth));
  }

  function dragDivider(event: PointerEvent) {
    const divider = event.currentTarget as HTMLElement;
    if (!libraryElement || !divider.hasPointerCapture(event.pointerId)) return;
    resizeLibrary(event.clientX - libraryElement.getBoundingClientRect().left);
  }

  function dividerKeydown(event: KeyboardEvent) {
    const step = event.key === "ArrowLeft" ? -20 : event.key === "ArrowRight" ? 20 : 0;
    if (!step || !libraryElement) return;
    event.preventDefault();
    // The window may be too narrow for the preferred width, so step from the actual one.
    resizeLibrary(libraryElement.offsetWidth + step);
    saveLibraryWidth();
  }

  function startExport(entries: Entry[]) {
    exportDeviceRemoved = false;
    exportEntries = entries.map(entry => ({ ...entry, ...editsFor(entry) }));
  }

  // `entries` are the checked files. Without them, copy everything in the folder.
  async function startCopy(entries?: Entry[]) {
    const source = activeSource;
    if (!source || !folder || listingOriginals) return;
    const request = folderRequest;
    folderError = "";
    listingOriginals = true;
    try {
      const originals = entries?.map(({ name, path, size }) => ({ name, path, size }))
        ?? await invoke<{ name: string; path: string; size: number }[]>("list_originals", { path: folder.path });
      if (request !== folderRequest) return;
      copyDeviceRemoved = false;
      copyJob = { originals, source };
    } catch (error) {
      if (request === folderRequest) folderError = String(error);
    } finally {
      listingOriginals = false;
    }
  }

  // Throws if the device could not be ejected.
  async function eject(source: Source) {
    if (ejecting || !source.mountPath) return;
    const path = currentPath;
    ejecting = source;
    mountError = "";
    // Close the preview and stop reading thumbnails, which keep the device busy.
    if (withinMount(path, source.mountPath)) closeFolder();
    try {
      await invoke("eject_device", { mountPath: source.mountPath });
      ejected = source;
      await refreshSources();
    } catch (error) {
      await refreshSources();
      if (path && !browsing && sources.some(item => item.id === source.id)) await browse(path);
      throw error;
    } finally {
      ejecting = null;
    }
  }

  async function ejectSource(source: Source) {
    try {
      await eject(source);
    } catch (error) {
      mountError = String(error);
    }
  }

  function markExported(file: { name: string; size: number }, output: string) {
    const key = fileKey(file);
    const record = { output, date: Date.now() };
    exportRecords.set(key, record);
    saveExport(key, record);
  }

  function exportOf(entry: Entry) {
    return entry.kind === "insp" || entry.kind === "insv" ? exportRecords.get(fileKey(entry)) : undefined;
  }

  function exportLabel({ output, date }: ExportRecord) {
    return `${new Date(date).toLocaleString()} to ${output}`;
  }

  function clearFilters() {
    search = "";
    mediaFilter = "all";
    hideExported = false;
  }

  // Only INSP photos can be edited.
  function editsFor(entry: Entry): Edits {
    const key = entry.kind === "insp" ? fileKey(entry) : "";
    return { correction: corrections.get(key) ?? null, cover: covers.get(key) ?? null, adjustments: adjustments.get(key) ?? null };
  }

  function setCorrection(entry: Entry, next: Correction | null) {
    const key = fileKey(entry);
    if (next) corrections.set(key, next);
    else corrections.delete(key);
    saveCorrection(key, next);
    dropEditedPreview();
  }

  function setCover(entry: Entry, next: Cover | null) {
    const key = fileKey(entry);
    if (next) {
      covers.set(key, next);
      latestCover = next;
      saveSetting("cover", JSON.stringify(next));
      if (next.logo && next.logo !== latestLogo) {
        latestLogo = next.logo;
        saveSetting("logo", next.logo);
      }
    } else covers.delete(key);
    saveCover(key, next);
    dropEditedPreview();
  }

  function setAdjustments(entries: Entry[], next: Adjustments | null) {
    const keys = entries.map(fileKey);
    for (const key of keys) {
      if (next) adjustments.set(key, next);
      else adjustments.delete(key);
    }
    saveAdjustments(keys, next);
    dropEditedPreview();
  }

  function readLatestCover() {
    try { return readCover(JSON.parse(readSetting("cover") ?? "null")) ?? defaultCover; } catch { return defaultCover; }
  }

  async function chooseLogo(entry: Entry, size: number) {
    try {
      const path = await open({ multiple: false, title: "Choose a logo", defaultPath: latestLogo ?? undefined, filters: [{ name: "PNG or JPEG image", extensions: ["png", "jpg", "jpeg"] }] });
      if (typeof path === "string") setCover(entry, { size, logo: path });
    } catch (error) {
      saveViewError = String(error);
    }
  }

  function dropEditedPreview() {
    previews = { ...previews, edited: undefined };
    previewErrors = { ...previewErrors, edited: undefined };
  }

  async function chooseExportDestination() {
    try {
      const path = await open({ directory: true, multiple: false, title: "Choose export folder", defaultPath: exportDestination || undefined });
      if (typeof path === "string") exportDestination = path;
    } catch (error) {
      saveViewError = String(error);
    }
  }

  // Saving continues while browsing, so its result is shown above the library.
  async function saveView(entry: Entry, view: FlatView) {
    if (savingView) return;
    const edits = editsFor(entry);
    savingView = true;
    saveViewError = "";
    try {
      if (!exportDestination) await chooseExportDestination();
      if (exportDestination) savedView = await invoke<SavedView>("save_view", { input: entry.path, destination: exportDestination, view, edits });
    } catch (error) {
      savedView = null;
      saveViewError = `Could not save the view: ${error}`;
    } finally {
      savingView = false;
    }
  }

  function announceSources(next: Source[]) {
    const added = next.filter(source => !sources.some(item => item.id === source.id));
    const gone = sources.filter(source => !next.some(item => item.id === source.id));
    // Mounting or ejecting replaces a device's ID without connecting anything
    // new. Only announce additional devices, and follow an announced one as
    // the desktop mounts it.
    const connected = added.length > gone.length || gone.some(source => announcedSources.has(source.id));
    for (const source of gone) announcedSources.delete(source.id);
    if (sourcesLoaded && browsing && connected) {
      // Browsing can start before this refresh reports the mount it just made.
      const path = pendingFolderPath ?? folder?.path;
      for (const source of added) if (!withinMount(path, source.mountPath)) announcedSources.add(source.id);
    }
    sourcesLoaded = true;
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
          announceSources(next);
          sources = next;
          sourceError = "";
          const active = removed.find(source => withinMount(pendingFolderPath ?? folder?.path, source.mountPath));
          if (active) {
            closeFolder();
            disconnected = active;
            announcedSources.clear();
          }
          if (exportEntries && removed.some(source =>
            exportEntries?.some(entry => withinMount(entry.path, source.mountPath)) ||
            withinMount(exportDestination, source.mountPath)
          )) exportDeviceRemoved = true;
          // Ejecting is not a disconnection.
          if (copyJob && removed.some(source => source.id !== ejecting?.id && source.id !== ejected?.id &&
            (source.id === copyJob?.source.id || withinMount(copyDestination, source.mountPath))
          )) copyDeviceRemoved = true;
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

  /** Return to the start screen. */
  function closeFolder() {
    ++folderRequest;
    pendingFolderPath = null;
    loadingFolder = false;
    clearLibrary();
    folderError = "";
  }

  async function browse(path: string, file: string | null = null) {
    const request = ++folderRequest;
    pendingFolderPath = path;
    if (path !== folder?.path) clearFilters();
    clearLibrary();
    folderError = "";
    mountError = "";
    disconnected = null;
    ejected = null;
    for (const source of sources) if (withinMount(path, source.mountPath)) announcedSources.delete(source.id);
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
    previews = {};
    previewErrors = {};
  }

  function select(entry: Entry) {
    if (entry.kind === "folder") return browse(entry.path);
    resetPreview();
    selected = entry;
    viewMode = entry.kind === "insp" ? "sphere" : "original";
    if (entry.kind === "insv") return;
    requestPreview();
  }

  // Step through the library from the focused row, or from the previewed file
  // when the library is hidden behind an expanded preview.
  function moveSelection(step: number) {
    const focused = document.activeElement?.closest<HTMLElement>(".file-row")?.dataset.path;
    const from = shownEntries.findIndex(entry => entry.path === (focused ?? selected?.path));
    const index = from < 0 ? (step > 0 ? 0 : shownEntries.length - 1) : from + step;
    const entry = shownEntries[index];
    if (!entry || (expanded && entry.kind === "folder")) return;
    const row = itemsElement?.querySelectorAll<HTMLElement>(".file")[index];
    row?.focus({ preventScroll: true });
    row?.scrollIntoView({ block: "nearest" });
    if (entry.kind !== "folder" && entry.path !== selected?.path) select(entry);
  }

  function keydown(event: KeyboardEvent) {
    if (about.open || exportEntries || copyJob || settingClock) return;
    if (event.key === "Escape" && expanded && !event.defaultPrevented) expanded = false;
    // Up and down move by a row of tiles while the grid is visible.
    const row = gridView && !expanded && itemsElement ? getComputedStyle(itemsElement).gridTemplateColumns.split(" ").length : 1;
    const step = event.key === "ArrowDown" ? row : event.key === "ArrowUp" ? -row
      : gridView && event.key === "ArrowRight" ? 1 : gridView && event.key === "ArrowLeft" ? -1 : 0;
    if (!step || event.defaultPrevented || event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return;
    // Leave the arrow keys to the 360° viewer, menus and form controls.
    const target = event.target as HTMLElement;
    if (target !== document.body && !itemsElement?.contains(target)) return;
    if (!shownEntries.length || loadingFolder) return;
    event.preventDefault();
    moveSelection(step);
  }

  // Camera filenames differ at the end, so shorten them in the middle.
  function splitName(name: string): [string, string] {
    const characters = [...name];
    return [characters.slice(0, -12).join(""), characters.slice(-12).join("")];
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

  // The library list only exists while browsing, so its observer follows it.
  // Rows attach before the list does and are picked up here.
  function watchItems(root: HTMLElement) {
    itemsElement = root;
    const observer = new IntersectionObserver(entries => {
      for (const entry of entries) {
        const path = thumbnailNodes.get(entry.target as HTMLElement);
        if (!path) continue;
        if (entry.isIntersecting) visibleThumbnails.add(path);
        else visibleThumbnails.delete(path);
      }
      void processLibraryMedia();
    }, { root, rootMargin: "200px 0px" });
    thumbnailObserver = observer;
    for (const node of thumbnailNodes.keys()) observer.observe(node);
    return () => {
      observer.disconnect();
      if (thumbnailObserver === observer) thumbnailObserver = null;
      if (itemsElement === root) itemsElement = undefined;
    };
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
      while (!loadingFolder && !processingPreview && !exportEntries && !copyJob && !expanded && selected?.kind !== "insv") {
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
    requestPreview();
  }

  function requestPreview() {
    if (!selected || selected.kind === "insv") return;
    const kind = previewKind;
    if (previews[kind]) {
      pendingPreview = null;
      return;
    }
    previewErrors = { ...previewErrors, [kind]: undefined };
    pendingPreview = { request: previewRequest, entry: selected, kind, edits: kind === "edited" ? edits : null };
    if (!processingPreview) void processPreviews();
  }

  async function processPreviews() {
    processingPreview = true;
    // Keep only the latest pending selection while a native stitch is running.
    // Stale results cannot replace the photo currently selected by the user,
    // or show edits that have changed since.
    const stale = (job: PreviewJob) => job.request !== previewRequest || (job.kind === "edited" && job.edits !== edits);
    while (pendingPreview) {
      const job: PreviewJob = pendingPreview;
      pendingPreview = null;
      if (stale(job) || previews[job.kind]) continue;
      try {
        const { path } = job.entry;
        const result = job.kind === "original"
          ? await invoke<Preview>("photo_preview", { path })
          : await invoke<Preview>("panorama_preview", { path, edits: job.edits });
        if (stale(job)) continue;
        previews = { ...previews, [job.kind]: result };
        if (job.entry.kind === "jpeg" && result.isPanorama) viewMode = "sphere";
      } catch (error) {
        if (stale(job)) continue;
        previewErrors = { ...previewErrors, [job.kind]: String(error) };
      }
    }
    processingPreview = false;
    void processLibraryMedia();
  }

  onMount(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    let fallback: ReturnType<typeof setInterval> | undefined;
    void invoke<{ folder: string; file: string | null } | null>("launch_target")
      .then(target => {
        if (!disposed && folderRequest === 0 && target) return browse(target.folder, target.file);
      })
      .catch(error => {
        if (!disposed && folderRequest === 0) folderError = String(error);
      })
      .finally(() => launching = false);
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
      window.removeEventListener("focus", refreshSources);
    };
  });
</script>

<svelte:head>
  <title>Orbit — 360° media</title>
</svelte:head>
<svelte:window onkeydown={keydown} />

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
    {#if browsing}
      <SourceMenu {sources} path={currentPath} mounting={mountingDevice} {sourceError} canEject={!savingView && !ejecting} onOpen={openSource} onEject={ejectSource} onChooseFolder={chooseFolder} onSetClock={() => settingClock = true} onRetry={refreshSources} />
    {:else}
      <span class="subtitle">360° media workspace</span>
    {/if}
  </header>

  {#if browsing}
    {#if mountError}
      <div class="notice-bar failed" role="alert">
        <span>{mountError}</span>
        <button class="text-button" onclick={() => mountError = ""}>Dismiss</button>
      </div>
    {:else if newSource}
      <div class="notice-bar" role="status">
        <span><strong>{newSource.name}</strong> connected</span>
        <button class="text-button" disabled={!!mountingDevice} onclick={() => openSource(newSource)}>{mountingDevice === newSource.id ? "Mounting…" : "Open"}</button>
        <button class="text-button" onclick={() => announcedSources.delete(newSource.id)}>Dismiss</button>
      </div>
    {/if}
    {#if saveViewError}
      <div class="notice-bar failed" role="alert">
        <span>{saveViewError}</span>
        <button class="text-button" onclick={() => saveViewError = ""}>Dismiss</button>
      </div>
    {:else if savedView}
      <div class="notice-bar" role="status">
        <span title={savedView.output}>Saved <strong>{savedView.output.split("/").pop()}</strong> · {savedView.width} × {savedView.height} px</span>
        <button class="text-button" onclick={() => savedView = null}>Dismiss</button>
      </div>
    {/if}
    <div class={["workspace", { expanded }]} style:--library-width={`${libraryWidth}px`} style:--library-min={`${minLibraryWidth}px`} style:--viewer-min={`${minViewerWidth}px`}>
      <section class="browser" aria-label="Media browser" bind:this={libraryElement}>
        <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
        <div class="divider" role="separator" aria-orientation="vertical" aria-label="Resize library" aria-valuemin={minLibraryWidth} aria-valuenow={libraryWidth} tabindex="0" title="Drag to resize. Double-click to reset."
          onpointerdown={event => { if (event.button === 0) event.currentTarget.setPointerCapture(event.pointerId); }}
          onpointermove={dragDivider} onlostpointercapture={saveLibraryWidth} onkeydown={dividerKeydown}
          ondblclick={() => { resizeLibrary(defaultLibraryWidth); saveLibraryWidth(); }}></div>
        <div class="browser-header">
          <div class="location">
            {#if currentPath}<Breadcrumbs path={currentPath} root={activeMount} onBrowse={browse} />{/if}
            <button class={["icon-button", { active: gridView }]} aria-label="Grid view" title={gridView ? "Show as list" : "Show as grid"} aria-pressed={gridView} onclick={toggleGrid}>
              <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.5 2.5h4v4h-4zM9.5 2.5h4v4h-4zM2.5 9.5h4v4h-4zM9.5 9.5h4v4h-4z" /></svg>
            </button>
            <button class="icon-button" aria-label="Refresh folder" title="Refresh folder" disabled={loadingFolder} onclick={() => currentPath && browse(currentPath)}>
              <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M13 8a5 5 0 1 1-1.5-3.6M13 2v3h-3" /></svg>
            </button>
          </div>
          <div class="library-controls">
            <input class="search" type="search" aria-label="Search library" placeholder="Search filenames" bind:value={search} disabled={loadingFolder} />
            <span class={["icon-select", { changed: mediaFilter !== "all" }]}>
              <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2 4h12M4.5 8h7M7 12h2" /></svg>
              <select aria-label="Media type" title="Filter by media type" bind:value={mediaFilter} disabled={loadingFolder}>
                <option value="all">All media</option><option value="insp">INSP photos</option><option value="jpeg">JPEG photos</option><option value="insv">INSV videos</option>
              </select>
            </span>
            <button class={["icon-toggle", { changed: hideExported }]} aria-label="Not exported only" title={hideExported ? "Show all files" : "Show only files that are not exported"} aria-pressed={hideExported} disabled={loadingFolder} onclick={() => hideExported = !hideExported}>
              <svg viewBox="0 0 16 16" aria-hidden="true"><path d="m4 6.5 3 3 5-6M3 13.5h10M2 2l12 12" /></svg>
            </button>
            <span class={["icon-select", { changed: sortMode !== "name-asc" }]}>
              <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M5 13V3M2.5 5.5 5 3l2.5 2.5M11 3v10M8.5 10.5 11 13l2.5-2.5" /></svg>
              <select aria-label="Sort library" title="Sort library" bind:value={sortMode} disabled={loadingFolder}>
                <option value="name-asc">Name A–Z</option><option value="name-desc">Name Z–A</option><option value="date-desc">Newest first</option><option value="date-asc">Oldest first</option><option value="size-desc">Largest first</option><option value="size-asc">Smallest first</option>
              </select>
            </span>
          </div>
          <div class="library-status">
            {#if shownConvertibleEntries.length}
              <label class="select-all" title="Select INSP photos and INSV videos for export"><input type="checkbox" checked={checkedShownCount === shownConvertibleEntries.length} indeterminate={checkedShownCount > 0 && checkedShownCount < shownConvertibleEntries.length} onchange={event => selectAll(event.currentTarget.checked)} /> {filtered ? "Select shown" : "Select all"}</label>
            {/if}
            {#if folder}
              <span class="count">{#if !metadataComplete}<span class="index-status" title="Reading media details">Reading {metadataCount}/{mediaEntries.length} · </span>{/if}{filtered ? `${shownEntries.length} of ${folder.entries.length}` : folder.entries.length} {folder.entries.length === 1 ? "item" : "items"}</span>
            {/if}
          </div>
        </div>
        {#if folderError}
          <p class="error" role="alert">{folderError}</p>
        {/if}
        <div class={["items", { grid: gridView }]} {@attach watchItems} aria-busy={loadingFolder}>
          {#if loadingFolder}
            <p class="muted padded">Reading folder…</p>
          {:else if !folder?.entries.length}
            <p class="muted padded">No supported media in this folder.</p>
          {:else if shownEntries.length === 0}
            <div class="padded"><p class="muted">No matching media.</p><button class="text-button" onclick={clearFilters}>Clear filters</button></div>
          {:else}
            {#each shownEntries as entry (entry.path)}
              {const record = $derived(exportOf(entry))}
              <div class="file-row" data-path={entry.path}>
                {#if entry.kind === "insp" || entry.kind === "insv"}
                  <input class="file-check" type="checkbox" checked={checkedPaths.has(entry.path)} aria-label={`Select ${entry.name} for export`} onchange={event => toggleChecked(entry.path, event.currentTarget.checked)} />
                {:else if convertibleEntries.length}<span class="selection-spacer" aria-hidden="true"></span>{/if}
                <button class={["file", { active: selected?.path === entry.path }]} onclick={() => select(entry)}>
                  {#if entry.kind !== "folder"}
                    <span class="file-thumbnail" {@attach node => watchThumbnail(node, entry.path)} aria-hidden="true">
                      {#if thumbnails.get(entry.path)}<img src={thumbnails.get(entry.path) ?? ""} alt="" />{:else}<span class="file-icon">{entry.kind === "jpeg" ? "JPG" : entry.kind.toUpperCase()}</span>{/if}
                      {#if gridView && entry.kind === "insv"}<span class="video-badge">▶{entry.duration != null ? ` ${formatDuration(entry.duration)}` : ""}</span>{/if}
                    </span>
                  {:else}
                    <span class={["file-icon", "file-thumbnail", { directory: entry.kind === "folder" }]} aria-hidden="true">DIR</span>
                  {/if}
                  <span class="file-label">
                    <strong class="file-name" title={entry.name}><span>{splitName(entry.name)[0]}</span><span>{splitName(entry.name)[1]}</span></strong>
                    {#if entry.kind === "folder"}<small>Folder</small>{:else}
                      <small title={`${entry.kind.toUpperCase()} · ${dimensionsLabel(entry) ? `${dimensionsLabel(entry)} px · ` : ""}${sizeLabel(entry.size)}`}>{dimensionsLabel(entry) ? `${dimensionsLabel(entry)} · ` : ""}{sizeLabel(entry.size)}{entry.duration != null ? ` · ${formatDuration(entry.duration)}` : ""}</small>
                      {#if dateLabel(entry)}<small title={dateLabel(entry, true)}>{dateLabel(entry)}</small>{/if}
                    {/if}
                  </span>
                  {#if record}
                    <span class="exported-mark" role="img" aria-label="Exported" title={`Exported ${exportLabel(record)}`}><svg viewBox="0 0 16 16" aria-hidden="true"><path d="m4 6.5 3 3 5-6M3 13.5h10" /></svg></span>
                  {/if}
                </button>
              </div>
            {/each}
          {/if}
        </div>
        {#if checkedEntries.length}
          <div class="selection-bar">
            <span>{checkedEntries.length > checkedShownCount ? `${checkedEntries.length - checkedShownCount} hidden by filters` : ""}</span>
            <button class="text-button" onclick={() => checkedPaths.clear()}>Clear</button>
            {#if activeSource}<button class="secondary" title="Copy the selected original files to a backup folder" disabled={loadingFolder || savingView || listingOriginals} onclick={() => startCopy(checkedEntries)}>Copy originals…</button>{/if}
            <button class="primary" disabled={loadingFolder || savingView} onclick={() => startExport(checkedEntries)}>Export {checkedEntries.length} selected</button>
          </div>
        {:else if activeSource && mediaEntries.length}
          <div class="selection-bar backup">
            <button class="secondary" title="Copy the original files in this folder that are not backed up yet" disabled={loadingFolder || savingView || listingOriginals} onclick={() => startCopy()}>Copy all originals…</button>
          </div>
        {/if}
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
            {#if selected?.kind === "insp" || selected?.kind === "insv"}
              <button class={checkedEntries.length ? "secondary" : "primary"} title={`Export ${selected.name}`} disabled={savingView} onclick={() => selected && startExport([selected])}>Export this {selected.kind === "insv" ? "video" : "photo"}</button>
            {/if}
          </div>
        </div>
        <div class={["canvas", { spherical: (viewMode === "sphere" && !!preview) || selected?.kind === "insv" }]} aria-busy={loadingPreview}>
          {#if loadingPreview}
            <div class="empty" role="status"><span class="spinner"></span><p>{previewKind === "original" ? "Loading photo…" : "Stitching 360° preview…"}</p></div>
          {:else if previewError}
            <div class="empty">
              <p class="error" role="alert">{previewError}</p>
              <button class="text-button" onclick={requestPreview}>Retry</button>
              {#if previewKind !== "original"}<button class="text-button" onclick={() => changeView("original")}>View original</button>{/if}
            </div>
          {:else if preview && selected}
            {#if viewMode === "sphere" && preview.isPanorama}
              {#key preview.url}
                {#await import("./PanoramaViewer.svelte")}
                  <div class="empty" role="status"><p>Loading 360° viewer…</p></div>
                {:then { default: PanoramaViewer }}
                  <PanoramaViewer url={preview.url} name={selected.name} sourceWidth={selected.dimensions?.[0] ?? previews.original?.width} destination={exportDestination} saving={savingView} onSave={view => selected && saveView(selected, view)} onChooseDestination={chooseExportDestination}
                    correction={edits?.correction} onCorrect={selected.kind === "insp" ? next => selected && setCorrection(selected, next) : undefined}
                    cover={edits?.cover} {latestCover} {latestLogo} onCover={selected.kind === "insp" ? next => selected && setCover(selected, next) : undefined} onChooseLogo={size => selected && chooseLogo(selected, size)}
                    adjustments={edits?.adjustments} onAdjust={selected.kind === "insp" ? next => selected && setAdjustments([selected], next) : undefined}
                    otherSelected={otherCheckedPhotos.length} copied={otherCheckedPhotos.every(entry => sameAdjustments(editsFor(entry).adjustments, edits?.adjustments ?? null))} onCopyAdjustments={() => setAdjustments(otherCheckedPhotos, edits?.adjustments ?? null)} />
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
                <VideoPreview path={selected.path} name={selected.name} suspended={!!exportEntries || !!copyJob} onDetails={(details: VideoDetails) => selected && indexDetails(selected.path, details)} />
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
            <div class="info-summary">
              <strong title={selected.name}>{selected.name}</strong>
              <span>{sizeLabel(selected.size)}{selected.duration != null ? ` · ${formatDuration(selected.duration)}` : ""}{dateLabel(selected) ? ` · ${dateLabel(selected)}` : ""}</span>
              <button class={["icon-button", { active: infoOpen }]} aria-label="File details" title="File details" aria-expanded={infoOpen} onclick={() => infoOpen = !infoOpen}>
                <svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6" /><path d="M8 7.5V11M8 5v.2" /></svg>
              </button>
            </div>
            {#if infoOpen}
              <dl>
                {#if selected.dimensions || (preview && previewKind === "original")}
                  <dt>Dimensions</dt><dd>{selected.dimensions ? dimensionsLabel(selected) : `${preview?.width} × ${preview?.height}`} px</dd>
                {/if}
                {#if dateLabel(selected)}<dt>Date</dt><dd>{dateLabel(selected, true)}</dd>{/if}
                {#if selected.kind === "insp"}
                  <dt>Showing</dt><dd>{viewMode === "original" ? "Original dual-fisheye photo" : `Stitched panorama${preview ? ` · ${preview.width} × ${preview.height} preview` : ""}`}</dd>
                {/if}
                {#if selectedExport}<dt>Exported</dt><dd>{exportLabel(selectedExport)}</dd>{/if}
                <dt>Location</dt><dd>{selected.path}</dd>
              </dl>
            {/if}
          </div>
        {/if}
      </main>
    </div>
  {:else if !launching}
    <StartScreen {sources} mounting={mountingDevice} ejecting={ejecting?.id ?? null} message={mountError || startMessage} notice={startNotice} {sourceError} onOpen={openSource} onChooseFolder={chooseFolder} onSetClock={() => settingClock = true} onRetry={refreshSources} />
  {/if}
</div>

{#if settingClock}
  <CameraClockDialog onClose={() => settingClock = false} />
{/if}

{#if exportEntries}
  <ExportDialog media={exportEntries} {latestCover} destination={exportDestination} deviceRemoved={exportDeviceRemoved} onDestinationChange={path => exportDestination = path} onExported={markExported} onClose={() => { exportEntries = null; void processLibraryMedia(); }} />
{/if}

{#if copyJob}
  {const job = $derived(copyJob)}
  <CopyDialog originals={job.originals} source={job.source} destination={copyDestination} deviceRemoved={copyDeviceRemoved}
    onDestinationChange={path => { copyDestination = path; saveSetting("copy-destination", path); }} onEject={() => eject(job.source)} onClose={() => { copyJob = null; void processLibraryMedia(); }} />
{/if}

<style>
  /* Every var(--name, #colour) is a colour from theme.rs, or Orbit's own without an Omarchy theme. */
  :global(*) { box-sizing: border-box; }
  :global(html) { color-scheme: dark; background: var(--background, #11151b); }
  :global(body) { margin: 0; font-family: Inter, system-ui, sans-serif; color: var(--text, #e0e5ef); font-size: 13px; }
  :global(button) { font: inherit; cursor: pointer; color: inherit; }
  :global(button:focus-visible) { outline: 2px solid var(--focus, #8ca9ff); outline-offset: -2px; }
  :global(:is(input, select, summary):focus-visible) { outline-color: var(--focus, -webkit-focus-ring-color); }
  :global(button:is(.primary, .prominent):focus-visible) { outline-color: var(--on-accent, #8ca9ff); }
  :global(button:disabled) { cursor: default; opacity: .45; }
  .app { height: 100vh; display: flex; flex-direction: column; overflow: hidden; }
  .toolbar { display: flex; align-items: center; gap: 14px; height: 58px; flex-shrink: 0; padding: 0 20px; background: var(--surface, #171c24); border-bottom: 1px solid var(--border, #303844); }
  dialog { width: min(550px, 85vw); color: var(--text, #e0e5ef); background: var(--panel, #1b2029); border: 1px solid var(--border-strong, #415068); border-radius: 10px; padding: 22px; }
  dialog::backdrop { background: #080b12b8; }
  dialog h2 { margin: 0; font-size: 22px; }
  dialog p { user-select: text; }
  dialog summary { color: var(--link, #a9c0ff); cursor: pointer; padding: 6px 0; }
  dialog pre { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 28vh; overflow: auto; font: 13px/1.5 monospace; user-select: text; }
  dialog form { text-align: right; margin-top: 16px; }
  .brand { background: transparent; border: 0; padding: 0; display: flex; align-items: center; gap: 9px; font-size: 20px; font-weight: 700; letter-spacing: -.04em; }
  .brand img { width: 30px; height: 30px; }
  .subtitle { color: var(--text-muted, #a0aabb); margin-right: auto; }
  .primary { border: 0; border-radius: 5px; background: var(--accent, #a9c0ff); color: var(--on-accent, #152344); font-weight: 650; padding: 9px 16px; }
  .primary, .secondary { white-space: nowrap; }
  .primary:hover { background: var(--accent-hover, #c2d1ff); }
  .secondary { border: 1px solid var(--border-strong, #415068); border-radius: 5px; background: var(--control, #242e3d); color: var(--text, #d8dfe9); font-weight: 600; padding: 8px 15px; }
  .secondary:hover { background: var(--control-hover, #303e51); }
  .workspace { display: grid; grid-template-columns: clamp(var(--library-min), var(--library-width), max(var(--library-min), calc(100% - var(--viewer-min)))) minmax(0, 1fr); flex: 1; min-height: 0; }
  .workspace.expanded { grid-template-columns: minmax(0, 1fr); }
  .expanded .browser { display: none; }
  .browser, .viewer { min-width: 0; min-height: 0; display: flex; flex-direction: column; }
  h2 { margin: 0; color: var(--text, #d8dfe9); font-size: 12px; font-weight: 650; letter-spacing: .07em; text-transform: uppercase; }
  .text-button { border: 0; background: transparent; color: var(--link, #9db7ff); padding: 4px; font-size: 12px; }
  .text-button:hover:not(:disabled) { text-decoration: underline; }
  .file { display: flex; align-items: center; text-align: left; border: 1px solid transparent; background: transparent; border-radius: 5px; width: 100%; min-width: 0; gap: 10px; padding: 9px; }
  .file:hover { background: var(--control, #242e3d); }
  .file.active { background: var(--selected, #263957); border-color: var(--selected-border, #415b91); }
  .file-label { display: flex; flex: 1; flex-direction: column; gap: 4px; min-width: 0; }
  .file-label strong, .photo-info strong { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  strong { font-weight: 550; }
  .file-label .file-name { display: flex; white-space: pre; }
  .file-name span:first-child { overflow: hidden; text-overflow: ellipsis; }
  .file-name span:last-child { flex-shrink: 0; }
  small, .muted { color: var(--text-muted, #98a5b9); }
  small { font-size: 11px; }
  .divider { position: absolute; z-index: 5; top: 0; bottom: 0; right: -5px; width: 7px; cursor: col-resize; touch-action: none; }
  .divider:hover, .divider:active, .divider:focus-visible { background: var(--selected-border, #415b91); outline: none; }
  .browser { position: relative; background: var(--panel, #1b2029); border-right: 1px solid var(--border, #303844); }
  .browser-header { display: grid; grid-template-columns: minmax(0, 1fr); gap: 8px; border-bottom: 1px solid var(--border, #303844); padding: 10px 12px; }
  .location { display: flex; align-items: center; gap: 4px; min-width: 0; margin-left: -5px; }
  svg { display: block; width: 16px; height: 16px; fill: none; stroke: currentColor; stroke-width: 1.5; stroke-linecap: round; stroke-linejoin: round; }
  .icon-button { flex-shrink: 0; padding: 6px; border: 0; border-radius: 5px; background: transparent; color: var(--text-muted, #a0aabb); }
  .icon-button:hover:not(:disabled), .icon-button.active { background: var(--control, #242e3d); color: var(--text, #e0e5ef); }
  .library-controls { display: flex; gap: 6px; }
  .search { flex: 1; min-width: 0; font: inherit; font-size: 12px; color: var(--text, #d8dfe9); border: 1px solid var(--border, #35404f); border-radius: 5px; background: var(--background, #11151b); padding: 8px 9px; }
  /* A native menu under an icon keeps search, filter and sort on one row. */
  .icon-select { position: relative; display: grid; place-items: center; flex: 0 0 34px; border: 1px solid var(--border, #35404f); border-radius: 5px; background: var(--background, #11151b); color: var(--text-muted, #a0aabb); }
  .icon-toggle { display: grid; place-items: center; flex: 0 0 34px; padding: 0; border: 1px solid var(--border, #35404f); border-radius: 5px; background: var(--background, #11151b); color: var(--text-muted, #a0aabb); }
  .icon-select:hover, .icon-toggle:hover:not(:disabled) { background: var(--control, #242e3d); color: var(--text, #e0e5ef); }
  .icon-select.changed, .icon-toggle.changed { border-color: var(--selected-border, #415b91); background: var(--selected, #263957); color: var(--link, #c9d8ff); }
  .icon-select:focus-within { outline: 2px solid var(--focus, #8ca9ff); outline-offset: -1px; }
  .icon-select select { position: absolute; inset: 0; width: 100%; height: 100%; margin: 0; opacity: 0; font: inherit; cursor: pointer; }
  .search::placeholder { color: var(--text-muted, #98a5b9); }
  .search:focus-visible { outline: 2px solid var(--focus, #8ca9ff); outline-offset: -1px; }
  .items { scrollbar-width: thin; scrollbar-color: var(--border-strong, #415068) transparent; overflow-y: auto; flex: 1; padding: 8px; }
  .padded { margin: 8px; line-height: 1.6; }
  .library-status { display: flex; align-items: center; justify-content: space-between; gap: 8px; min-height: 18px; color: var(--text-muted, #98a5b9); font-size: 11px; }
  .select-all { display: flex; align-items: center; gap: 7px; color: var(--text-secondary, #b9c5d8); font-size: 12px; cursor: pointer; }
  .count { margin-left: auto; white-space: nowrap; font-variant-numeric: tabular-nums; }
  input[type="checkbox"] { margin: 0; width: 15px; height: 15px; flex-shrink: 0; accent-color: var(--accent, #a9c0ff); cursor: pointer; }
  .file-row { display: flex; align-items: center; gap: 5px; }
  .file-row .file { flex: 1; }
  .file-row .file-check { margin-left: 4px; }
  .selection-spacer { flex: 0 0 19px; }
  .file-icon { display: grid; place-items: center; flex: 0 0 38px; height: 32px; font-size: 10px; letter-spacing: .02em; font-weight: 650; color: var(--link, #bad0ff); background: var(--control, #2b364a); border: 1px solid var(--border-strong, #3e4d67); border-radius: 4px; }
  .file-thumbnail { display: grid; place-items: center; flex: 0 0 76px; height: 45px; overflow: hidden; border-radius: 4px; background: var(--background, #11151b); }
  .file-thumbnail img { width: 100%; height: 100%; object-fit: contain; }
  .file-thumbnail .file-icon { width: 100%; height: 100%; }
  .file-icon.file-thumbnail { background: var(--control, #2b364a); }
  .file-icon.directory { color: var(--text-secondary, #b1d7cd); background: var(--control, #263c3c); border-color: var(--border-strong, #3b5351); }
  .items.grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(100px, 1fr)); align-content: start; gap: 6px; }
  .grid > :not(.file-row) { grid-column: 1 / -1; }
  .grid .file-row { position: relative; display: block; min-width: 0; }
  .grid .file { flex-direction: column; align-items: stretch; gap: 6px; padding: 5px; }
  .grid .file-thumbnail { position: relative; flex: none; width: 100%; height: auto; aspect-ratio: 2; }
  .grid .file-thumbnail img { position: absolute; inset: 0; object-fit: cover; }
  .grid .file-check { position: absolute; z-index: 1; top: 10px; left: 10px; margin: 0; }
  .grid .selection-spacer, .grid small { display: none; }
  .grid .file-name { font-size: 11px; }
  .exported-mark { flex-shrink: 0; padding: 3px; border-radius: 4px; background: var(--success-background, #233c35); color: var(--success, #a5dfc7); }
  .exported-mark svg { width: 13px; height: 13px; }
  .grid .exported-mark { position: absolute; top: 9px; right: 9px; }
  .video-badge { position: absolute; right: 4px; bottom: 4px; padding: 2px 5px; border-radius: 3px; background: #080b12cc; color: #e0e5ef; font-size: 10px; font-variant-numeric: tabular-nums; }
  .selection-bar { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 10px; padding: 10px 15px; border-top: 1px solid var(--selected-border, #415b91); background: var(--selected, #202c42); }
  .selection-bar .primary, .selection-bar .secondary { flex: 1 0 auto; }
  .selection-bar.backup { border-color: var(--border, #303844); background: none; }
  .selection-bar span { flex: 1; min-width: 0; color: var(--text-secondary, #b9c5d8); font-size: 11px; }
  .notice-bar { display: flex; align-items: center; gap: 12px; flex-shrink: 0; padding: 7px 20px; border-bottom: 1px solid var(--border, #303844); background: var(--selected, #202c42); font-size: 12px; }
  .notice-bar span { min-width: 0; margin-right: auto; overflow-wrap: anywhere; }
  .notice-bar.failed { background: var(--error-background, #462d30); color: var(--error, #ffb4a9); }
  .index-status { color: var(--link, #aec4ff); }
  .viewer { background: var(--background, #11151b); }
  .viewer-header { display: flex; align-items: center; justify-content: space-between; gap: 8px; min-height: 59px; padding: 10px 20px; border-bottom: 1px solid var(--border, #303844); }
  .viewer-actions { display: flex; align-items: center; gap: 9px; }
  .expand { white-space: nowrap; }
  .view-modes { display: flex; gap: 2px; background: var(--panel, #202733); padding: 3px; border: 1px solid var(--border, #35404f); border-radius: 6px; }
  .view-modes button { background: transparent; border: 0; padding: 6px 11px; border-radius: 4px; color: var(--text-muted, #a0aabb); font-size: 12px; }
  .view-modes button:hover { color: var(--text, #e0e5ef); }
  .view-modes button.active { background: var(--selected-strong, #384c70); color: var(--text, #e1ebff); }
  .kind { font-size: 10px; color: var(--text-secondary, #bdcce8); background: var(--control, #293443); padding: 3px 7px; border-radius: 3px; }
  .canvas { flex: 1; min-height: 0; display: grid; grid-template: minmax(0, 1fr) / minmax(0, 1fr); place-items: center; padding: 22px; overflow: hidden; }
  .canvas.spherical { padding: 0; }
  .photo { display: block; max-width: 100%; max-height: 100%; object-fit: contain; }
  .empty { text-align: center; max-width: 290px; color: var(--text-muted, #98a5b9); line-height: 1.65; }
  .empty h3 { color: var(--text, #d8dfe9); font-size: 16px; margin: 13px 0 4px; font-weight: 600; }
  .empty p { margin: 0; }
  .empty-icon { color: var(--link, #a9c0ff); font-size: 36px; margin: 0 auto; width: 70px; height: 70px; line-height: 67px; border-radius: 50%; border: 1px solid var(--border, #35465e); background: var(--panel, #1b2433); }
  .spinner { display: block; width: 24px; height: 24px; margin: 0 auto 12px; border: 2px solid var(--border, #35465e); border-top-color: var(--accent, #a9c0ff); border-radius: 50%; animation: spin .8s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .spinner { animation: none; } }
  .photo-info { padding: 6px 12px 6px 20px; border-top: 1px solid var(--border, #303844); color: var(--text-muted, #98a5b9); font-size: 12px; }
  .info-summary { display: flex; align-items: center; gap: 12px; }
  .info-summary strong { min-width: 0; }
  .info-summary span { flex: 1 0 auto; white-space: nowrap; }
  dl { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 6px 16px; margin: 6px 0 8px; user-select: text; }
  dt { color: var(--text-muted, #7f8ca1); }
  dd { margin: 0; color: var(--text-secondary, #c2cddd); overflow-wrap: anywhere; }
  .photo-info strong { color: var(--text, #e1e6ef); font-size: 13px; }
  .error { color: var(--error, #ffb4a9); overflow-wrap: anywhere; padding: 7px 12px; }
  @media (max-width: 900px) { .canvas { padding: 12px; } .canvas.spherical { padding: 0; } .viewer-header { padding-inline: 12px; } .file-thumbnail { flex-basis: 58px; height: 40px; } }
</style>
