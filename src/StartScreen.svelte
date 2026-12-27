<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import SourceIcon from "./SourceIcon.svelte";
  import type { Source } from "./sources";

  let { sources, mounting, ejecting, message, notice, sourceError, onOpen, onChooseFolder, onSetClock, onRetry }: {
    sources: Source[];
    mounting: string | null;
    /** The device that is being ejected. */
    ejecting: string | null;
    message: string;
    notice: string;
    sourceError: string;
    onOpen: (source: Source) => void;
    onChooseFolder: () => void;
    onSetClock: () => void;
    onRetry: () => void;
  } = $props();
</script>

<main class="start">
  <div class="content">
    <h1>Open 360° media</h1>
    {#if message}<p class="error" role="alert">{message}</p>{/if}
    {#if notice}<p class="notice" role="status">{notice}</p>{/if}
    {#if sourceError}
      <p class="error" role="alert">{sourceError} <button class="link" onclick={onRetry}>Try again</button></p>
    {/if}
    {#if sources.length}
      <p>Choose a connected device or a folder on this computer.</p>
      <ul>
        {#each sources as source (source.id)}
          <li>
            <button class="device" disabled={(!source.browsePath && !!mounting) || ejecting === source.id} title={source.mountPath ?? undefined} onclick={() => onOpen(source)}>
              <span class="symbol"><SourceIcon camera={source.isCamera} /></span>
              <span class="label">
                <strong>{source.name}</strong>
                <small>{mounting === source.id ? "Mounting…" : ejecting === source.id ? "Ejecting…" : source.mountPath ? "Ready to browse" : "Click to mount"}</small>
              </span>
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <p>Connect your camera in USB disk mode or insert a memory card. It will appear here automatically.</p>
    {/if}
    <div class="actions">
      <button class={["action", { prominent: !sources.length }]} onclick={onChooseFolder}>Open folder…</button>
      <button class="action" onclick={onSetClock}>Set camera clock…</button>
    </div>
    {#if !sources.length}
      <p class="hint">To set the clock, turn the camera on with USB unplugged. Orbit connects over the camera's Wi-Fi.</p>
    {/if}
  </div>
</main>

<style>
  .start { flex: 1; min-height: 0; overflow-y: auto; display: grid; padding: 32px 24px; background: var(--background, #11151b); }
  .content { margin: auto; width: 100%; max-width: 560px; text-align: center; }
  h1 { margin: 0 0 8px; font-size: 22px; font-weight: 650; letter-spacing: -.02em; }
  p { margin: 0 auto; max-width: 400px; color: var(--text-muted, #98a5b9); line-height: 1.6; }
  .error { margin-bottom: 14px; color: var(--error, #ffb4a9); overflow-wrap: anywhere; }
  .notice { margin-bottom: 14px; color: var(--success, #a5dfc7); overflow-wrap: anywhere; }
  .link { padding: 0; border: 0; background: none; color: var(--link, #9db7ff); text-decoration: underline; }
  ul { display: flex; flex-wrap: wrap; justify-content: center; gap: 12px; list-style: none; margin: 24px 0 0; padding: 0; }
  li { flex: 0 1 240px; min-width: 0; }
  .device { display: flex; align-items: center; gap: 13px; width: 100%; padding: 14px; text-align: left; background: var(--panel, #1b2029); border: 1px solid var(--border, #35404f); border-radius: 10px; }
  .device:hover:not(:disabled) { background: var(--control, #242e3d); border-color: var(--selected-border, #415b91); }
  .symbol { display: grid; flex-shrink: 0; place-items: center; width: 44px; height: 44px; border-radius: 8px; background: var(--selected, #263250); color: var(--link, #a9c0ff); }
  .label { display: flex; flex-direction: column; gap: 4px; min-width: 0; }
  strong { font-size: 15px; font-weight: 600; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  small { color: var(--text-muted, #98a5b9); font-size: 12px; }
  .actions { display: flex; flex-wrap: wrap; justify-content: center; gap: 10px; margin-top: 24px; }
  .hint { margin-top: 14px; font-size: 12px; }
  .action { padding: 9px 16px; border: 1px solid var(--border-strong, #415068); border-radius: 5px; background: var(--control, #242e3d); color: var(--text, #d8dfe9); font-weight: 600; }
  .action:hover { background: var(--control-hover, #303e51); }
  .action.prominent { border-color: var(--accent, #a9c0ff); background: var(--accent, #a9c0ff); color: var(--on-accent, #152344); }
  .action.prominent:hover { background: var(--accent-hover, #c2d1ff); }
</style>
