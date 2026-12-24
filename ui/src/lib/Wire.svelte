<script lang="ts">
  import type { Condition, Harm } from './api';

  // The form of the line says what is wrong with it, for whoever cannot tell the colors apart:
  // whole, broken into pieces where packets get lost, wavy where they are late, cut in two.
  // Where a fault has just gone, there is no harm any more.
  let { condition, harm }: { condition: Condition; harm: Harm | null } = $props();

  const id = $props.id();
  const form = $derived(
    condition === 'bad' || condition === 'doubt' ? (harm ?? 'good') : condition,
  );
  const width = $derived({ loss: 58, delay: 26, behind: 10, unknown: 13 }[form as string] ?? 0);
</script>

<div class="wire {condition}" aria-hidden="true">
  {#if form === 'good'}
    <span class="bar"></span>
  {:else if form === 'cut'}
    <span class="bar"></span>
    <svg class="cross" width="20" height="20" viewBox="0 0 20 20">
      <path d="m3 3 14 14M17 3 3 17" />
    </svg>
    <span class="bar"></span>
  {:else}
    <svg width="100%" height="20">
      <pattern {id} {width} height="20" patternUnits="userSpaceOnUse">
        {#if form === 'loss'}
          <path d="M4 10h11M24 10h3M36 10h13" />
        {:else if form === 'delay'}
          <path d="M-13 10q6.5 -14 13 0t13 0t13 0t13 0" />
        {:else if form === 'behind'}
          <path d="M5 10h.01" />
        {:else}
          <path d="M3 10h6" />
        {/if}
      </pattern>
      <rect width="100%" height="20" fill="url(#{id})" stroke="none" />
    </svg>
  {/if}
</div>

<style>
  .wire {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 20px;
    stroke: currentColor;
    stroke-linecap: round;
    fill: none;
  }
  .bar {
    flex: 1;
    height: 3px;
    border-radius: 9px;
    background: currentColor;
  }
  .good {
    color: var(--good);
  }
  .bad {
    color: var(--bad);
    stroke-width: 6px;

    & .bar {
      height: 6px;
    }
  }
  .doubt {
    color: var(--doubt);
    stroke-width: 5px;

    & .bar {
      height: 5px;
    }
  }
  .cross {
    flex: none;
    stroke-width: 4px;
  }
  .behind {
    color: var(--muted);
    stroke-width: 3px;
  }
  .unknown {
    color: var(--edge);
    stroke-width: 2.5px;
  }
</style>
