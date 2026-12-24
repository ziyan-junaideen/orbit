<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { sourceDetails, type Source } from "./sources";

  let { sources, mounting, message, sourceError, onOpen, onChooseFolder, onSetClock, onRetry }: {
    sources: Source[];
    mounting: string | null;
    message: string;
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
    {#if sourceError}
      <p class="error" role="alert">{sourceError} <button class="link" onclick={onRetry}>Try again</button></p>
    {/if}
    {#if sources.length}
      <p>Choose a connected device or a folder on this computer.</p>
      <ul>
        {#each sources as source (source.id)}
          {const details = $derived(sourceDetails(source))}
          <li>
            <button class="device" disabled={!source.browsePath && !!mounting} title={[details, source.mountPath].filter(Boolean).join("\n") || undefined} onclick={() => onOpen(source)}>
              <span class="symbol" aria-hidden="true">▣</span>
              <span class="label">
                <strong>{source.name}</strong>
                {#if details}<small>{details}</small>{/if}
                <small>{mounting === source.id ? "Mounting…" : source.mountPath ? "Ready to browse" : "Click to mount"}</small>
              </span>
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <p>Connect your camera in USB disk mode or insert a memory card. It will appear here automatically.</p>
    {/if}
    <button class={["folder", { prominent: !sources.length }]} onclick={onChooseFolder}>Open folder…</button>
    <p class="clock"><button class="link" onclick={onSetClock}>Set camera clock…</button></p>
  </div>
</main>

<style>
  .start { flex: 1; min-height: 0; overflow-y: auto; display: grid; padding: 32px 24px; background: #11151b; }
  .content { margin: auto; width: 100%; max-width: 560px; text-align: center; }
  h1 { margin: 0 0 8px; font-size: 22px; font-weight: 650; letter-spacing: -.02em; }
  p { margin: 0 auto; max-width: 400px; color: #98a5b9; line-height: 1.6; }
  .error { margin-bottom: 14px; color: #ffb4a9; overflow-wrap: anywhere; }
  .link { padding: 0; border: 0; background: none; color: #9db7ff; text-decoration: underline; }
  ul { display: flex; flex-wrap: wrap; justify-content: center; gap: 12px; list-style: none; margin: 24px 0 0; padding: 0; }
  li { flex: 0 1 250px; min-width: 0; }
  .device { display: flex; align-items: center; gap: 13px; width: 100%; padding: 16px; text-align: left; background: #1b2029; border: 1px solid #35404f; border-radius: 8px; }
  .device:hover:not(:disabled) { background: #242e3d; border-color: #415b91; }
  .symbol { color: #9db7ff; font-size: 24px; }
  .label { display: flex; flex-direction: column; gap: 4px; min-width: 0; }
  strong { font-size: 14px; font-weight: 550; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  small { color: #98a5b9; font-size: 12px; overflow-wrap: anywhere; }
  .folder { margin-top: 24px; padding: 9px 16px; border: 1px solid #415068; border-radius: 5px; background: #242e3d; color: #d8dfe9; font-weight: 600; }
  .folder:hover { background: #303e51; }
  .clock { margin-top: 18px; font-size: 13px; }
  .folder.prominent { border-color: #a9c0ff; background: #a9c0ff; color: #152344; }
  .folder.prominent:hover { background: #c2d1ff; }
</style>
