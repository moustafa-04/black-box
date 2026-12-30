<script lang="ts">
  import { t } from './language';
  import { api, type Advice, type Page } from './api';

  /** What to do about a fault, step by step. */
  let { advice }: { advice: Advice } = $props();

  const pages: Record<Page, string> = {
    network: t('إعدادات الشبكة', 'Network settings'),
    wifi: t('إعدادات الواي فاي', 'Wi-Fi settings'),
    tasks: t('مدير المهام', 'Task Manager'),
  };
</script>

<section class="advice" aria-label={advice.title}>
  <h3>{advice.title}</h3>
  <ol>
    {#each advice.steps as step, i (i)}
      <li>
        <span class="number" aria-hidden="true">{i + 1}</span>
        <div>
          <p class="do">{step.text}</p>
          <p class="why">{step.why}</p>
        </div>
        {#if step.opens}
          {const page = $derived(step.opens)}
          <button type="button" onclick={() => api.openPage(page)}>{pages[page]}</button>
        {/if}
      </li>
    {/each}
  </ol>
</section>

<style>
  .advice {
    margin-block: 1.25rem;
    padding: 1rem 1.25rem;
    border: 1px solid var(--edge);
    border-radius: 14px;
    color: var(--text);
    background: var(--raised);
  }
  h3 {
    margin: 0 0 0.6rem;
    font-size: 1.0625rem;
    font-weight: 700;
  }
  ol {
    display: grid;
    gap: 0.7rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    grid-template-columns: auto 1fr auto;
    align-items: start;
    gap: 0.8rem;
  }
  .number {
    display: grid;
    place-items: center;
    width: 1.6rem;
    height: 1.6rem;
    border: 1.5px solid var(--muted);
    border-radius: 50%;
    font-size: 0.875rem;
    font-weight: 700;
    line-height: 1;
  }
  p {
    margin: 0;
    text-wrap: pretty;
  }
  .do {
    font-weight: 600;
  }
  .why {
    color: var(--muted);
    font-size: 0.9375rem;
  }
  button {
    align-self: center;
    white-space: nowrap;
  }
</style>
