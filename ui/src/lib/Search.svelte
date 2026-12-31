<script lang="ts">
  import { t } from './language';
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
    title={link === 'down'
      ? t('جهازك غير متصل بالشبكة', 'Your PC is not connected to the network')
      : t('الراوتر لم يعطِ جهازك عنوانًا', "The router didn't give your PC an address")}
  >
    <p>
      {link === 'down'
        ? t(
            'صِل كبل الشبكة أو اتصل بالواي فاي، وتأكد من أن الراوتر يعمل.',
            'Plug in the network cable or connect to Wi-Fi, and make sure the router is on.',
          )
        : t(
            'جهازك موصول، لكنه بلا عنوان على الشبكة. جرّب إعادة تشغيل الراوتر.',
            "Your PC is connected but doesn't have a network address. Try restarting the router.",
          )}
    </p>
    <p>
      {t(
        'حين يعود الاتصال أبحث عن طريقك إلى الإنترنت تلقائيًا.',
        'When the connection is back, your route to the internet will be detected automatically.',
      )}
    </p>
  </Verdict>
{:else if searching}
  <Verdict
    tone="waiting"
    title={t('أبحث عن طريقك إلى الإنترنت', 'Finding your route to the internet')}
  >
    <p>
      {t(
        'أسأل كل جهاز على الطريق عن نفسه. يستغرق هذا بضع ثوانٍ.',
        'Checking each device along the route. This takes a few seconds.',
      )}
    </p>
  </Verdict>
{:else}
  <Verdict tone="doubt" title={t('لم أجد أي جهاز على الطريق', 'No devices found along the route')}>
    <p>
      {t(
        'تأكد من أن كبل الشبكة موصول أو أن الواي فاي متصل، ومن أن الراوتر يعمل.',
        'Make sure the network cable is plugged in or Wi-Fi is connected, and that the router is on.',
      )}
    </p>
    <p>
      {t('أعيد البحث تلقائيًا كل نصف دقيقة.', 'The search repeats automatically every 30 seconds.')}
    </p>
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
    {t('إعادة البحث', 'Search again')}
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
