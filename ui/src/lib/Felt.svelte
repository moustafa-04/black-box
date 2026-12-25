<script lang="ts">
  import type { Status } from './api';
  import Mark from './Mark.svelte';

  interface Props {
    status: Status;
    /** What does the same while the game is in front. */
    key: string;
    onmark: () => void;
  }
  let { status, key, onmark }: Props = $props();

  const noted = $derived(status.moment !== null && status.at - status.moment.at < 4000);
</script>

<button type="button" onclick={onmark}>
  <!-- Both lie on top of each other, so that nothing moves. -->
  <span class={{ hidden: noted }} aria-hidden={noted}>حسيت بلاق <kbd>{key}</kbd></span>
  <span class={{ hidden: !noted }} aria-live="polite">
    {#if noted}<Mark tone="good" size={18} />سُجّلت اللحظة{/if}
  </span>
</button>

<style>
  button {
    display: grid;
    place-items: center;
  }
  span {
    grid-area: 1 / 1;
    display: inline-flex;
    align-items: center;
    gap: 0.55rem;
    transition: opacity 120ms ease-out;
  }
  .hidden {
    opacity: 0;
  }
  kbd {
    padding: 0 0.4rem;
    border: 1px solid var(--edge);
    border-block-end-width: 2px;
    border-radius: 5px;
    color: var(--muted);
    font: inherit;
    font-size: 0.75rem;
    line-height: 1.45;
  }
</style>
