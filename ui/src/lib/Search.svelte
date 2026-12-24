<script lang="ts">
  import { api, type Role, type Status } from './api';
  import Device from './Device.svelte';
  import Verdict from './Verdict.svelte';
  import Wire from './Wire.svelte';

  interface Props {
    /** False when the search is over and there was nothing to be found. */
    searching: boolean;
    link: Status['link']['state'];
    later: string;
    onlater: () => void;
  }
  let { searching, link, later, onlater }: Props = $props();

  const offline = $derived(link === 'down' || link === 'no_gateway');
  const devices: (Role | 'pc' | 'unknown')[] = ['pc', 'unknown', 'unknown', 'internet'];
</script>

{#if offline}
  <Verdict
    tone="bad"
    title={link === 'down' ? 'جهازك غير متصل بالشبكة' : 'الراوتر لم يعطِ جهازك عنوانًا'}
  >
    <p>
      {link === 'down'
        ? 'ركّب كبل الشبكة أو اتصل بالواي فاي، وتأكد من أن الراوتر يعمل.'
        : 'جهازك موصول، لكنه بلا عنوان على الشبكة. جرّب إعادة تشغيل الراوتر.'}
    </p>
    <p>حين يعود الاتصال أبحث عن طريقك إلى الإنترنت تلقائيًا.</p>
  </Verdict>
{:else if searching}
  <Verdict tone="waiting" title="أبحث عن طريقك إلى الإنترنت">
    <p>أسأل كل جهاز على الطريق عن نفسه. يستغرق هذا بضع ثوانٍ.</p>
  </Verdict>
{:else}
  <Verdict tone="doubt" title="لم أجد أي جهاز على الطريق">
    <p>تأكد من أن كبل الشبكة مركّب أو أن الواي فاي متصل، ومن أن الراوتر يعمل.</p>
    <p>أعيد البحث تلقائيًا كل نصف دقيقة.</p>
  </Verdict>
{/if}

<div class={['way', { searching: searching && !offline }]} aria-hidden="true">
  {#each devices as role, i}
    {#if i > 0}<span class="line"><Wire condition="unknown" harm={null} /></span>{/if}
    <span class={['device', role]}><Device {role} size={32} /></span>
  {/each}
</div>

<div class="actions">
  <button type="button" onclick={() => api.trace()} disabled={searching || offline}>
    إعادة البحث
  </button>
  <button type="button" class="plain" onclick={onlater}>{later}</button>
</div>

<style>
  .way {
    display: flex;
    align-items: center;
    /* The devices are where they will be on the path. */
    margin-block: 6.25rem 3rem;
  }
  .line {
    position: relative;
    flex: 1;
  }
  /* One packet after the other sets out. */
  .searching .line::after {
    content: '';
    position: absolute;
    inset-block-start: 6px;
    inset-inline-start: 0;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--text);
    opacity: 0;
    animation: travel 1.8s linear infinite;
  }
  .searching .line:nth-of-type(4)::after {
    animation-delay: 0.6s;
  }
  .searching .line:nth-of-type(6)::after {
    animation-delay: 1.2s;
  }
  @keyframes travel {
    from {
      inset-inline-start: 0;
      opacity: 1;
    }
    32% {
      inset-inline-start: calc(100% - 8px);
      opacity: 1;
    }
    33%,
    to {
      inset-inline-start: calc(100% - 8px);
      opacity: 0;
    }
  }
  .device {
    display: grid;
    place-items: center;
    width: 4.25rem;
    height: 4.25rem;
    border: 1.5px solid var(--edge);
    border-radius: 1.25rem;
    background: var(--raised);
  }
  .unknown {
    border-style: dashed;
    color: var(--muted);
    background: var(--ground);
  }
  .internet {
    border-radius: 50%;
  }
  .actions {
    display: flex;
    gap: 0.75rem;
  }
</style>
