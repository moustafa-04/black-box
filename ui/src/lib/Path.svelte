<script lang="ts">
  import { t } from './language';
  import { fade } from 'svelte/transition';
  import { prefersReducedMotion } from 'svelte/motion';
  import type { Leg, Tone } from './api';
  import Device from './Device.svelte';
  import Mark from './Mark.svelte';
  import Wire from './Wire.svelte';

  let { legs }: { legs: Leg[] } = $props();

  const tones: Record<Leg['condition'], Tone | null> = {
    good: 'good',
    bad: 'bad',
    doubt: 'doubt',
    behind: null,
    unknown: null,
  };
  const quickly = $derived({ duration: prefersReducedMotion.current ? 0 : 160 });

  /** Nothing gets through to what is behind a cut. */
  const isolated = $derived.by(() => {
    const cut = legs.findIndex((l) => l.harm === 'cut');
    return (i: number) => cut >= 0 && i >= cut;
  });
</script>

<ol
  class="path"
  style:--legs={legs.length}
  aria-label={t('الطريق من جهازك إلى خادم اللعبة', 'The route from your PC to the game server')}
>
  <li style:--device={1}>
    <span class="device"><Device role="pc" size={32} /></span>
    <span class="name">{t('جهازك', 'Your PC')}</span>
  </li>
  {#each legs as leg, i (leg.role)}
    <li
      class={[leg.condition, { isolated: isolated(i), trouble: leg.trouble }]}
      style:--link={2 * i + 2}
      style:--device={2 * i + 3}
    >
      {#key `${leg.condition} ${leg.harm}`}
        <span class="link" in:fade={quickly}>
          {#if leg.condition === 'bad'}
            <span class="flag">{t('هنا المشكلة', 'The problem is here')}</span>
          {:else if leg.condition === 'doubt'}
            <span class="flag">{leg.says}</span>
          {/if}
          {#if leg.value}
            <bdi class="value" dir="ltr">
              {leg.value.amount}<small class={{ percent: leg.value.unit === '%' }}>
                {leg.value.unit}
              </small>
            </bdi>
          {/if}
          {#if leg.condition !== 'doubt'}
            {const tone = $derived(tones[leg.condition])}
            <span class={['says', { alone: leg.condition === 'bad' && !leg.value }]}>
              {#if tone && leg.condition !== 'bad'}<Mark {tone} size={15} />{/if}{leg.says}
            </span>
          {/if}
        </span>
        <span class="line" in:fade={quickly}>
          <Wire condition={leg.condition} harm={leg.harm} />
        </span>
      {/key}
      {#if leg.trouble}<span class="flag over" in:fade={quickly}>
          {t('هنا المشكلة', 'The problem is here')}
        </span>{/if}
      <span class={['device', leg.role]}><Device role={leg.role} size={32} /></span>
      <span class="name">
        <bdi>{leg.name}</bdi>
        {#if leg.remark}<span class="remark">{leg.remark}</span>{/if}
      </span>
    </li>
  {/each}
</ol>

<style>
  .path {
    display: grid;
    /* The PC, and then for every link its line and the device at its end. */
    grid-template-columns: auto repeat(var(--legs), minmax(0, 1fr) auto);
    grid-template-rows: 6.25rem 4.25rem auto;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: contents;
  }
  .link {
    grid-area: 1 / var(--link);
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: end;
    /* Wider than the line if it must be: there is room above the devices. */
    margin-inline: -1.75rem;
    padding-block-end: 0.15rem;
    text-align: center;
    white-space: nowrap;
  }
  .line {
    grid-area: 2 / var(--link);
    align-self: center;
    /* Goes on under the edges of the devices, so that no gap is left. */
    margin-inline: -0.5rem;
  }
  .device {
    z-index: 1;
    grid-area: 2 / var(--device);
    display: grid;
    place-items: center;
    width: 4.25rem;
    height: 4.25rem;
    border: 1.5px solid var(--edge);
    border-radius: 1.25rem;
    background: var(--raised);
    transition:
      color 160ms ease-out,
      border-color 160ms ease-out;
  }
  .internet,
  .game {
    border-radius: 50%;
  }
  .name {
    grid-area: 3 / var(--device);
    justify-self: center;
    /* The first and the last one reach to the edges of a narrow window, and not beyond. */
    width: calc(4.25rem + 2 * 2.25rem);
    margin-inline: -9rem;
    padding-block-start: 0.55rem;
    font-weight: 600;
    line-height: 1.4;
    text-align: center;
    overflow-wrap: break-word;
  }
  .value {
    font-size: 1.25rem;
    font-weight: 600;
    line-height: 1.35;
  }
  .value small {
    margin-inline-start: 0.25rem;
    color: var(--muted);
    font-size: 0.8125rem;
    font-weight: 400;
  }
  .value .percent {
    margin: 0;
    font-size: 1em;
    font-weight: inherit;
  }
  .says {
    display: inline-flex;
    align-items: center;
    gap: 0.3rem;
    color: var(--muted);
    font-size: 0.875rem;
    line-height: 1.5;
  }
  .flag {
    position: relative;
    margin-block-end: 0.4rem;
    padding: 0.2rem 0.7rem;
    border-radius: 6px;
    color: var(--ink);
    background: var(--bad);
    font-size: 0.9375rem;
    font-weight: 700;
    line-height: 1.5;

    &::after {
      content: '';
      position: absolute;
      inset-block-start: 100%;
      inset-inline-start: calc(50% - 6px);
      border: 6px solid transparent;
      border-block-start-color: var(--bad);
      border-block-end-width: 0;
    }
  }
  /* The fault is at the device itself. */
  .over {
    grid-area: 1 / var(--device);
    align-self: end;
    justify-self: center;
    margin-inline: -4rem;
    margin-block-end: 0.75rem;
    white-space: nowrap;
  }
  .doubt .flag {
    background: var(--doubt);

    &::after {
      border-block-start-color: var(--doubt);
    }
  }
  .bad .value,
  .bad .value small,
  .bad .says {
    color: var(--bad);
  }
  .bad .value {
    font-size: 1.5rem;
  }
  .bad .says {
    font-weight: 600;
  }
  .bad .says.alone {
    font-size: 1.375rem;
  }
  .isolated .device {
    border-style: dashed;
    color: var(--muted);
    background: var(--ground);
  }
  .isolated .name {
    color: var(--muted);
  }
  .remark {
    display: block;
    color: var(--muted);
    font-size: 0.8125rem;
    font-weight: 400;
  }
  .trouble .device {
    border: 3px solid var(--bad);
  }
  .trouble .remark {
    color: var(--bad);
    font-size: 0.875rem;
    font-weight: 600;
  }
  @media (width < 52rem) {
    .name {
      width: 6.75rem;
    }
  }
</style>
