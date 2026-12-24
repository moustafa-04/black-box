<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { api, type EventRow, type Status } from './lib/api';
  import Events from './lib/Events.svelte';
  import { clock, duration } from './lib/format';
  import Mark from './lib/Mark.svelte';
  import RouteSetup from './lib/RouteSetup.svelte';
  import Targets from './lib/Targets.svelte';

  let status = $state<Status | null>(null);
  let rows = $state<EventRow[]>([]);
  let missed = $state(0);
  let editing = $state(false);
  let copied = $state<'' | 'copied' | 'failed'>('');

  const levels = { low: 'غير مؤكد', medium: 'ثقة متوسطة', high: 'ثقة عالية' };
  const mediums = { unknown: 'غير معروف', ethernet: 'كبل', wifi: 'واي فاي', tunnel: 'VPN' };

  /** Changes only when another route is found, not with every new measurement. */
  const routeKey = $derived(status?.route?.hops.map((h) => h.address).join());

  async function refresh() {
    try {
      const next = await api.status();
      missed = next ? 0 : missed + 1;
      if (!next) return;
      const changed = next.headline.title !== status?.headline.title;
      status = next;
      // Otherwise the list would contradict the headline until its next turn.
      if (changed) await refreshEvents();
    } catch {
      missed += 1;
    }
  }

  async function refreshEvents() {
    rows = await api.events().catch(() => rows);
  }

  async function editRoute() {
    if (!status?.route) await api.trace();
    editing = true;
  }

  async function copyReport() {
    try {
      await navigator.clipboard.writeText(await api.debugReport());
      copied = 'copied';
    } catch {
      copied = 'failed';
    }
    setTimeout(() => (copied = ''), 3000);
  }

  onMount(() => {
    refresh().then(tick).finally(api.ready);

    const unlessHidden = (work: () => void) => () => document.hidden || work();
    const fast = setInterval(unlessHidden(refresh), 1000);
    const slow = setInterval(unlessHidden(refreshEvents), 5000);
    const back = unlessHidden(() => {
      refresh();
      refreshEvents();
    });
    document.addEventListener('visibilitychange', back);
    return () => {
      clearInterval(fast);
      clearInterval(slow);
      document.removeEventListener('visibilitychange', back);
    };
  });
</script>

<main>
  <header>
    <p class="question">كيف النت الآن؟</p>
    <div class="tools">
      <label class="switch">
        <input
          type="checkbox"
          role="switch"
          checked={status?.mode === 'match'}
          onchange={(e) => api.setMatchMode(e.currentTarget.checked)}
        />
        وضع المباراة (قياس أسرع)
      </label>
      <button type="button" onclick={copyReport}>
        {copied === 'copied' ? 'نُسخت' : copied === 'failed' ? 'تعذّر النسخ' : 'نسخ معلومات الفحص'}
      </button>
    </div>
  </header>

  {#if status}
    <section class="verdict" aria-live="polite">
      <h1><Mark tone={status.headline.tone} size={44} />{status.headline.title}</h1>
      {#if status.finding}
        <p class="meta">
          {levels[status.finding.level]} · منذ {clock(status.finding.since)} ({duration(
            status.at - status.finding.since,
          )})
        </p>
      {/if}
      {#each status.headline.details as line (line)}<p>{line}</p>{/each}
      {#if missed > 3}<p class="warn">توقّف القياس عن الرد. أغلق البرنامج وافتحه من جديد.</p>{/if}
      {#if status.storage_error}
        <p class="warn">التخزين لا يعمل، والقياسات لن تُحفظ: <bdi>{status.storage_error}</bdi></p>
      {/if}
    </section>

    {#if status.route && (editing || !status.route_confirmed)}
      {#key routeKey}
        <RouteSetup
          hops={status.route.hops}
          stations={status.stations}
          confirmed={status.route_confirmed}
          tracing={status.tracing}
          onclose={() => (editing = false)}
        />
      {/key}
    {:else if status.tracing}
      <p class="note">جاري فحص المسار…</p>
    {/if}

    <section>
      <div class="title">
        <h2>القياسات</h2>
        {#if status.link.state === 'up'}
          <span class="note">
            اتصال جهازك: {mediums[status.link.medium]}
            {#if status.link.speed_mbps}<bdi dir="ltr">{status.link.speed_mbps} Mbps</bdi>{/if}
          </span>
        {/if}
        {#if status.route_confirmed && !editing}
          <button type="button" class="plain" onclick={editRoute}>تعديل المسار</button>
        {/if}
      </div>
      <Targets {status} />
    </section>

    <section>
      <div class="title"><h2>الأحداث</h2></div>
      <Events {rows} now={status.at} />
    </section>

    <footer>
      هذه شاشة أرقام مؤقتة لتجربة القياس. في هذه المرحلة يتوقف القياس عند إغلاق النافذة، فصغّرها إذا
      أردت أن يستمر.
    </footer>
  {:else}
    <section class="verdict">
      <h1><Mark tone="waiting" size={44} />{missed > 3 ? 'القياس لا يرد' : 'جاري التشغيل'}</h1>
    </section>
  {/if}
</main>

<style>
  main {
    display: grid;
    gap: 2.25rem;
    max-width: 60rem;
    margin-inline: auto;
    padding: 1.75rem 2.5rem 2.5rem;
  }
  header,
  .title {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem 1.25rem;
  }
  .question {
    margin: 0;
    color: var(--muted);
    font-size: 1.0625rem;
  }
  .tools {
    display: flex;
    align-items: center;
    gap: 1.25rem;
    margin-inline-start: auto;
  }
  .switch {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
    color: var(--muted);
    font-size: 0.875rem;
  }
  .verdict {
    margin-block-start: -1rem;
  }
  h1 {
    display: flex;
    align-items: center;
    gap: 1rem;
    margin: 0 0 0.75rem;
    font-size: clamp(1.9rem, 4.4vw, 2.9rem);
    font-weight: 700;
    line-height: 1.35;
    text-wrap: balance;
  }
  .verdict p {
    margin: 0.2rem 0;
    font-size: 1.0625rem;
  }
  .verdict .meta,
  .note {
    color: var(--muted);
  }
  .verdict .warn {
    color: var(--doubt);
  }
  .title {
    margin-block-end: 0.5rem;
  }
  .title .plain {
    margin-inline-start: auto;
  }
  .note {
    font-size: 0.875rem;
  }
  footer {
    color: var(--muted);
    font-size: 0.875rem;
  }
</style>
