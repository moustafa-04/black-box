<script lang="ts">
  import { slide } from 'svelte/transition';
  import { prefersReducedMotion } from 'svelte/motion';
  import Mark from './Mark.svelte';
  import type { Station, Status, Tone } from './api';
  import { mbps, ms, percent } from './format';

  let { status }: { status: Status } = $props();

  const mediums = { unknown: 'غير معروف', ethernet: 'كبل', wifi: 'واي فاي', tunnel: 'VPN' };
  let open = $state(false);

  /** One lost packet means nothing. */
  const loses = (s: Station) => s.figures.lost >= 3;

  function answer(s: Station): [Tone, string] {
    if (s.silent) return ['waiting', 'يتجاهل البنق'];
    if (s.down) return ['bad', 'لا يرد'];
    if (s.figures.last_us == null) return ['waiting', 'ننتظر الرد'];
    if (loses(s)) return ['doubt', 'ضاعت بعض ردوده'];
    return ['good', 'يرد'];
  }

  const dns = $derived.by((): [Tone, string] => {
    // The last lookup is older than the outage, so its result says nothing about now.
    if (status.link.state !== 'up' || status.finding?.kind === 'outage') {
      return ['waiting', 'لا يوجد اتصال'];
    }
    switch (status.dns.state) {
      case 'works':
        return ['good', 'يعمل'];
      case 'fails':
        return ['bad', 'لا يرد'];
      default:
        return ['waiting', 'لم يُفحص بعد'];
    }
  });
</script>

<section aria-labelledby="numbers">
  <button
    type="button"
    class="plain"
    id="numbers"
    aria-expanded={open}
    onclick={() => (open = !open)}
  >
    <svg class={{ open }} width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
      <path d="m2 4 4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.75" />
    </svg>
    القياسات بالأرقام
  </button>
  {#if open}
    <div transition:slide={{ duration: prefersReducedMotion.current ? 0 : 160 }}>
      <table>
        <thead>
          <tr>
            <th scope="col">الجهاز</th>
            <th scope="col">الحالة</th>
            <th scope="col" class="n">الآن</th>
            <th scope="col" class="n">المعتاد</th>
            <th scope="col" class="n">التذبذب</th>
            <th scope="col" class="n">الفقد</th>
          </tr>
        </thead>
        <tbody>
          {#each status.stations as s (s.id)}
            {const [tone, text] = $derived(answer(s))}
            <tr>
              <th scope="row">
                <span class="who">
                  <bdi class="name">{s.stand_in ? 'قرب السيرفر' : s.name}</bdi>
                  <bdi class="address">{s.address}</bdi>
                </span>
              </th>
              <td><span class="state"><Mark {tone} size={16} />{text}</span></td>
              <td class="n">{s.down ? '–' : ms(s.figures.last_us)}</td>
              <td class="n quiet">{ms(s.baseline_us)}</td>
              <td class="n quiet">{ms(s.figures.jitter_us)}</td>
              <td class={['n', { lossy: loses(s) && !s.silent }]}>
                {percent(s.figures.lost, s.figures.sent)}
              </td>
            </tr>
          {/each}
          <tr>
            <th scope="row">
              <span class="who">
                <span class="name">أسماء المواقع</span>
                <bdi class="address">DNS</bdi>
              </span>
            </th>
            <td><span class="state"><Mark tone={dns[0]} size={16} />{dns[1]}</span></td>
            <td class="n">
              {status.dns.state === 'works' && dns[0] === 'good' ? ms(status.dns.rtt_us) : '–'}
            </td>
            <td class="n quiet">–</td>
            <td class="n quiet">–</td>
            <td class="n quiet">–</td>
          </tr>
        </tbody>
      </table>
      {#if status.server}
        <table class="more">
          <thead>
            <tr>
              <th scope="col">حزم اللعبة في الثانية</th>
              <th scope="col">السيرفر</th>
              <th scope="col" class="n">تصلك</th>
              <th scope="col" class="n">ترسلها</th>
              <th scope="col" class="n">أطول توقف</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <th scope="row"><span class="name">مع السيرفر الآن</span></th>
              <td><bdi class="address">{status.server.address}</bdi></td>
              <td class="n">{status.server.received}</td>
              <td class="n">{status.server.sent}</td>
              <td class={['n', { lossy: status.server.longest_gap_ms >= 200 }]}>
                {status.server.longest_gap_ms}
              </td>
            </tr>
          </tbody>
        </table>
      {/if}
      {#if status.load}
        <table class="more">
          <thead>
            <tr>
              <th scope="col">جهازك</th>
              <th scope="col">أكثر برنامج يستخدم النت</th>
              <th scope="col" class="n">تحميل</th>
              <th scope="col" class="n">رفع</th>
              <th scope="col" class="n">المعالج</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <th scope="row"><span class="name">استهلاكه الآن</span></th>
              <td>
                {#if status.load.heaviest}
                  <span class="who">
                    <bdi class="program">{status.load.heaviest.program}</bdi>
                    {#if !status.load.exact}<small>تقدير</small>{/if}
                  </span>
                {:else}
                  <span class="quiet">لا استهلاك يُذكر</span>
                {/if}
              </td>
              <td class="n">{mbps(status.load.down_kbps)}</td>
              <td class="n">{mbps(status.load.up_kbps)}</td>
              <td class="n">{status.load.cpu_pct.toFixed(0)}%</td>
            </tr>
          </tbody>
        </table>
      {/if}
      <p class="hint">
        الأزمنة بالملي ثانية (ms)، والفقد {status.server ? 'وأطول توقف ' : ''}خلال آخر دقيقة.
        {#if status.load}
          التحميل والرفع بوحدة <bdi>Mbps</bdi>، ولجهازك وحده: استهلاك الأجهزة الأخرى في البيت لا
          يظهر هنا.
        {/if}
        {#if status.link.state === 'up'}
          اتصال جهازك: {mediums[status.link.medium]}{#if status.link.speed_mbps}{' '}بسرعة
            <bdi dir="ltr">{status.link.speed_mbps} Mbps</bdi>{/if}.
        {/if}
      </p>
    </div>
  {/if}
</section>

<style>
  button {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    margin-inline-start: -0.9rem;
  }
  svg {
    transition: rotate 160ms ease-out;
    rotate: 90deg;
  }
  .open {
    rotate: 0deg;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    /* Columns stay where they are, whatever the values turn into. */
    table-layout: fixed;
  }
  thead th:first-child {
    width: 34%;
  }
  thead th:nth-child(2) {
    width: 22%;
  }
  thead th {
    color: var(--muted);
    font-size: 0.8125rem;
    font-weight: 400;
  }
  th,
  td {
    padding: 0.7rem 0.5rem;
    border-block-end: 1px solid var(--line);
    text-align: start;
    white-space: nowrap;
  }
  th:first-child {
    padding-inline-start: 0;
  }
  .n {
    text-align: end;
    direction: ltr;
  }
  .n:last-child {
    padding-inline-start: 0;
  }
  tbody th {
    font-weight: 400;
  }
  .who {
    display: flex;
    align-items: baseline;
    gap: 0.6rem;
  }
  .name {
    font-weight: 600;
  }
  /* These can be of any length, and must not run into the next column. */
  .who .name,
  .program {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .address,
  small {
    flex: none;
    color: var(--muted);
    font-size: 0.8125rem;
  }
  .state {
    display: inline-flex;
    align-items: center;
    gap: 0.45rem;
  }
  .quiet {
    color: var(--muted);
  }
  .more {
    margin-block-start: 1rem;

    & thead th:first-child {
      width: 24%;
    }
    & thead th:nth-child(2) {
      width: 37%;
    }
  }
  .lossy {
    color: var(--bad);
    font-weight: 600;
  }
  .hint {
    margin-block: 0.6rem 0;
    color: var(--muted);
    font-size: 0.8125rem;
  }
</style>
