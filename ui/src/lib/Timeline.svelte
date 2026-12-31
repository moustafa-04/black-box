<script lang="ts">
  import { rightToLeft, t } from './language';
  import { onMount, tick } from 'svelte';
  import { api, type Look as About, type Timeline } from './api';
  import Chart from './Chart.svelte';
  import { day, hour, inline } from './format';
  import Look from './Look.svelte';
  import { bringUp, reveal, type Element } from './scroll';
  import { View, type Range } from './view.svelte';

  let {
    now,
    revision,
    flagKey,
  }: {
    now: number;
    /** Changes when these are other records than before. */
    revision: unknown;
    /** The key that marks a moment. */
    flagKey: string;
  } = $props();

  const MINUTE = 60_000;
  const HOUR = 60 * MINUTE;
  const PRESETS = [
    { length: 24 * HOUR, name: t('24 ساعة', '24 hours') },
    { length: 6 * HOUR, name: t('6 ساعات', '6 hours') },
    { length: HOUR, name: t('ساعة', 'Hour') },
    { length: 10 * MINUTE, name: t('10 دقائق', '10 minutes') },
  ];

  // svelte-ignore state_referenced_locally
  const view = new View({ from: now - 24 * HOUR, to: now }, 24 * HOUR);
  let section: Element = null;
  let ready = $state(false);
  let selected = $state<number | null>(null);
  let look = $state.raw<About | null>(null);
  let usual = $state<number | null>(null);

  $effect(() => {
    view.last = now;
  });

  onMount(async () => {
    // On the first day, 24 hours would be mostly empty.
    const day = await api.timeline(now - 24 * HOUR, now, 5 * MINUTE).catch(() => null);
    const begun = day?.voids.find((v) => v.kind === 'before')?.end;
    if (begun !== undefined) {
      const known = now - begun;
      const fits = PRESETS.toReversed().find((p) => p.length >= known) ?? PRESETS[0]!;
      view.first = begun;
      view.latest(fits.length, false);
    }
    ready = true;
  });

  async function read(at: number) {
    const found = await api.look(at).catch(() => null);
    if (selected === at && found) look = found;
  }

  async function select(at: number | null) {
    selected = at;
    if (at === null) {
      look = null;
      return;
    }
    if (!view.includes(at)) {
      const half = view.length / 2;
      view.show({ from: at - half, to: at + half });
    }
    await read(at);
  }

  /** A second click must still find the chart where the first one did. */
  const DOUBLE_CLICK_MS = 350;
  let revealing: ReturnType<typeof setTimeout>;

  async function pick(at: number | null) {
    clearTimeout(revealing);
    await select(at);
    if (look) revealing = setTimeout(() => reveal(section), DOUBLE_CLICK_MS);
  }

  /** What has just happened is not over yet. */
  const unfinished = $derived(look !== null && (look.to > now || look.period?.end === null));
  $effect(() => {
    void now;
    if (unfinished && selected !== null) read(selected);
  });

  /** Shows a moment from somewhere else on the page, within this time. */
  export async function open(at: number, within: Range) {
    view.show(within);
    await select(at);
    await tick();
    bringUp(section);
  }

  const range = $derived.by(() => {
    const name = (at: number) => {
      const that = day(at, now, true);
      return that === t('اليوم', 'Today')
        ? hour(at)
        : t(`${hour(at)} ${that}`, `${that.replace(/^Y/, 'y')} ${hour(at)}`);
    };
    return t(
      `من ${name(view.from)} إلى ${view.follows ? 'الآن' : name(view.to)}`,
      `From ${name(view.from)} to ${view.follows ? 'now' : name(view.to)}`,
    );
  });
  const middle = $derived(selected !== null && view.includes(selected) ? selected : undefined);
</script>

<section aria-labelledby="timeline" bind:this={section}>
  <header>
    <h2 id="timeline">{t('الخط الزمني', 'Timeline')}</h2>
    <span class="range">{range}</span>
    {#if !view.follows}
      <button type="button" class="plain" onclick={() => view.latest(view.length)}>
        {t('العودة إلى الآن', 'Back to now')}
      </button>
    {/if}
    <div class="presets" role="group" aria-label={t('المدة المعروضة', 'Time range')}>
      {#each PRESETS as preset (preset.length)}
        <button
          type="button"
          aria-pressed={Math.abs(view.length / preset.length - 1) < 0.02}
          onclick={() =>
            view.follows && middle === undefined
              ? view.latest(preset.length)
              : view.zoom(preset.length / view.length, middle)}
        >
          {preset.name}
        </button>
      {/each}
    </div>
    <div class="zoom">
      <button
        type="button"
        aria-label={t('تكبير', 'Zoom in')}
        title={t('تكبير', 'Zoom in')}
        disabled={!view.canShrink}
        onclick={() => view.zoom(0.5, middle)}
      >
        +
      </button>
      <button
        type="button"
        aria-label={t('تصغير', 'Zoom out')}
        title={t('تصغير', 'Zoom out')}
        disabled={!view.canGrow}
        onclick={() => view.zoom(2, middle)}
      >
        −
      </button>
    </div>
  </header>

  <div class="frame">
    {#if ready}
      <Chart
        {view}
        label={t('الخط الزمني', 'Timeline')}
        live
        {revision}
        {selected}
        onselect={pick}
        onload={(data: Timeline) => (usual = data.usual_ms)}
      />
    {/if}
  </div>
  <p class="legend">
    <span><i class="bad"></i>{t('عطل', 'Fault')}</span>
    <span><i class="doubt"></i>{t('مكانه غير مؤكد', 'Location uncertain')}</span>
    <span>
      <svg width="11" height="14" viewBox="0 0 11 16" aria-hidden="true">
        <path
          d={rightToLeft
            ? 'M1 0.5v15M1 1.5h9l-2 3.5 2 3.5h-9'
            : 'M10 0.5v15M10 1.5h-9l2 3.5 -2 3.5h9'}
        />
      </svg>
      {t('ضغطت', 'You pressed')} <bdi>{flagKey}</bdi>
    </span>
    {#if usual !== null}
      <span><i class="usual"></i>{t('الزمن المعتاد', 'Usual latency')} {inline(usual)}</span>
    {/if}
    <span class="how">
      {t(
        'انقر أي لحظة لتفاصيلها، واسحب للتنقل.',
        'Click any moment for details, and drag to move.',
      )}
    </span>
  </p>

  {#if look}<Look {look} {now} onselect={select} />{/if}
</section>

<style>
  section {
    scroll-margin-block-start: 1rem;
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem 1rem;
    margin-block-end: 0.75rem;
  }
  .range {
    color: var(--muted);
    font-size: 0.875rem;
  }
  header > button {
    height: 2rem;
    padding-inline: 0.75rem;
    font-size: 0.875rem;
  }
  .presets {
    display: flex;
    margin-inline-start: auto;
    border: 1px solid var(--edge);
    border-radius: 8px;
    overflow: hidden;
  }
  .presets button,
  .zoom button {
    height: 2rem;
    border: 0;
    border-radius: 0;
    color: var(--muted);
    font-size: 0.875rem;
  }
  .presets button + button {
    border-inline-start: 1px solid var(--edge);
  }
  .presets button[aria-pressed='true'] {
    color: var(--ground);
    background: var(--text);
    font-weight: 600;
  }
  .presets button:focus-visible {
    outline-offset: -3px;
  }
  .zoom {
    display: flex;
    gap: 0.35rem;
  }
  .zoom button {
    width: 2rem;
    padding: 0;
    border: 1px solid var(--edge);
    border-radius: 8px;
    font-size: 1.125rem;
    line-height: 1;
  }
  .frame {
    min-height: 21rem;
  }
  .legend {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.15rem 1.35rem;
    margin: 0.5rem 0 0;
    color: var(--muted);
    font-size: 0.8125rem;
  }
  .legend span {
    display: inline-flex;
    align-items: center;
    gap: 0.45rem;
  }
  .legend path {
    fill: none;
    stroke: var(--text);
    stroke-width: 1.75;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .how {
    margin-inline-start: auto;
  }
  i {
    width: 18px;
    height: 11px;
    border-radius: 3px;
  }
  i.bad {
    background: var(--bad);
  }
  i.doubt {
    border: 1.5px solid var(--doubt);
  }
  i.usual {
    height: 0;
    border-block-start: 1.5px dashed var(--muted);
    border-radius: 0;
  }
</style>
