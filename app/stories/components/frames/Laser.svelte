<script lang="ts">
  import LaserMark from "../../../src/lib/LaserMark.svelte";
  import LaserShot from "../../../src/lib/LaserShot.svelte";
  import { LASER_IMPACTS, LASER_TYPES } from "../../../src/lib/lasers";

  /** `t` is the time since the shot fired, and the head takes 300 ms to arrive. */
  let { t = 260 }: { t?: number } = $props();
</script>

<div>
  {#each LASER_TYPES as type, i (type)}
    <figure>
      <svg width="260" height="70" viewBox="0 0 260 70">
        {#if t > 300}<LaserMark impact={LASER_IMPACTS[i % LASER_IMPACTS.length]} at={{ x: 220, y: 35 }} age={t - 300} seed={i + 1} />{/if}
        <LaserShot {type} from={{ x: 20, y: 35 }} to={{ x: 220, y: 35 }} seed={i + 1} {t} flight={300} />
      </svg>
      <figcaption class="muted">{type}{t > 300 ? `, ${LASER_IMPACTS[i % LASER_IMPACTS.length]}` : ""}</figcaption>
    </figure>
  {/each}
</div>

<style>
  div { display: grid; grid-template-columns: repeat(2, auto); gap: 8px 24px; }
  figure { margin: 0; }
  figcaption { font-size: 12px; text-align: center; }
</style>
