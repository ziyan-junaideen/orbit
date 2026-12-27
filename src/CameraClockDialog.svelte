<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";

  type Network = { name: string; saved: boolean; joined: boolean };
  type Networks = { current: string | null; cameras: Network[] };
  type ClockResult = { unixTime: number | null; error: string | null; warning: string | null };

  let { onClose }: { onClose: () => void } = $props();

  let dialog: HTMLDialogElement;
  let networks = $state<Networks | null>(null);
  let chosen = $state("");
  let password = $state("");
  // A saved password can be out of date after a camera reset, so offer to
  // replace it once an attempt has failed.
  let askPassword = $state(false);
  let searching = $state(false);
  let running = $state(false);
  let result = $state<ClockResult | null>(null);
  let error = $state("");

  const camera = $derived(networks?.cameras.find(item => item.name === chosen));
  const showPassword = $derived(!!camera && !camera.joined && (!camera.saved || askPassword));
  const done = $derived(!!result && !result.error);

  onMount(() => {
    dialog.showModal();
    void search();
  });

  async function search() {
    searching = true;
    error = "";
    result = null;
    try {
      networks = await invoke<Networks>("camera_networks");
      if (!camera) chosen = networks.cameras[0]?.name ?? "";
    } catch (reason) {
      networks = null;
      error = String(reason);
    } finally {
      searching = false;
    }
  }

  async function setClock(event: SubmitEvent) {
    event.preventDefault();
    if (!camera || running) return;
    running = true;
    error = "";
    result = null;
    try {
      result = await invoke<ClockResult>("set_camera_clock", {
        network: camera.name,
        password: (showPassword && password) || null,
        utcOffset: -new Date().getTimezoneOffset() * 60,
      });
      if (result.error) {
        error = result.error;
        askPassword = true;
      }
    } catch (reason) {
      error = String(reason);
    } finally {
      running = false;
    }
  }

  function closeDialog() {
    if (running) return;
    dialog.close();
    onClose();
  }
</script>

<dialog bind:this={dialog} aria-labelledby="clock-title" oncancel={event => { event.preventDefault(); closeDialog(); }}>
  <form onsubmit={setClock}>
    <h2 id="clock-title">Set camera clock</h2>
    <div class="body" aria-live="polite">
      {#if done}
        <p class="success">
          {result?.unixTime != null
            ? `The camera is now set to ${new Date(result.unixTime * 1000).toLocaleString()}.`
            : "The camera accepted the new time. Take a photo and check the date in its filename."}
        </p>
      {:else if running}
        <p>{camera?.joined ? "Setting the clock…" : `Joining ${chosen} and setting its clock…`}</p>
      {:else if searching}
        <p>Looking for cameras…</p>
      {:else if networks && !networks.cameras.length}
        <p>No Insta360 camera found. Unplug the camera from USB, turn it on and check that its Wi-Fi is enabled.</p>
      {:else if networks}
        {#if networks.cameras.length > 1}
          <label>Camera
            <select bind:value={chosen}>
              {#each networks.cameras as item (item.name)}<option value={item.name}>{item.name}</option>{/each}
            </select>
          </label>
        {:else}
          <p><strong>{chosen}</strong></p>
        {/if}
        {#if showPassword}
          <label>Camera Wi-Fi password
            <input type="password" autocomplete="off" minlength="8" required={!camera?.saved} placeholder={camera?.saved ? "Leave empty to use the saved password" : undefined} bind:value={password} />
          </label>
          <p>On a ONE X, find it under Settings → Wi-Fi → Wi-Fi password.</p>
        {/if}
        <p>
          Sets the camera to this computer's time and time zone.
          {#if !camera?.joined}
            {networks.current ? `This computer leaves ${networks.current} for about 15 seconds, then reconnects.` : "This computer briefly joins the camera's Wi-Fi."}
          {/if}
        </p>
      {/if}
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      {#if result?.warning}<p class="error" role="alert">{result.warning}</p>{/if}
    </div>
    <footer>
      <button type="button" class="secondary" disabled={running} onclick={closeDialog}>{done ? "Close" : "Cancel"}</button>
      {#if !done}
        {#if camera && !searching}
          <button class="primary" disabled={running}>{running ? "Setting…" : "Set clock"}</button>
        {:else}
          <button type="button" class="primary" disabled={searching} onclick={search}>Search again</button>
        {/if}
      {/if}
    </footer>
  </form>
</dialog>

<style>
  dialog { width: min(420px, calc(100vw - 32px)); padding: 0; color: var(--text, #e0e5ef); background: var(--panel, #1b2029); border: 1px solid var(--border-strong, #415068); border-radius: 10px; box-shadow: 0 20px 70px #0009; }
  dialog::backdrop { background: #080b12b8; }
  h2 { margin: 0; padding: 18px 20px; border-bottom: 1px solid var(--border, #303844); font-size: 19px; font-weight: 650; }
  .body { display: flex; flex-direction: column; gap: 12px; min-height: 110px; padding: 16px 20px; }
  p { margin: 0; color: var(--text-muted, #98a5b9); font-size: 13px; line-height: 1.5; overflow-wrap: anywhere; }
  strong { color: var(--text, #e0e5ef); font-weight: 600; }
  .success { color: var(--success, #a5dfc7); }
  .error { color: var(--error, #ffb4a9); }
  label { display: flex; flex-direction: column; gap: 6px; font-size: 12px; font-weight: 600; }
  input, select { width: 100%; padding: 9px 11px; border: 1px solid var(--border-strong, #415068); border-radius: 5px; background: var(--background, #11151b); color: var(--text, #e0e5ef); font: inherit; font-size: 13px; font-weight: 400; }
  footer { display: flex; justify-content: flex-end; gap: 12px; padding: 14px 20px; border-top: 1px solid var(--border, #303844); }
  button { padding: 9px 14px; border-radius: 5px; font-size: 12px; font-weight: 600; white-space: nowrap; }
  .secondary { border: 1px solid var(--border-strong, #415068); background: var(--control, #242e3d); color: var(--text, #d8dfe9); }
  .secondary:hover:not(:disabled) { background: var(--control-hover, #303e51); }
  .primary { border: 1px solid var(--accent, #a9c0ff); background: var(--accent, #a9c0ff); color: var(--on-accent, #152344); }
  .primary:hover:not(:disabled) { background: var(--accent-hover, #c2d1ff); }
</style>
