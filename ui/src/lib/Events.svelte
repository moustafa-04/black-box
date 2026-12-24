<script lang="ts">
  import Mark from './Mark.svelte';
  import type { EventRow } from './api';
  import { clock, day, duration } from './format';

  let { rows, now }: { rows: EventRow[]; now: number } = $props();

  const levels = { low: 'غير مؤكد', medium: 'ثقة متوسطة', high: 'ثقة عالية' };

  const days = $derived.by(() => {
    const groups: { name: string; rows: EventRow[] }[] = [];
    for (const row of rows) {
      const name = day(row.start, now);
      const last = groups.at(-1);
      if (last?.name === name) last.rows.push(row);
      else groups.push({ name, rows: [row] });
    }
    return groups;
  });
</script>

{#if rows.length === 0}
  <p class="empty">لم يُسجَّل شيء حتى الآن.</p>
{:else}
  {#each days as group (group.name)}
    <h3>{group.name}</h3>
    <ul>
      {#each group.rows as row (`${row.start}-${row.level}`)}
        <li>
          <span class="time">{clock(row.start)}</span>
          <Mark
            tone={row.level === null ? 'waiting' : row.level === 'low' ? 'doubt' : 'bad'}
            size={18}
          />
          <span class="text">
            {row.text}
            <span class="more">
              {row.end === null ? `مستمر منذ ${duration(now - row.start)}` : duration(row.end - row.start)}
              {#if row.level && row.level !== 'low'}· {levels[row.level]}{/if}
            </span>
          </span>
        </li>
      {/each}
    </ul>
  {/each}
{/if}

<style>
  h3 {
    margin: 1.25rem 0 0.25rem;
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
    grid-template-columns: 7rem auto 1fr;
    align-items: start;
    gap: 0.75rem;
    padding-block: 0.6rem;
    border-block-end: 1px solid var(--line);
  }
  .time {
    color: var(--muted);
  }
  li :global(.mark) {
    margin-block-start: 0.2rem;
  }
  .more {
    display: block;
    color: var(--muted);
    font-size: 0.875rem;
  }
  .empty {
    color: var(--muted);
  }
</style>
