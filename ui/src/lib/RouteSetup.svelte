<script lang="ts">
  import { untrack, type Snippet } from 'svelte';
  import { api, type Choice, type Hop, type Role, type Station } from './api';
  import Device from './Device.svelte';
  import { ms } from './format';

  interface Props {
    hops: Hop[];
    stations: Station[];
    tracing: boolean;
    /** The user has said yes to a route before and only wants to change it. */
    confirmed: boolean;
    /** Shown above the buttons. */
    children?: Snippet;
    later: string;
    onsave: () => void;
    onlater: () => void;
  }
  let { hops, stations, tracing, confirmed, children, later, onsave, onlater }: Props = $props();

  interface Row {
    ttl: number | null;
    /** Missing for a device that hides itself. */
    address: string | null;
    rtt: number | null;
    role: Role | 'other';
    name: string;
  }

  const names: Record<string, string> = {
    router: 'الراوتر',
    middle: 'الراوتر الوسيط',
    provider: 'MikroTik',
  };
  /** Nobody's home is further than this from the provider's first device. */
  const SHOWN = 5;

  const start = (): Row[] => {
    const rows: Row[] = hops.slice(0, SHOWN).map((hop) => {
      // What is already measured: the route as confirmed earlier, or the suggestion for a new one.
      const known = stations.find((s) => s.address === hop.address);
      return {
        ttl: hop.ttl,
        address: hop.address,
        rtt: hop.rtt_us,
        role: known?.role ?? 'other',
        name: known?.name ?? '',
      };
    });
    const extra = stations.filter(
      (s) => s.role === 'middle' && !rows.some((r) => r.address === s.address),
    );
    for (const s of extra) {
      rows.splice(1, 0, { ttl: null, address: s.address, rtt: null, role: 'middle', name: s.name });
    }
    return rows;
  };
  // The user is editing this copy. New measurements must not overwrite it.
  let rows = $state(untrack(start));
  let address = $state('');
  let message = $state('');
  let trying = $state(false);

  function rename(row: Row) {
    const standard = Object.values(names);
    if (row.name === '' || standard.includes(row.name)) row.name = names[row.role] ?? '';
  }

  async function add(event: SubmitEvent) {
    event.preventDefault();
    const wanted = address.trim();
    if (!/^(\d{1,3}\.){3}\d{1,3}$/.test(wanted)) {
      message = 'اكتب العنوان كاملًا، مثل 192.168.1.1';
      return;
    }
    if (rows.some((r) => r.address === wanted)) {
      message = 'هذا العنوان موجود في القائمة.';
      return;
    }
    trying = true;
    message = '';
    const works = await api.answers(wanted).catch(() => false);
    trying = false;
    if (!works) {
      message = 'لا يوجد رد من هذا العنوان، لذلك لن يفيد في القياس.';
      return;
    }
    rows.splice(1, 0, {
      ttl: null,
      address: wanted,
      rtt: null,
      role: 'middle',
      name: names.middle ?? '',
    });
    address = '';
  }

  async function save() {
    const count = (role: Role) => rows.filter((r) => r.role === role).length;
    if (count('provider') !== 1) {
      message = 'اختر جهازًا واحدًا للمزوّد.';
      return;
    }
    if (count('middle') > 1) {
      message = 'اختر راوترًا وسيطًا واحدًا على الأكثر.';
      return;
    }
    const middle = rows.findIndex((r) => r.role === 'middle');
    if (middle > rows.findIndex((r) => r.role === 'provider')) {
      message = 'الراوتر الوسيط يأتي قبل جهاز المزوّد.';
      return;
    }
    const choices: Choice[] = rows.flatMap(({ ttl, address, role, name }) =>
      role === 'other' || address === null ? [] : [{ ttl, address, role, name }],
    );
    await api.saveRoute(choices);
    onsave();
  }
</script>

<section aria-labelledby="route">
  <h1 id="route">{confirmed ? 'طريقك إلى الإنترنت' : 'هل هذا طريقك إلى الإنترنت؟'}</h1>
  <p>هذه الأجهزة بالترتيب من جهازك إلى المزوّد. صحّح ما تعرف أنه مختلف، وسمّ كل جهاز كما تحب.</p>

  <ol>
    <li class="end"><span class="device"><Device role="pc" size={22} /></span>جهازك</li>
    {#each rows as row (row)}
      <li class={{ unused: row.role === 'other' }}>
        <span class="device">
          <Device role={row.role === 'other' ? 'unknown' : row.role} size={22} />
        </span>
        {#if row.address === null}
          <span class="hidden">جهاز لا يكشف عن نفسه، فلا يمكن قياسه وحده.</span>
        {:else}
          <span class="who">
            <bdi class="address">{row.address}</bdi>
            <small>
              {#if row.rtt !== null}
                يرد خلال <bdi dir="ltr">{ms(row.rtt)} ms</bdi>
              {:else}
                <!-- One that was added by hand has been tried out. -->
                {row.ttl === null ? 'يرد على البنق' : 'لا يرد على البنق'}
              {/if}
            </small>
          </span>
          {#if row.role === 'router'}
            <span class="fixed">راوترك</span>
          {:else}
            <span class="choice">
              <select
                bind:value={row.role}
                onchange={() => rename(row)}
                aria-label="دور الجهاز {row.address}"
              >
                <option value="provider">جهاز المزوّد</option>
                <option value="middle">راوتر وسيط</option>
                <option value="other">جهاز آخر</option>
              </select>
              <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
                <path d="m2 4 4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.75" />
              </svg>
            </span>
          {/if}
          <input
            bind:value={row.name}
            disabled={row.role === 'other'}
            maxlength="30"
            placeholder="الاسم"
            aria-label="اسم الجهاز {row.address}"
          />
        {/if}
      </li>
    {/each}
    <li class="end"><span class="device"><Device role="internet" size={22} /></span>الإنترنت</li>
  </ol>

  <form onsubmit={add}>
    <label for="middle">الراوتر الوسيط لا يظهر؟ إذا كنت تعرف عنوانه فأضفه:</label>
    <input id="middle" class="ltr" bind:value={address} placeholder="192.168.1.1" />
    <button disabled={trying}>{trying ? 'أجرّبه…' : 'أضف'}</button>
  </form>

  {@render children?.()}

  <p class="message" role="status">{message}</p>
  <div class="actions">
    <button type="button" class="primary" onclick={save}>
      {confirmed ? 'حفظ المسار' : 'تأكيد المسار'}
    </button>
    <button type="button" onclick={() => api.trace()} disabled={tracing}>
      {tracing ? 'جارٍ الفحص…' : 'إعادة الفحص'}
    </button>
    <button type="button" class="plain" onclick={onlater}>{later}</button>
  </div>
</section>

<style>
  h1 {
    margin: 0.75rem 0 0.5rem;
    font-size: 2.25rem;
    font-weight: 700;
    line-height: 1.35;
  }
  p {
    max-width: 44rem;
    margin: 0;
    text-wrap: pretty;
    color: var(--muted);
  }
  ol {
    margin: 1.75rem 0 1.25rem;
    padding: 0;
    list-style: none;
  }
  li {
    position: relative;
    display: grid;
    grid-template-columns: 2.75rem 11rem 10.5rem minmax(9rem, 20rem);
    align-items: center;
    gap: 0.9rem;
    padding-block: 0.45rem;
  }
  /* The way from one device to the next. */
  li:not(:last-child)::before {
    content: '';
    position: absolute;
    inset-block: 50% -50%;
    inset-inline-start: calc(1.375rem - 1.5px);
    width: 3px;
    background: var(--edge);
  }
  .end {
    font-weight: 600;
  }
  .device {
    z-index: 1;
    display: grid;
    place-items: center;
    width: 2.75rem;
    height: 2.75rem;
    border: 1.5px solid var(--edge);
    border-radius: 0.875rem;
    background: var(--raised);
  }
  .unused .device {
    border-style: dashed;
    color: var(--muted);
    background: var(--ground);
  }
  .who {
    line-height: 1.4;
  }
  .address {
    font-weight: 600;
  }
  small {
    display: block;
    color: var(--muted);
    font-size: 0.8125rem;
  }
  .hidden {
    grid-column: 2 / -1;
    color: var(--muted);
  }
  .fixed {
    padding-inline: 0.9rem;
  }
  .choice {
    position: relative;
    display: grid;
  }
  select {
    padding-inline-end: 2.25rem;
    appearance: none;
  }
  .choice svg {
    position: absolute;
    inset-block: 0;
    inset-inline-end: 0.9rem;
    margin-block: auto;
    pointer-events: none;
  }
  form {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.75rem;
  }
  form label {
    color: var(--muted);
    font-size: 0.9375rem;
  }
  form input {
    width: 9.5rem;
  }
  .ltr {
    direction: ltr;
  }
  .message {
    min-height: 1.7em;
    margin-block: 0.75rem;
    color: var(--doubt);
  }
  .actions {
    display: flex;
    gap: 0.75rem;
  }
</style>
