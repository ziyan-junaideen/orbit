<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  let { path, root, onBrowse }: {
    path: string;
    // Mount point of the device being browsed. Its parents are not useful.
    root: string | null;
    onBrowse: (path: string) => void;
  } = $props();

  const maxShown = 3;
  const crumbs = $derived.by(() => {
    const parts = path.split("/").filter(Boolean);
    const all = parts.map((label, index) => ({ label, path: "/" + parts.slice(0, index + 1).join("/") }));
    if (root && root !== "/") return all.slice(root.split("/").filter(Boolean).length - 1);
    return [{ label: "/", path: "/" }, ...all];
  });
  const shown = $derived(crumbs.slice(-maxShown));
  const hidden = $derived(crumbs.at(-maxShown - 1));
</script>

<nav aria-label="Folder path" title={path}>
  {#if hidden}
    <button aria-label={`Open ${hidden.label}`} title={hidden.path} onclick={() => onBrowse(hidden.path)}>…</button>
    <span class="divider" aria-hidden="true">›</span>
  {/if}
  {#each shown as crumb, index (crumb.path)}
    {#if index}<span class="divider" aria-hidden="true">›</span>{/if}
    {#if index === shown.length - 1}
      <span class="current" aria-current="page">{crumb.label}</span>
    {:else}
      <button title={crumb.path} onclick={() => onBrowse(crumb.path)}>{crumb.label}</button>
    {/if}
  {/each}
</nav>

<style>
  nav { display: flex; align-items: center; flex: 1; min-width: 0; font-size: 12px; }
  button, .current { min-width: 0; padding: 4px 5px; border-radius: 4px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  button { flex: 0 1 auto; border: 0; background: transparent; color: var(--link, #9db7ff); }
  button:hover { background: var(--control, #242e3d); }
  /* Keep the open folder readable and shorten its parents first. */
  .current { flex: 0 0.2 auto; color: var(--text, #e0e5ef); font-weight: 600; }
  .divider { flex-shrink: 0; color: var(--text-muted, #66738a); }
</style>
