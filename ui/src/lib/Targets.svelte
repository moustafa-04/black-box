<script lang="ts">
  import Mark from './Mark.svelte';
  import type { Station, Status, Tone } from './api';
  import { ms, percent } from './format';

  let { status }: { status: Status } = $props();

  /** One lost packet means nothing. */
  const loses = (s: Station) => s.figures.lost >= 3;

  function answer(s: Station): [Tone, string] {
    if (s.silent) return ['waiting', 'يتجاهل البنق'];
    if (s.down) return ['bad', 'لا يرد'];
    if (s.figures.last_us == null) return ['waiting', 'ننتظر الرد'];
    if (loses(s)) return ['doubt', 'تضيع بعض ردوده'];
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
            <bdi class="name">{s.name}</bdi>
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
<p class="hint">الأزمنة بالملي ثانية (ms)، والفقد خلال آخر دقيقة.</p>

<style>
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
    display: inline-flex;
    align-items: baseline;
    gap: 0.6rem;
  }
  .name {
    font-weight: 600;
  }
  .address {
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
