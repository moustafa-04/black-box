<script lang="ts">
  import { rightToLeft, t } from './language';
  import { tick } from 'svelte';
  import { slide } from 'svelte/transition';
  import { prefersReducedMotion } from 'svelte/motion';
  import type { Lag, Review } from './api';
  import Advice from './Advice.svelte';
  import Confidence from './Confidence.svelte';
  import { clock, day, duration, hour } from './format';
  import Mark from './Mark.svelte';
  import { bringUp, type Element } from './scroll';

  /** What was wrong in the latest match, and in the ones before. */
  let {
    reviews,
    now,
    onopen,
  }: {
    reviews: Review[];
    now: number;
    /** Shows a moment of a match in the timeline. */
    onopen: (at: number, match: Review) => void;
  } = $props();

  let section: Element = null;

  /** Shows the latest one. */
  export async function show() {
    start = null;
    // What is above it can change at the same time.
    await tick();
    bringUp(section);
  }

  const FEW = 6;
  /** Two numbers closer than this would cover each other. */
  const APART = 26;

  let start = $state<number | null>(null);
  let all = $state(false);
  let older = $state(false);
  let pointed = $state<number | null>(null);
  let width = $state(0);

  /** The one that is shown: the latest, unless another one was chosen. */
  const shown = $derived(reviews.find((r) => r.start === start) ?? reviews[0]);
  const end = (match: Review) => match.end ?? now;

  const latest = $derived(reviews[0]?.start);
  $effect(() => {
    void latest;
    start = null;
  });

  function title(match: Review): string {
    const what = match.whole_session ? t('جلسة اللعب', 'session') : t('المباراة', 'match');
    if (match.end === null) return t(`${what} الحالية`, `Current ${what}`);
    if (match === reviews[0])
      return match.whole_session
        ? t('آخر جلسة لعب', 'Latest session')
        : t('آخر مباراة', 'Latest match');
    return match.whole_session
      ? t('جلسة لعب سابقة', 'Earlier session')
      : t('مباراة سابقة', 'Earlier match');
  }
  function when(match: Review): string {
    const name = day(match.start, now, true);
    const times = `${hour(match.start)} – ${match.end === null ? t('الآن', 'now') : hour(match.end)}`;
    return name === t('اليوم', 'Today') ? times : t(`${name}، ${times}`, `${name}, ${times}`);
  }

  const look = (lag: Lag) =>
    lag.level === null ? 'unknown' : lag.level === 'low' ? 'doubt' : 'bad';

  /** Where the numbers stand. Those that are too close to each other move aside. */
  const spots = $derived.by(() => {
    if (!shown || !width) return [];
    const long = Math.max(end(shown) - shown.start, 1);
    const true_x = shown.lags.map((lag) => (width * (end(shown) - lag.at)) / long);
    const places = [...true_x];
    const half = APART / 2;
    // Counted from the end that the latest are at. Older ones are away, so everybody makes room for the one before.
    for (let i = 0; i < places.length; i++) {
      const most = i === 0 ? width - half : places[i - 1]! - APART;
      places[i] = Math.min(places[i]!, most);
    }
    for (let i = places.length - 1; i >= 0; i--) {
      const least = i === places.length - 1 ? half : places[i + 1]! + APART;
      places[i] = Math.max(places[i]!, least);
    }
    const across = (x: number) => (rightToLeft ? x : width - x);
    return places.map((x, i) => ({ x: across(x), true_x: across(true_x[i]!) }));
  });
  const crowded = $derived(shown !== undefined && shown.lags.length * APART > width);
</script>

<section aria-labelledby="match" bind:this={section}>
  {#if shown}
    <header>
      <h2 id="match">{title(shown)}</h2>
      <span class="when">{when(shown)}</span>
      <span class="when">{duration(end(shown) - shown.start)}</span>
      {#if reviews.length > 1}
        <button type="button" class="plain" aria-expanded={older} onclick={() => (older = !older)}>
          <svg
            class={{ open: older }}
            width="12"
            height="12"
            viewBox="0 0 12 12"
            aria-hidden="true"
          >
            <path d="m2 4 4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.75" />
          </svg>
          {shown.whole_session ? t('كل الجلسات', 'All sessions') : t('كل المباريات', 'All matches')} ({reviews.length})
        </button>
      {/if}
    </header>

    {#if older}
      <ul class="older" transition:slide={{ duration: prefersReducedMotion.current ? 0 : 160 }}>
        {#each reviews as match (match.start)}
          <li>
            <button
              type="button"
              aria-pressed={match === shown}
              onclick={() => ((start = match.start), (all = false))}
            >
              <Mark tone={match.tone} size={16} />
              <span class="said">{match.conclusion}</span>
              <span class="when">{when(match)}</span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}

    <div class="conclusion">
      <Mark tone={shown.tone} size={28} />
      <div>
        <p class="big">{shown.conclusion}</p>
        {#if shown.level}<Confidence level={shown.level} />{/if}
        {#each shown.details as line}<p>{line}</p>{/each}
      </div>
    </div>
    {#if shown.advice}<Advice advice={shown.advice} />{/if}

    {#if shown.lags.length}
      <div class="strip" bind:clientWidth={width}>
        {#if !crowded}
          <svg {width} height="52" aria-hidden="true">
            <rect class="track" x="0" y="40" {width} height="8" rx="4" />
            {#each spots as spot, i (i)}
              {const kind = $derived(look(shown.lags[i]!))}
              <path class={['stem', kind]} d="M{spot.x} 24L{spot.true_x} 38" />
              <rect
                class={['tick', kind]}
                x={spot.true_x - 2}
                y="38"
                width="4"
                height="12"
                rx="2"
              />
            {/each}
          </svg>
          {#each spots as spot, i (i)}
            <button
              type="button"
              class={['number', look(shown.lags[i]!), { pointed: pointed === i }]}
              style:left="{spot.x}px"
              tabindex="-1"
              title={shown.lags[i]!.text}
              onmouseenter={() => (pointed = i)}
              onmouseleave={() => (pointed = null)}
              onclick={() => onopen(shown.lags[i]!.at, shown)}
            >
              {i + 1}
            </button>
          {/each}
        {/if}
      </div>
      {#if !crowded}
        <div class="ends" aria-hidden="true">
          <span>{hour(shown.start)}</span>
          <span>{shown.end === null ? t('الآن', 'Now') : hour(shown.end)}</span>
        </div>
      {/if}

      <ol>
        {#each all ? shown.lags : shown.lags.slice(0, FEW) as lag, i (lag.at)}
          <li>
            <button
              type="button"
              class={{ pointed: pointed === i }}
              onmouseenter={() => (pointed = i)}
              onmouseleave={() => (pointed = null)}
              onclick={() => onopen(lag.at, shown)}
            >
              <span class={['number', look(lag)]}>{i + 1}</span>
              <span class="time">{clock(lag.at)}</span>
              <span class="text">{lag.text}</span>
              <span class="how">
                {#if lag.felt}
                  <svg width="14" height="14" viewBox="0 0 24 24" aria-hidden="true">
                    <path d="M5 21.5v-19M5 4h13.5l-3 4.5 3 4.5H5" />
                  </svg>
                  <span>{t('ضغطت المفتاح', 'You pressed the key')}</span>
                {:else}
                  <span>{t('من القياس فقط', 'Only measured')}</span>
                {/if}
              </span>
              <span class="sure">
                {#if lag.level}<Confidence level={lag.level} />{/if}
              </span>
            </button>
          </li>
        {/each}
      </ol>
      {#if shown.lags.length > FEW}
        <button type="button" class="plain more" onclick={() => (all = !all)}>
          {all
            ? t('عرض الأولى فقط', 'Show only the first')
            : t(`عرض الكل (${shown.lags.length})`, `Show all (${shown.lags.length})`)}
        </button>
      {/if}
    {/if}
  {:else}
    <h2 id="match">{t('تحليل المباراة', 'Match review')}</h2>
    <p class="empty">
      {t(
        'لم تلعب بعد منذ بدأ التسجيل. بعد أول لعب تظهر هنا كل لحظة تأخّر وسببها المرجّح، مع خلاصة واحدة.',
        'You have not played since recording began. After you play for the first time, every moment of lag and its likely reason shows up here, with one conclusion.',
      )}
    </p>
  {/if}
</section>

<style>
  section {
    scroll-margin-block-start: 1rem;
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.25rem 1.25rem;
  }
  .when {
    color: var(--muted);
    font-size: 0.875rem;
  }
  header button {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    height: 2rem;
    margin-inline-start: auto;
    padding-inline: 0.75rem;
    font-size: 0.875rem;
  }
  header svg {
    /* Closed, it points to where the text goes on. */
    rotate: 90deg;
    transition: rotate 160ms ease-out;
  }
  header svg:dir(ltr) {
    rotate: -90deg;
  }
  header svg.open {
    rotate: 0deg;
  }
  .older {
    margin: 0.5rem 0 0;
    padding: 0.35rem;
    border-radius: 12px;
    background: var(--raised);
    list-style: none;
  }
  .older button {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    width: 100%;
    height: auto;
    padding-block: 0.45rem;
    border-color: transparent;
    text-align: start;

    &[aria-pressed='true'] {
      background: #ffffff14;
    }
  }
  .older .said {
    flex: 1;
  }
  .conclusion {
    display: flex;
    gap: 0.9rem;
    margin-block: 0.9rem 0.4rem;

    & > :global(.mark) {
      margin-block-start: 0.35rem;
    }
    & :global(.confidence) {
      color: var(--muted);
      font-size: 0.875rem;
    }
  }
  p {
    margin: 0;
  }
  .big {
    font-size: 1.5rem;
    font-weight: 600;
    line-height: 1.5;
  }

  .strip {
    position: relative;
    margin-block-start: 1rem;
  }
  .strip svg {
    display: block;
    overflow: visible;
  }
  .track {
    fill: var(--line);
  }
  .stem {
    fill: none;
    stroke-width: 1.5;
  }
  .stem.bad {
    stroke: var(--bad);
  }
  .stem.doubt {
    stroke: var(--doubt);
  }
  .stem.unknown {
    stroke: var(--muted);
  }
  .tick {
    stroke: var(--ground);
    stroke-width: 1;
  }
  .tick.bad {
    fill: var(--bad);
  }
  .tick.doubt {
    fill: var(--doubt);
  }
  .tick.unknown {
    fill: var(--muted);
  }
  .number {
    display: inline-grid;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 1.5px solid;
    border-radius: 50%;
    font-size: 0.8125rem;
    font-weight: 600;
    line-height: 1;
  }
  .number.bad {
    border-color: var(--bad);
    color: var(--ink);
    background: var(--bad);
  }
  .number.doubt {
    border-color: var(--doubt);
    color: var(--doubt);
    background: var(--ground);
  }
  .number.unknown {
    border-color: var(--muted);
    border-style: dashed;
    color: var(--muted);
    background: var(--ground);
  }
  .strip .number {
    position: absolute;
    top: 1px;
    translate: -50% 0;
    transition: scale 120ms ease-out;
  }
  .strip .number.pointed {
    scale: 1.2;
  }
  .ends {
    display: flex;
    justify-content: space-between;
    margin-block-end: 0.25rem;
    color: var(--muted);
    font-size: 0.75rem;
  }

  ol {
    margin: 0.35rem 0 0;
    padding: 0;
    list-style: none;
  }
  li + li {
    border-block-start: 1px solid var(--line);
  }
  .older li {
    border: 0;
  }
  ol button {
    display: grid;
    grid-template-columns: auto 6.5rem minmax(0, 1fr) auto max-content;
    align-items: baseline;
    gap: 0.9rem;
    width: 100%;
    height: auto;
    padding: 0.55rem 0.5rem;
    border: 0;
    text-align: start;
  }
  ol button.pointed {
    background: #ffffff14;
  }
  .time {
    color: var(--muted);
  }
  .text {
    font-size: 1rem;
  }
  .how,
  .sure {
    color: var(--muted);
    font-size: 0.8125rem;
    white-space: nowrap;
  }
  .how svg {
    margin-inline-end: 0.4rem;
    vertical-align: -2px;
  }
  .how path {
    fill: none;
    stroke: currentColor;
    stroke-width: 2.25;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  /* Room for the words that say what was wrong. */
  @media (width < 50rem) {
    ol button {
      grid-template-columns: auto 6.25rem minmax(0, 1fr) 1rem 6rem;
      gap: 0.7rem;
    }
    .how span {
      position: absolute;
      clip-path: inset(50%);
    }
  }
  .more {
    margin-block-start: 0.35rem;
    margin-inline-start: -0.9rem;
  }
  .empty {
    max-width: 38rem;
    margin: 0.35rem 0 0;
    color: var(--muted);
  }
</style>
