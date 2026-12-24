<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  let { camera, size = 24 }: { camera: boolean; size?: number } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  {#if camera}
    <rect x="7" y="2" width="10" height="20" rx="3" />
    <circle cx="12" cy="7.5" r="2.8" />
    <path d="M11 17.5h2" />
  {:else}
    <rect x="3" y="6" width="18" height="12" rx="2.5" />
    <path d="M3 13.5h18M17 15.8h.01" />
  {/if}
</svg>

<style>
  svg { display: block; flex-shrink: 0; }
</style>
