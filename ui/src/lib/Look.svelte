<script lang="ts">
  import { rightToLeft, t } from './language';
  import Advice from './Advice.svelte';
  import Confidence from './Confidence.svelte';
  import Mark from './Mark.svelte';
  import type { Look } from './api';
  import { clock, day, duration } from './format';

  /** Everything that is known about one moment. */
  let { look, now, onselect }: { look: Look; now: number; onselect: (at: number | null) => void } =
    $props();

  const HEIGHT = 18;
  let width = $state(0);

  /** Time goes on in the same direction as in the chart. */
  const x = (at: number) =>
    (width * (rightToLeft ? look.to - at : at - look.from)) / (look.to - look.from);
  const strokes = (times: { at: number }[], tall: number) =>
    times.map(({ at }) => `M${x(at).toFixed(1)} ${HEIGHT}v-${tall}`).join('');

  const when = $derived.by(() => {
    const name = day(look.at, now);
    return name === t('اليوم', 'Today')
      ? clock(look.at)
      : t(`${clock(look.at)}، ${name}`, `${name}, ${clock(look.at)}`);
  });
  const lasted = $derived.by(() => {
    const { period } = look;
    if (!period || period.end === null) return period ? t('ما زال مستمرًا', 'Still going on') : null;
    return period.end > period.start
      ? t(
          `استمر ${duration(period.end - period.start, true)}`,
          `Lasted ${duration(period.end - period.start, true)}`,
        )
      : null;
  });
  const anything = $derived(look.devices.some((d) => d.pings.length > 0));
  const longest = $derived(Math.max(0, ...look.waits.map((w) => w.ms)));
</script>

<div class="look">
  <header>
    <Mark tone={look.tone} size={26} />
    <div class="title">
      <h3>{look.title}</h3>
      {#if look.level}<Confidence level={look.level} />{/if}
    </div>
    <span class="steps">
      <button
        type="button"
        disabled={look.previous === null}
        onclick={() => onselect(look.previous)}
      >
        {t('المشكلة السابقة', 'Previous problem')}
      </button>
      <button type="button" disabled={look.next === null} onclick={() => onselect(look.next)}>
        {t('التالية', 'Next')}
      </button>
      <button type="button" class="plain" onclick={() => onselect(null)}>
        {t('إغلاق', 'Close')}
      </button>
    </span>
  </header>
  <p class="when">
    <span>{when}</span>
    {#if lasted}<span>{lasted}</span>{/if}
  </p>
  {#each look.details as line}<p>{line}</p>{/each}
  {#if look.pc}<p>{look.pc}</p>{/if}
  {#if look.advice}<Advice advice={look.advice} />{/if}

  {#if look.devices.length}
    <table>
      <thead>
        <tr>
          <th scope="col">{t('30 ثانية قبلها وبعدها', '30 seconds before and after')}</th>
          <th scope="col" class="strip">
            {#if anything}
              <span class="key"><i class="fine"></i>{t('وصل', 'arrived')}</span>
              <span class="key"><i class="late"></i>{t('تأخر', 'late')}</span>
              <span class="key"><i class="lost"></i>{t('ضاع', 'lost')}</span>
            {/if}
          </th>
          <th scope="col" class="n">{t('الاستجابة', 'Usual')}</th>
          <th scope="col" class="n">{t('الأطول', 'Longest')}</th>
          <th scope="col" class="n">{t('ضاع', 'Lost')}</th>
        </tr>
      </thead>
      <tbody>
        {#each look.devices as device (device.role + device.name)}
          <tr>
            <th scope="row"><bdi>{device.name}</bdi></th>
            <td class="strip">
              <div bind:clientWidth={width}>
                {#if device.pings.length}
                  <svg {width} height={HEIGHT + 1} aria-hidden="true">
                    <line class="middle" x1={x(look.at)} x2={x(look.at)} y1="0" y2={HEIGHT} />
                    <path
                      class="fine"
                      d={strokes(
                        device.pings.filter((p) => p.ms !== null && !p.late),
                        6,
                      )}
                    />
                    <path
                      class="late"
                      d={strokes(
                        device.pings.filter((p) => p.late),
                        12,
                      )}
                    />
                    <path
                      class="lost"
                      d={strokes(
                        device.pings.filter((p) => p.ms === null),
                        18,
                      )}
                    />
                  </svg>
                {:else}
                  <span class="quiet">
                    {t('ملخص الدقيقة فقط', 'Only the summary of the minute')}
                  </span>
                {/if}
              </div>
            </td>
            <td class="n">{device.median_ms === null ? '–' : `${device.median_ms.toFixed(1)}`}</td>
            <td class="n">{device.worst_ms === null ? '–' : `${device.worst_ms.toFixed(1)}`}</td>
            <td class={['n', { lossy: device.lost >= 3 }]}>{device.lost} / {device.sent}</td>
          </tr>
        {/each}
        {#if look.waits.length}
          <tr>
            <th scope="row">{t('حزم اللعبة', 'Game packets')}</th>
            <td class="strip">
              <svg {width} height={HEIGHT + 1} aria-hidden="true">
                <line class="middle" x1={x(look.at)} x2={x(look.at)} y1="0" y2={HEIGHT} />
                <path
                  class="fine"
                  d={strokes(
                    look.waits.filter((w) => w.ms < 200),
                    6,
                  )}
                />
                <path
                  class="lost"
                  d={strokes(
                    look.waits.filter((w) => w.ms >= 200),
                    18,
                  )}
                />
              </svg>
            </td>
            <td class="n">–</td>
            <td class={['n', { lossy: longest >= 200 }]}>{longest}</td>
            <td class="n">–</td>
          </tr>
        {/if}
      </tbody>
    </table>
    <p class="hint">
      {t(
        'كل خط طلب واحد، والأزمنة بالملي ثانية (ms).',
        'Each line is one ping, and times are in milliseconds (ms).',
      )}
      {#if look.waits.length}{t(
          'لحزم اللعبة: أطول توقف في كل ثانية.',
          'For game packets: the longest wait in each second.',
        )}{/if}
    </p>
  {/if}
</div>

<style>
  .look {
    margin-block-start: 1rem;
    padding: 1.1rem 1.25rem 1rem;
    border-radius: 12px;
    background: var(--raised);
  }
  header {
    display: flex;
    align-items: flex-start;
    gap: 0.75rem;

    & > :global(.mark) {
      margin-block-start: 0.15rem;
    }
  }
  .title {
    display: flex;
    flex: 1;
    flex-wrap: wrap;
    align-items: center;
    gap: 0 0.75rem;
  }
  h3 {
    margin: 0;
    font-size: 1.125rem;
    font-weight: 600;
  }
  header :global(.confidence) {
    color: var(--muted);
    font-size: 0.875rem;
  }
  .steps {
    display: flex;
    gap: 0.5rem;
  }
  .steps button {
    height: 2rem;
    padding-inline: 0.75rem;
    font-size: 0.875rem;
  }
  p {
    margin: 0.2rem 0 0;
  }
  .when {
    display: flex;
    gap: 1.5rem;
    color: var(--muted);
  }
  table {
    width: 100%;
    margin-block-start: 0.9rem;
    border-collapse: collapse;
    table-layout: fixed;
  }
  th,
  td {
    padding: 0.4rem 0.5rem;
    border-block-end: 1px solid var(--line);
    font-weight: 400;
    text-align: start;
    white-space: nowrap;
  }
  tbody tr:last-child > * {
    border-block-end: 0;
  }
  th:first-child {
    width: 9.5rem;
    padding-inline-start: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  thead th {
    color: var(--muted);
    font-size: 0.8125rem;
  }
  .n {
    width: 5.25rem;
    direction: ltr;
    text-align: end;
  }
  .strip svg {
    display: block;
    overflow: visible;
  }
  .key {
    display: inline-flex;
    align-items: flex-end;
    gap: 0.35rem;
    margin-inline-end: 1.1rem;
    line-height: 1;
  }
  i {
    width: 2px;
    border-radius: 1px;
    background: var(--muted);
  }
  i.fine {
    height: 6px;
  }
  i.late {
    height: 12px;
    background: var(--doubt);
  }
  i.lost {
    height: 18px;
    background: var(--bad);
  }
  path {
    fill: none;
    stroke-width: 1.5;
  }
  path.fine {
    stroke: var(--muted);
    opacity: 0.75;
  }
  path.late {
    stroke: var(--doubt);
    stroke-width: 2;
  }
  path.lost {
    stroke: var(--bad);
    stroke-width: 2;
  }
  .middle {
    stroke: var(--text);
    opacity: 0.45;
  }
  .lossy {
    color: var(--bad);
    font-weight: 600;
  }
  .quiet {
    color: var(--muted);
    font-size: 0.8125rem;
  }
  .hint {
    margin-block-start: 0.35rem;
    color: var(--muted);
    font-size: 0.8125rem;
  }
</style>
