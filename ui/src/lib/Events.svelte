<script lang="ts">
  import Mark from './Mark.svelte';
  import type { EventRow } from './api';
  import { clock, day, duration } from './format';

  let { rows, now }: { rows: EventRow[]; now: number } = $props();

  const FEW = 4;
  const levels = { low: 'غير مؤكد', medium: 'ثقة متوسطة', high: 'ثقة عالية' };

  let all = $state(false);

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
  <h2 id="events">آخر الأحداث</h2>
  {#if rows.length === 0}
    <p class="empty">
      لم يُسجَّل شيء حتى الآن. كل عطل سيظهر هنا بوقته ومدته ومكانه، حتى لو حدث والنافذة مغلقة.
    </p>
  {:else}
    {#each days as group (group.name)}
      <h3>{group.name}</h3>
      <ul>
        {#each group.rows as row (row.start + row.text)}
          <li>
            <Mark
              tone={row.level === null ? 'waiting' : row.level === 'low' ? 'doubt' : 'bad'}
              size={18}
            />
            <span class="text">
              {row.text}
              {#if row.level && row.level !== 'low'}<small>{levels[row.level]}</small>{/if}
            </span>
            <span class="length">
              {row.end === null
                ? `مستمر منذ ${duration(now - row.start, true)}`
                : duration(row.end - row.start)}
            </span>
            <span class="time">{clock(row.start)}</span>
          </li>
        {/each}
      </ul>
    {/each}
    {#if rows.length > FEW}
      <button type="button" class="plain" onclick={() => (all = !all)}>
        {all ? 'عرض الأخيرة فقط' : `عرض الكل (${rows.length})`}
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
  small {
    margin-inline-start: 0.35rem;
    color: var(--muted);
    font-size: 0.8125rem;
    white-space: nowrap;
  }
  .length {
    text-align: end;
  }
  .time {
    color: var(--muted);
    text-align: end;
  }
  .empty {
    max-width: 38rem;
    margin: 0.35rem 0 0;
    color: var(--muted);
  }
  button {
    margin-block-start: 0.5rem;
    margin-inline-start: -0.9rem;
  }
</style>
