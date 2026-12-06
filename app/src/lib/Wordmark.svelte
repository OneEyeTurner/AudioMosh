<script lang="ts">
  let { large = false }: { large?: boolean } = $props();
</script>

<span class="wordmark" class:large>
  <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
    <defs>
      <linearGradient id="wm-grad" x1="0" y1="0" x2="1" y2="1">
        <stop offset="0" stop-color="#8b5cf6" />
        <stop offset="1" stop-color="#22d3ee" />
      </linearGradient>
    </defs>
    <rect x="2" y="9" width="3.5" height="6" rx="1.75" fill="url(#wm-grad)" />
    <rect x="7.5" y="4" width="3.5" height="16" rx="1.75" fill="url(#wm-grad)" />
    <rect x="13" y="7" width="3.5" height="10" rx="1.75" fill="url(#wm-grad)" />
    <rect x="18.5" y="10" width="3.5" height="4" rx="1.75" fill="url(#wm-grad)" />
  </svg>
  <span class="text">Audio<b>Mosh</b></span>
</span>

<style>
  .wordmark { display: inline-flex; align-items: center; gap: 8px; font-weight: 500; letter-spacing: -0.02em; font-size: 17px; }
  svg { width: 22px; height: 22px; }
  b { font-weight: 800; }
  .large { font-size: 28px; gap: 10px; }
  .large svg { width: 34px; height: 34px; }
</style>
