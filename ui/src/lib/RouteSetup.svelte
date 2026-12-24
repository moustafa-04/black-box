<script lang="ts">
  import { untrack } from 'svelte';
  import { api, type Choice, type Hop, type Role, type Station } from './api';
  import { ms } from './format';

  interface Props {
    hops: Hop[];
    stations: Station[];
    confirmed: boolean;
    tracing: boolean;
    onclose: () => void;
  }
  let { hops, stations, confirmed, tracing, onclose }: Props = $props();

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

  async function add() {
    const wanted = address.trim();
    if (!/^(\d{1,3}\.){3}\d{1,3}$/.test(wanted)) {
      message = 'اكتب العنوان بهذا الشكل: 192.168.1.1';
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
    onclose();
  }
</script>

<section aria-labelledby="route-title">
  <h2 id="route-title">أكّد الطريق من جهازك إلى الإنترنت</h2>
  {#if rows.some((r) => r.address !== null)}
    <p>
      هذه الأجهزة التي وجدتها بالترتيب. غالبًا الأول راوترك والثاني جهاز المزوّد. عدّل ما تعرف أنه
      مختلف، وسمّ كل جهاز كما تحب.
    </p>
  {:else}
    <p>لم أجد أي جهاز على الطريق. تأكد من أن جهازك متصل ثم أعد الفحص.</p>
  {/if}

  <ol>
    {#each rows as row (row)}
      <li>
        {#if row.address === null}
          <span class="hidden">هنا جهاز لا يكشف عن نفسه، فلا يمكن قياسه وحده.</span>
        {:else}
          <span class="who">
            <bdi class="address">{row.address}</bdi>
            <span class="rtt">
              {#if row.rtt !== null}
                <bdi dir="ltr">{ms(row.rtt)} ms</bdi>
              {:else}
                <!-- One that was added by hand has been tried out. -->
                {row.ttl === null ? 'يرد على البنق' : 'لا يرد على البنق'}
              {/if}
            </span>
          </span>
          {#if row.role === 'router'}
            <span class="fixed">راوترك</span>
          {:else}
            <select
              bind:value={row.role}
              onchange={() => rename(row)}
              aria-label="دور الجهاز {row.address}"
            >
              <option value="provider">جهاز المزوّد</option>
              <option value="middle">راوتر وسيط</option>
              <option value="other">لا يهم</option>
            </select>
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
  </ol>

  <div class="add">
    <label for="middle">الراوتر الوسيط لا يظهر هنا؟ إذا كنت تعرف عنوانه فأضفه:</label>
    <input id="middle" class="ltr" bind:value={address} placeholder="192.168.1.1" />
    <button type="button" onclick={add} disabled={trying}>{trying ? 'أجرّبه…' : 'أضف'}</button>
  </div>

  <p class="message" role="status">{message}</p>

  <div class="actions">
    <button type="button" class="primary" onclick={save}>تأكيد المسار</button>
    <button type="button" onclick={() => api.trace()} disabled={tracing}>
      {tracing ? 'جاري الفحص…' : 'إعادة الفحص'}
    </button>
    {#if confirmed}<button type="button" class="plain" onclick={onclose}>إلغاء</button>{/if}
  </div>
</section>

<style>
  section {
    padding: 1.5rem;
    border: 1px solid var(--edge);
    border-radius: 10px;
    background: var(--raised);
  }
  h2 {
    margin: 0 0 0.35rem;
  }
  p {
    margin: 0;
    color: var(--muted);
  }
  ol {
    margin: 1rem 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    grid-template-columns: minmax(11rem, 1fr) 10rem minmax(9rem, 1fr);
    align-items: center;
    gap: 0.75rem;
    padding-block: 0.5rem;
    border-block-end: 1px solid var(--line);
  }
  .who {
    display: flex;
    align-items: baseline;
    gap: 0.75rem;
  }
  .address {
    font-weight: 600;
  }
  .rtt {
    color: var(--muted);
    font-size: 0.875rem;
  }
  .hidden {
    grid-column: 1 / -1;
    padding-block: 0.4rem;
    color: var(--muted);
  }
  .fixed {
    padding-inline: 0.75rem;
  }
  .add {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.75rem;
  }
  .add label {
    color: var(--muted);
    font-size: 0.875rem;
  }
  .add input {
    width: 9.5rem;
  }
  .ltr {
    direction: ltr;
    text-align: start;
  }
  .message {
    min-height: 1.6em;
    margin-block: 0.5rem;
    color: var(--doubt);
  }
  .actions {
    display: flex;
    gap: 0.75rem;
  }
</style>
