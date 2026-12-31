<script lang="ts">
  import { rightToLeft, t } from './language';
  import type { Level } from './api';

  let { level }: { level: Level } = $props();

  const names = {
    low: t('ثقة ضعيفة', 'Low confidence'),
    medium: t('ثقة متوسطة', 'Medium confidence'),
    high: t('ثقة عالية', 'High confidence'),
  };
  const filled = $derived({ low: 1, medium: 2, high: 3 }[level]);
</script>

<span class="confidence">
  <svg width="17" height="14" viewBox="0 0 17 14" aria-hidden="true">
    {#each [0, 1, 2] as bar}
      <rect
        x={0.5 + (rightToLeft ? 2 - bar : bar) * 6}
        y={9 - bar * 4}
        width="4"
        height={5 + bar * 4}
        rx="1.25"
        fill="currentColor"
        opacity={bar < filled ? 1 : 0.28}
      />
    {/each}
  </svg>
  {names[level]}
</span>

<style>
  .confidence {
    display: inline-flex;
    align-items: baseline;
    gap: 0.45rem;
    white-space: nowrap;
  }
</style>
