<script lang="ts">
  import { t } from './language';
  import { api, type About, type Status } from './api';

  interface Props {
    simulation: NonNullable<Status['simulation']>;
    scenarios: About['scenarios'];
    /** Asks for the new state right away. */
    onchange: () => void;
  }
  let { simulation, scenarios, onchange }: Props = $props();

  let height = $state(0);
  // Whatever the page scrolls to must not end up behind this.
  $effect(() => {
    const { style } = document.documentElement;
    style.scrollPaddingBlockStart = `${height}px`;
    return () => (style.scrollPaddingBlockStart = '');
  });
</script>

<section aria-labelledby="simulation" bind:offsetHeight={height}>
  <div class="top">
    <h2 id="simulation">{t('محاكاة', 'Simulation')}</h2>
    <p>
      {t(
        'ما تراه الآن وهمي. القياس الحقيقي مستمر ويُسجَّل وحده.',
        'None of this is real. Actual monitoring continues in the background.',
      )}
    </p>
    <label class="switch">
      <input
        type="checkbox"
        role="switch"
        checked={simulation.tour}
        onchange={(e) => api.setTour(e.currentTarget.checked).then(onchange)}
      />
      {t('تنقّل تلقائي', 'Run through all')}
    </label>
    <button type="button" class="end" onclick={() => api.endSimulation().then(onchange)}>
      {t('إنهاء المحاكاة', 'End the simulation')}
    </button>
  </div>
  <div class="scenarios">
    {#each scenarios as { id, name } (id)}
      <button
        type="button"
        aria-pressed={simulation.scenario === id}
        onclick={() => api.simulate(id).then(onchange)}
      >
        {name}
      </button>
    {/each}
  </div>
  <p>
    <b>{t('في الشبكة الوهمية الآن:', 'In the simulated network now:')}</b>
    {simulation.pretends}
  </p>
</section>

<style>
  section {
    /* Turned inside out, so that nobody takes this for the real thing. */
    --text: #0d1013;
    --ground: #e6eaed;
    --muted: #4d5963;
    --edge: #a9b4bd;
    position: sticky;
    inset-block-start: 0;
    z-index: 5;
    padding: 0.75rem var(--side) 0.8rem;
    color: var(--text);
    background: var(--ground);
  }
  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.35rem 1.1rem;
  }
  h2 {
    font-weight: 700;
  }
  p {
    margin: 0;
    font-size: 0.9375rem;
  }
  b {
    font-weight: 600;
  }
  .switch {
    margin-inline-start: auto;
    font-size: 0.9375rem;
  }
  .scenarios {
    display: flex;
    flex-wrap: wrap;
    gap: 0.4rem;
    margin-block: 0.65rem 0.55rem;
  }
  button {
    height: 2rem;
    padding-inline: 0.7rem;
    font-size: 0.875rem;

    &:hover:not(:disabled) {
      background: #0d10131a;
    }
    &[aria-pressed='true'],
    &.end {
      border-color: var(--text);
      color: var(--ground);
      background: var(--text);

      &:hover:not(:disabled) {
        background: #2b343c;
      }
    }
  }
  .end {
    height: 2.25rem;
    font-weight: 600;
  }
  /* One row less in the smallest window. */
  @media (width < 50rem) {
    .scenarios button {
      padding-inline: 0.5rem;
    }
  }
</style>
