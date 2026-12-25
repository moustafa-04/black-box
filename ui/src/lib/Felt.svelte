<script lang="ts">
  import { t } from './language';
  import type { Status } from './api';
  import Mark from './Mark.svelte';

  interface Props {
    status: Status;
    onmark: () => void;
  }
  let { status, onmark }: Props = $props();

  /** With other games only the button is there, unless the user wants it otherwise. */
  const keyed = $derived(status.play.others || (status.game?.main ?? true));
  const noted = $derived(status.moment !== null && status.at - status.moment.at < 4000);
</script>

<button type="button" onclick={onmark}>
  <!-- Both lie on top of each other, so that nothing moves. -->
  <span class={{ hidden: noted }} aria-hidden={noted}>
    {t('شعرتُ بتأخّر', 'I felt lag')}
    {#if keyed}<kbd>{status.play.key}</kbd>{/if}
  </span>
  <span class={{ hidden: !noted }} aria-live="polite">
    {#if noted}<Mark tone="good" size={18} />{t('سُجّلت اللحظة', 'Moment noted')}{/if}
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
