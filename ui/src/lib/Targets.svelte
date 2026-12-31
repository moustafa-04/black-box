<script lang="ts">
  import { t } from './language';
  import { slide } from 'svelte/transition';
  import { prefersReducedMotion } from 'svelte/motion';
  import Mark from './Mark.svelte';
  import type { Station, Status, Tone } from './api';
  import { mbps, ms, percent } from './format';

  let { status }: { status: Status } = $props();

  const mediums = {
    unknown: t('غير معروف', 'unknown'),
    ethernet: t('كبل', 'cable'),
    wifi: t('واي فاي', 'Wi-Fi'),
    mobile: t('شريحة اتصال', 'SIM card'),
    dialed: t('اتصال مباشر بالمزوّد', 'direct dial-up'),
    tunnel: 'VPN',
  };
  let open = $state(false);

  /** One lost packet means nothing. */
  const loses = (s: Station) => s.figures.lost >= 3;

  function answer(s: Station): [Tone, string] {
    if (s.silent) return ['waiting', t('يتجاهل ping', 'Ignores pings')];
    if (s.down) return ['bad', t('لا يرد', 'Not responding')];
    if (s.figures.last_us == null) return ['waiting', t('ننتظر الرد', 'Waiting for a reply')];
    if (loses(s)) return ['doubt', t('ضاعت بعض ردوده', 'Some replies were lost')];
    return ['good', t('يرد', 'Answers')];
  }

  const dns = $derived.by((): [Tone, string] => {
    // The last lookup is older than the outage, so its result says nothing about now.
    if (status.link.state !== 'up' || status.finding?.kind === 'outage') {
      return ['waiting', t('لا يوجد اتصال', 'Not connected')];
    }
    switch (status.dns.state) {
      case 'works':
        return status.finding?.kind === 'dns'
          ? ['bad', t('بطيء', 'Slow')]
          : ['good', t('يعمل', 'Works')];
      case 'fails':
        return ['bad', t('لا يرد', 'Not responding')];
      default:
        return ['waiting', t('لم يُفحص بعد', 'Not checked yet')];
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
    {t('القياسات بالأرقام', 'Measurements in numbers')}
  </button>
  {#if open}
    <div transition:slide={{ duration: prefersReducedMotion.current ? 0 : 160 }}>
      <table>
        <thead>
          <tr>
            <th scope="col">{t('الجهاز', 'Device')}</th>
            <th scope="col">{t('الحالة', 'State')}</th>
            <th scope="col" class="n">{t('الآن', 'Now')}</th>
            <th scope="col" class="n">{t('المعتاد', 'Usual')}</th>
            <th scope="col" class="n">{t('التذبذب', 'Jitter')}</th>
            <th scope="col" class="n">{t('الفقد', 'Loss')}</th>
          </tr>
        </thead>
        <tbody>
          {#each status.stations as s (s.id)}
            {const [tone, text] = $derived(answer(s))}
            <tr>
              <th scope="row">
                <span class="who">
                  <bdi class="name">{s.stand_in ? t('قرب الخادم', 'Near the server') : s.name}</bdi>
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
                <span class="name">{t('أسماء المواقع', 'DNS lookups')}</span>
                <bdi class="address">DNS</bdi>
              </span>
            </th>
            <td><span class="state"><Mark tone={dns[0]} size={16} />{dns[1]}</span></td>
            <td class="n">
              {status.dns.state === 'works' && dns[0] !== 'waiting' ? ms(status.dns.rtt_us) : '–'}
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
              <th scope="col">{t('حزم اللعبة في الثانية', 'Game packets per second')}</th>
              <th scope="col">{t('الخادم', 'Server')}</th>
              <th scope="col" class="n">{t('تصلك', 'Received')}</th>
              <th scope="col" class="n">{t('ترسلها', 'Sent')}</th>
              <th scope="col" class="n">{t('أطول توقف', 'Longest gap')}</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <th scope="row">
                <span class="name">{t('مع الخادم الآن', 'On this server')}</span>
              </th>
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
              <th scope="col">{t('جهازك', 'Your PC')}</th>
              <th scope="col">{t('أكثر برنامج يستخدم الإنترنت', 'Using the internet most')}</th>
              <th scope="col" class="n">{t('تنزيل', 'Download')}</th>
              <th scope="col" class="n">{t('رفع', 'Upload')}</th>
              <th scope="col" class="n">{t('المعالج', 'CPU')}</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <th scope="row"><span class="name">{t('استهلاكه الآن', 'In use now')}</span></th>
              <td>
                {#if status.load.heaviest}
                  <span class="who">
                    <bdi class="program">{status.load.heaviest.program}</bdi>
                    {#if !status.load.exact}<small>{t('تقدير', 'estimate')}</small>{/if}
                  </span>
                {:else}
                  <span class="quiet">{t('لا استهلاك يُذكر', 'Almost nothing')}</span>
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
        {t(
          'الأزمنة بالملي ثانية (ms)، والفقد',
          'Times are in milliseconds (ms). The values for loss',
        )}
        {status.server ? t('وأطول توقف ', 'and the longest gap ') : ''}{t(
          'خلال آخر دقيقة.',
          'are from the last minute.',
        )}
        {#if status.load}
          {t('التنزيل والرفع بوحدة', 'Download and upload are in')} <bdi>Mbps</bdi>{t(
            '، ولجهازك وحده: استهلاك الأجهزة الأخرى في البيت لا يظهر هنا.',
            " and for your PC only. Usage by other devices at home isn't visible here.",
          )}
        {/if}
        {#if status.link.state === 'up'}
          {t('اتصال جهازك:', 'Your PC is connected by')}
          {mediums[status.link.medium]}{#if status.link.speed_mbps}{' '}{t('بسرعة', 'at')}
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
  svg:dir(ltr) {
    rotate: -90deg;
  }
  svg.open {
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
