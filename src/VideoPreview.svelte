<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import PanoramaViewer from "./PanoramaViewer.svelte";
  import { formatDuration, type VideoDetails, type VideoSession } from "./video";

  let { path, name, suspended, onDetails }: {
    path: string;
    name: string;
    suspended: boolean;
    onDetails: (details: VideoDetails) => void;
  } = $props();

  let session = $state<VideoSession | null>(null);
  let video = $state<HTMLVideoElement>();
  let mode = $state<"sphere" | "original">("sphere");
  let loading = $state(true);
  let error = $state("");
  let playing = $state(false);
  let muted = $state(false);
  let time = $state(0);
  let ready = $state(false);
  let started = $state(false);

  onMount(() => {
    let disposed = false;
    async function open() {
      try {
        const opened = await invoke<VideoSession>("open_video", { path });
        if (disposed) {
          void invoke("close_video", { token: opened.token });
          return;
        }
        session = opened;
        mode = opened.geometry ? "sphere" : "original";
        onDetails(opened.details);
      } catch (reason) {
        if (!disposed) error = String(reason);
      } finally {
        if (!disposed) loading = false;
      }
    }
    void open();
    return () => {
      disposed = true;
      video?.pause();
      if (video) {
        video.removeAttribute("src");
        video.load();
      }
      if (session) void invoke("close_video", { token: session.token });
    };
  });

  $effect(() => {
    if (suspended) video?.pause();
  });

  async function togglePlay() {
    if (!video) return;
    if (!video.paused) video.pause();
    else {
      try {
        error = "";
        await video.play();
      } catch (reason) {
        error = String(reason);
      }
    }
  }

  function seek(event: Event) {
    if (!video) return;
    const value = Number((event.currentTarget as HTMLInputElement).value);
    video.currentTime = value;
    time = value;
  }

  function toggleMute() {
    if (video) video.muted = !video.muted;
  }
</script>

<div class="video-preview">
  {#if loading}
    <div class="message" role="status">Opening INSV video…</div>
  {:else if session}
    <div class="modes">
      <div class="switch" role="group" aria-label="Video preview mode">
        <button class={{ active: mode === "sphere" }} disabled={!session.geometry} aria-pressed={mode === "sphere"} onclick={() => mode = "sphere"}>360°</button>
        <button class={{ active: mode === "original" }} aria-pressed={mode === "original"} onclick={() => mode = "original"}>Original</button>
      </div>
      <span>{session.details.dimensions.join(" × ")} · {session.details.frameRate.toFixed(2)} fps</span>
    </div>
    <div class="stage">
      <!-- Both modes share one decoder, playback clock and audio track. -->
      <!-- svelte-ignore a11y_media_has_caption -->
      <video
        bind:this={video}
        src={session.url}
        crossorigin="anonymous"
        preload="metadata"
        playsinline
        onloadedmetadata={() => ready = true}
        ontimeupdate={() => time = video?.currentTime ?? 0}
        onplay={() => { playing = true; started = true; }}
        onpause={() => playing = false}
        onended={() => playing = false}
        onseeked={() => { if (video && video.currentTime > 0) started = true; }}
        onvolumechange={() => muted = video?.muted ?? false}
        onerror={() => {
          ready = false;
          playing = false;
          error = video?.error?.message || "Could not play this video. On Linux, install GStreamer good and libav plugins for MP4 playback.";
        }}
      ></video>
      {#if mode === "sphere" && session.geometry && video}
        <div class="sphere"><PanoramaViewer {name} {video} geometry={session.geometry} /></div>
      {/if}
      {#if error}
        <div class="message" role="alert">{error}</div>
      {:else if !ready}
        <div class="message" role="status">Loading video…</div>
      {:else if !started && mode === "sphere"}
        <button class="start-video" onclick={togglePlay}>▶ Play 360° video</button>
      {/if}
    </div>
    <div class="transport" aria-label="Video playback controls">
      <button class="play" aria-label={playing ? "Pause video" : "Play video"} disabled={!ready} onclick={togglePlay}>{playing ? "Ⅱ" : "▶"}</button>
      <span class="clock">{formatDuration(time)}</span>
      <input aria-label="Seek video" type="range" min="0" max={session.details.duration} step="0.05" value={time} disabled={!ready} oninput={seek} />
      <span class="clock">{formatDuration(session.details.duration)}</span>
      <button class="mute" aria-label={muted ? "Unmute video" : "Mute video"} disabled={!ready} onclick={toggleMute}>{muted ? "Unmute" : "Mute"}</button>
    </div>
    {#if session.projectionError}
      <p class="notice" role="status">{session.projectionError}. Original playback is available.</p>
    {:else if session.geometry?.leveled}
      <p class="notice">Calibrated 360° video · Initial horizon leveled</p>
    {:else}
      <p class="notice">Calibrated 360° video</p>
    {/if}
  {:else}
    <div class="message" role="alert">{error}</div>
  {/if}
</div>

<style>
  .video-preview { width: 100%; height: 100%; min-height: 0; display: flex; flex-direction: column; background: var(--background, #11151b); }
  .modes, .transport { display: flex; align-items: center; gap: 12px; padding: 8px 12px; border-bottom: 1px solid var(--border, #303844); flex-shrink: 0; }
  .modes { justify-content: space-between; color: var(--text-muted, #98a5b9); font-size: 11px; }
  .switch { display: flex; gap: 2px; background: var(--panel, #202733); padding: 3px; border-radius: 6px; border: 1px solid var(--border, #35404f); }
  .switch button { border: 0; background: transparent; border-radius: 4px; padding: 5px 12px; font-size: 12px; color: var(--text-muted, #a0aabb); }
  .switch button.active { background: var(--selected-strong, #384c70); color: var(--text, #e1ebff); }
  .stage { position: relative; display: grid; min-height: 0; flex: 1; place-items: center; overflow: hidden; background: #0c1016; }
  video { width: 100%; height: 100%; min-height: 0; object-fit: contain; }
  .sphere { position: absolute; inset: 0; }
  .message { flex: 1; display: grid; place-content: center; text-align: center; padding: 24px; color: var(--text-secondary, #b0bbcc); overflow-wrap: anywhere; }
  .stage .message { position: absolute; inset: 0; background: var(--background, #11151b); }
  .start-video { --focus: initial; position: absolute; z-index: 1; top: 50%; left: 50%; transform: translate(-50%, -50%); background: #263957; border: 1px solid #415b91; border-radius: 6px; padding: 12px 16px; color: #e1ebff; }
  .transport { border-top: 1px solid var(--border, #303844); border-bottom: 0; }
  .transport button { background: var(--selected, #263957); border: 1px solid var(--selected-border, #415b91); border-radius: 5px; padding: 6px 10px; white-space: nowrap; }
  .play { min-width: 37px; }
  .transport input { flex: 1; min-width: 30px; accent-color: var(--accent, #a9c0ff); }
  .clock { font-variant-numeric: tabular-nums; color: var(--text-secondary, #c2cddd); font-size: 12px; }
  .notice { margin: 0; padding: 0 12px 10px; color: var(--text-muted, #98a5b9); font-size: 11px; overflow-wrap: anywhere; }
</style>
