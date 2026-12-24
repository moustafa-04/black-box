<script lang="ts">
  import type { Tone } from './api';

  // Every tone has its own shape, so the state is readable without seeing the color.
  let { tone, size = 24 }: { tone: Tone; size?: number | string } = $props();
</script>

<svg
  class="mark {tone}"
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="2.25"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  {#if tone === 'good'}
    <circle cx="12" cy="12" r="9.5" />
    <path d="m7.8 12.4 2.9 2.9 5.6-6" />
  {:else if tone === 'doubt'}
    <path d="M12 3 22 20.5H2Z" />
    <path d="M12 10v4.4M12 17.4v.1" />
  {:else if tone === 'bad'}
    <path d="M8 2.5h8L21.5 8v8L16 21.5H8L2.5 16V8Z" />
    <path d="m8.8 8.8 6.4 6.4M15.2 8.8l-6.4 6.4" />
  {:else}
    <circle cx="12" cy="12" r="9.5" stroke-dasharray="3 4.5" />
    <path d="M12 7.5V12l3 2" />
  {/if}
</svg>

<style>
  .mark {
    flex: none;
  }
  .good {
    color: var(--good);
  }
  .doubt {
    color: var(--doubt);
  }
  .bad {
    color: var(--bad);
  }
  .waiting {
    color: var(--muted);
  }
</style>
