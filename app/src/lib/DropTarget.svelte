<script lang="ts">
  import Icon from "./Icon.svelte";
</script>

<!-- The native drop lands on the window, so this only shows where. It never takes the pointer. -->
<div class="drop" data-testid="drop-target" aria-hidden="true">
  <div class="box">
    <Icon name="upload" size={32} />
    <p class="big">Drop to add to the queue</p>
    <p class="muted">Audio files only: WAV, FLAC, MP3, Ogg Vorbis, AAC .m4a</p>
  </div>
</div>

<style>
  .drop {
    position: fixed; inset: 0; z-index: 60; display: grid; place-items: center; padding: 16px;
    background: rgba(11, 13, 18, 0.72); backdrop-filter: blur(3px); pointer-events: none;
  }
  .box {
    display: flex; flex-direction: column; align-items: center; gap: 6px; text-align: center;
    width: min(100%, 460px); padding: 36px 24px; color: var(--accent-text);
    border: 2px dashed var(--accent); border-radius: var(--radius); background: var(--surface);
  }
  .big { font-size: 18px; font-weight: 700; color: var(--text); }
</style>
