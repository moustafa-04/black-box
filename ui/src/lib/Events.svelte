<script lang="ts">
  import { t } from './language';
  import { SvelteSet } from 'svelte/reactivity';
  import { slide } from 'svelte/transition';
  import { prefersReducedMotion } from 'svelte/motion';
  import Mark from './Mark.svelte';
  import type { EventRow } from './api';
  import { clock, day, duration } from './format';

  let {
    rows,
    now,
    onopen,
  }: {
    rows: EventRow[];
    now: number;
    /** Shows it in the timeline. */
    onopen: (row: EventRow) => void;
  } = $props();

  const FEW = 4;
  const levels = {
    low: t('غير مؤكد', 'Uncertain'),
    medium: t('ثقة متوسطة', 'Medium confidence'),
    high: t('ثقة عالية', 'High confidence'),
  };

  let all = $state(false);
  /** The events whose details are shown. */
  const open = new SvelteSet<string>();

  const id = (row: EventRow) => `${row.kind} ${row.start}`;

  function toggle(row: EventRow) {
    if (!open.delete(id(row))) open.add(id(row));
  }

  const days = $derived.by(() => {
    const groups: { name: string; rows: EventRow[] }[] = [];
    for (const row of all ? rows : rows.slice(0, FEW)) {
      const name = day(row.start, now);
      const last = groups.at(-1);
      if (last?.name === name) last.rows.push(row);
      else groups.push({ name, rows: [row] });
    }
    return groups;
  });
</script>

<section aria-labelledby="events">
  <h2 id="events">{t('آخر الأحداث', 'Latest events')}</h2>
  {#if rows.length === 0}
    <p class="empty">
      {t(
        'لم يُسجَّل شيء حتى الآن. كل عطل سيظهر هنا بوقته ومدته ومكانه، حتى لو حدث والنافذة مغلقة.',
        'Nothing recorded yet. Every fault will show up here with its time, duration and location, even if it happens while the window is closed.',
      )}
    </p>
  {:else}
    {#each days as group (group.name)}
      <h3>{group.name}</h3>
      <ul>
        {#each group.rows as row (row.start + row.text)}
          <li>
            {#if row.kind === 'lag'}
              <svg class="mark" width="18" height="18" viewBox="0 0 24 24" aria-hidden="true">
                <path
                  d="M5 21.5v-19M5 4h13.5l-3 4.5 3 4.5H5"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="2.25"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
            {:else}
              <Mark
                tone={row.level === null ? 'waiting' : row.level === 'low' ? 'doubt' : 'bad'}
                size={18}
              />
            {/if}
            <span class="text">
              {row.text}
              {#if row.level && row.level !== 'low'}<small>{levels[row.level]}</small>{/if}
            </span>
            <span class="length">
              {#if row.end === null}
                {t('مستمر منذ', 'Ongoing for')} {duration(now - row.start, true)}
              {:else if row.end > row.start}
                {duration(row.end - row.start)}
              {/if}
              {#if row.details.length}
                <button
                  type="button"
                  class="plain"
                  aria-expanded={open.has(id(row))}
                  onclick={() => toggle(row)}
                >
                  {t('التفاصيل', 'Details')}
                  <svg
                    class={{ open: open.has(id(row)) }}
                    width="12"
                    height="12"
                    viewBox="0 0 12 12"
                    aria-hidden="true"
                  >
                    <path d="m2 4 4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.75" />
                  </svg>
                </button>
              {/if}
            </span>
            <button
              type="button"
              class="time"
              title={t('عرض في الخط الزمني', 'Show in the timeline')}
              onclick={() => onopen(row)}
            >
              {clock(row.start)}
            </button>
            {#if row.details.length && open.has(id(row))}
              <div
                class="details"
                transition:slide={{ duration: prefersReducedMotion.current ? 0 : 160 }}
              >
                {#each row.details as line}<p>{line}</p>{/each}
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    {/each}
    {#if rows.length > FEW}
      <button type="button" class="plain" onclick={() => (all = !all)}>
        {all
          ? t('عرض الأخيرة فقط', 'Show only the latest')
          : t(`عرض الكل (${rows.length})`, `Show all (${rows.length})`)}
      </button>
    {/if}
  {/if}
</section>

<style>
  h3 {
    margin: 0.75rem 0 0;
    color: var(--muted);
    font-size: 0.8125rem;
    font-weight: 400;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto 6.5rem;
    align-items: baseline;
    gap: 0.75rem;
    padding-block: 0.6rem;
    border-block-end: 1px solid var(--line);
  }
  li :global(.mark) {
    align-self: start;
    margin-block-start: 0.3rem;
  }
  .details {
    grid-column: 2 / -1;
    margin-block-start: -0.35rem;
    color: var(--muted);
    font-size: 0.9375rem;
  }
  .details p {
    margin: 0.1rem 0;
  }
  li button {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    height: 1.6rem;
    margin: 0;
    padding-inline: 0.5rem;
    font-size: 0.8125rem;
  }
  li button svg {
    rotate: 90deg;
    transition: rotate 160ms ease-out;
  }
  li button svg:dir(ltr) {
    rotate: -90deg;
  }
  li button svg.open {
    rotate: 0deg;
  }
  small {
    margin-inline-start: 0.35rem;
    color: var(--muted);
    font-size: 0.8125rem;
    white-space: nowrap;
  }
  .length {
    text-align: end;
  }
  li .time {
    justify-content: flex-end;
    height: auto;
    padding: 0;
    border: 0;
    border-radius: 2px;
    color: var(--muted);
    font-size: 1rem;
    text-decoration: underline transparent;
    text-underline-offset: 0.3em;
    transition: text-decoration-color 120ms ease-out;

    &:hover:not(:disabled) {
      background: none;
      text-decoration-color: currentColor;
    }
  }
  .empty {
    max-width: 38rem;
    margin: 0.35rem 0 0;
    color: var(--muted);
  }
  section > button {
    margin-block-start: 0.5rem;
    margin-inline-start: -0.9rem;
  }
</style>
