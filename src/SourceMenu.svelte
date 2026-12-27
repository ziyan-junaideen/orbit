<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { tick } from "svelte";
  import SourceIcon from "./SourceIcon.svelte";
  import { withinMount, type Source } from "./sources";

  let { sources, path, mounting, sourceError, canEject, onOpen, onEject, onChooseFolder, onSetClock, onRetry }: {
    sources: Source[];
    path: string | null;
    mounting: string | null;
    sourceError: string;
    /** False while Orbit is using a device. */
    canEject: boolean;
    onOpen: (source: Source) => void;
    onEject: (source: Source) => void;
    onChooseFolder: () => void;
    onSetClock: () => void;
    onRetry: () => void;
  } = $props();

  let root: HTMLDivElement;
  let trigger: HTMLButtonElement;
  let menu = $state<HTMLDivElement>();
  let shown = $state(false);

  const active = $derived(sources.find(source => withinMount(path, source.mountPath)));
  const label = $derived(mounting ? "Mounting…" : active?.name ?? (path?.split("/").filter(Boolean).at(-1) || path || "Choose source"));

  function menuItems() {
    return [...(menu?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [])];
  }

  async function show() {
    shown = true;
    await tick();
    menuItems()[0]?.focus();
  }

  function hide(restoreFocus = true) {
    shown = false;
    if (restoreFocus) trigger.focus();
  }

  function choose(action: () => void) {
    hide();
    action();
  }

  function keydown(event: KeyboardEvent) {
    if (!shown) {
      if (event.key !== "ArrowDown") return;
      void show();
    } else if (event.key === "Escape") {
      // Closing the menu must not also collapse an expanded preview.
      event.stopPropagation();
      hide();
    } else {
      const items = menuItems();
      const index = items.indexOf(document.activeElement as HTMLButtonElement);
      switch (event.key) {
        case "ArrowDown": items[(index + 1) % items.length]?.focus(); break;
        case "ArrowUp": items.at(index <= 0 ? -1 : index - 1)?.focus(); break;
        case "Home": items[0]?.focus(); break;
        case "End": items.at(-1)?.focus(); break;
        default: return;
      }
    }
    event.preventDefault();
  }
</script>

<svelte:window onpointerdown={event => { if (shown && !root.contains(event.target as Node)) hide(false); }} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="source-menu" bind:this={root} onkeydown={keydown} onfocusout={event => { if (shown && event.relatedTarget && !root.contains(event.relatedTarget as Node)) hide(false); }}>
  <button class="trigger" bind:this={trigger} aria-haspopup="menu" aria-expanded={shown} title={path ?? "Switch device or folder"} onclick={() => shown ? hide() : show()}>
    <span class="symbol" aria-hidden="true">{#if active}<SourceIcon camera={active.isCamera} size={16} />{:else}▤{/if}</span>
    <span class="name">{label}</span>
    <span class="chevron" aria-hidden="true"></span>
  </button>
  {#if shown}
    <div class="menu" role="menu" aria-label="Switch device or folder" bind:this={menu}>
      {#each sources as source (source.id)}
        <button role="menuitem" class={{ active: source === active }} aria-current={source === active} disabled={!source.browsePath && !!mounting} title={source.mountPath ?? undefined} onclick={() => choose(() => onOpen(source))}>
          <span class="symbol"><SourceIcon camera={source.isCamera} size={16} /></span>
          <span class="name">{source.name}</span>
          <small>{source === active ? "Current" : mounting === source.id ? "Mounting…" : source.mountPath ? "" : "Mount"}</small>
        </button>
      {:else}
        <p>No devices connected</p>
      {/each}
      {#if sourceError}
        <p class="error">{sourceError}</p>
        <button role="menuitem" onclick={onRetry}>Try again</button>
      {/if}
      <div class="separator" role="separator"></div>
      {#if active?.canEject}
        <button role="menuitem" disabled={!canEject} title="Unmount it so that it can be unplugged" onclick={() => choose(() => onEject(active))}>
          <span class="symbol" aria-hidden="true">⏏</span>
          <span class="name">Eject {active.name}</span>
        </button>
      {/if}
      <button role="menuitem" onclick={() => choose(onChooseFolder)}>
        <span class="symbol" aria-hidden="true">▤</span>
        <span class="name">Open folder…</span>
      </button>
      <button role="menuitem" onclick={() => choose(onSetClock)}>
        <span class="symbol" aria-hidden="true">◷</span>
        <span class="name">Set camera clock…</span>
      </button>
    </div>
  {/if}
</div>

<style>
  .source-menu { position: relative; min-width: 0; }
  button { display: flex; align-items: center; gap: 9px; min-width: 0; text-align: left; border-radius: 5px; }
  .trigger { max-width: min(320px, 45vw); padding: 8px 12px; border: 1px solid var(--border-strong, #415068); background: var(--control, #242e3d); color: var(--text, #d8dfe9); font-weight: 600; }
  .trigger:hover, .trigger[aria-expanded="true"] { background: var(--control-hover, #303e51); }
  .name { flex: 1; min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  .symbol { flex: 0 0 16px; text-align: center; color: var(--link, #9db7ff); font-size: 15px; line-height: 1; }
  .chevron { flex-shrink: 0; width: 7px; height: 7px; margin: -4px 1px 0 3px; border: solid var(--text-muted, #a0aabb); border-width: 0 1.5px 1.5px 0; transform: rotate(45deg); }
  .menu { position: absolute; z-index: 20; top: calc(100% + 6px); left: 0; width: 270px; max-height: 60vh; overflow-y: auto; padding: 6px; border: 1px solid var(--border-strong, #415068); border-radius: 8px; background: var(--panel, #1b2029); box-shadow: 0 12px 36px #0009; }
  .menu button { width: 100%; padding: 9px 10px; border: 0; background: transparent; }
  .menu button:hover:not(:disabled) { background: var(--control, #242e3d); }
  .menu button.active { background: var(--selected, #263957); }
  small { color: var(--text-muted, #98a5b9); font-size: 11px; }
  p { margin: 0; padding: 9px 10px; color: var(--text-muted, #98a5b9); font-size: 12px; overflow-wrap: anywhere; }
  .error { color: var(--error, #ffb4a9); }
  .separator { height: 1px; margin: 6px 0; background: var(--border, #303844); }
</style>
