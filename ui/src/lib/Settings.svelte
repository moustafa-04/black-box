<script lang="ts">
  import { api, type About, type Overlay, type Service, type Status } from './api';

  interface Props {
    about: About;
    status: Status | null;
    oneditroute: () => void;
    onservice: () => void;
    onquit: () => void;
    /** Asks for the new state right away. */
    onchange: () => void;
  }
  let { about = $bindable(), status, oneditroute, onservice, onquit, onchange }: Props = $props();

  const overlays: [Overlay, string][] = [
    ['always', 'دائمًا'],
    ['trouble', 'عند المشكلة'],
    ['never', 'مخفية'],
  ];

  const services: Record<Service, string> = {
    missing: 'اختيارية، وغير مركّبة. تكشف سيرفر اللعبة وتوقفات حزمها.',
    outdated: 'مركّبة من إصدار آخر، وتحتاج تحديثًا.',
    installed: 'مركّبة، وتعمل أثناء اللعب فقط.',
  };

  const play = $derived(status?.play);

  let panel: HTMLElement;
  let copied = $state<'' | 'copied' | 'failed'>('');
  let listening = $state(false);
  let refused = $state(false);
  let service = $state<Service | null>(null);

  /** Something else takes the stage now. */
  function leave(work: () => void) {
    panel.hidePopover();
    work();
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

  async function takeKey(e: KeyboardEvent) {
    if (!listening) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.code === 'Escape' || e.code === 'Tab') {
      listening = false;
      return;
    }
    refused = (await api.setKey(e.code)) === null;
    if (refused) return;
    listening = false;
    onchange();
  }

  function toggled(e: ToggleEvent) {
    if (e.newState === 'open') {
      api.service().then((s) => (service = s));
      return;
    }
    listening = refused = false;
    // Nobody could fix the small window in its place any more.
    if (play?.moving) api.moveOverlay(false).then(onchange);
  }
</script>

<svelte:window onkeydowncapture={takeKey} />

<button type="button" class="opener" popovertarget="settings">
  <svg width="18" height="18" viewBox="0 0 24 24" aria-hidden="true">
    <path
      d="M3 7h9M18 7h3M3 17h3M12 17h9M12 7a3 3 0 1 0 6 0 3 3 0 1 0-6 0M6 17a3 3 0 1 0 6 0 3 3 0 1 0-6 0"
      fill="none"
      stroke="currentColor"
      stroke-width="1.8"
      stroke-linecap="round"
    />
  </svg>
  الإعدادات
</button>

<div id="settings" popover bind:this={panel} ontoggle={toggled}>
  <h2 id="playing">أثناء اللعب</h2>
  <p>يبدأ وضع المباراة وحده مع <bdi>Overwatch</bdi> ومع الألعاب التالية، وينتهي عند إغلاق اللعبة.</p>
  <p class="games" dir="ltr">{about.games.join(' · ')}</p>
  <label class="switch row">
    <span>
      النافذة والمفتاح مع هذه الألعاب أيضًا
      <small>
        بدونهما يُقاس النت فقط ولا يظهر شيء فوق اللعبة. هذا أسلم مع ألعاب حمايتها متشددة، مثل
        <bdi>Valorant</bdi> و<bdi>Call of Duty</bdi>. لم تُجرَّب أي منها بعد.
      </small>
    </span>
    <input
      type="checkbox"
      role="switch"
      checked={play?.others ?? false}
      disabled={!play}
      onchange={(e) => api.setOthers(e.currentTarget.checked).then(onchange)}
    />
  </label>
  <div class="row still">
    <span id="overlay">
      النافذة الصغيرة فوق اللعبة
      <small>تعرض البنق ومكان المشكلة، ولا تعترض الفأرة.</small>
    </span>
  </div>
  <div class="choice" role="radiogroup" aria-labelledby="overlay">
    {#each overlays as [id, name] (id)}
      <label>
        <input
          type="radio"
          name="overlay"
          checked={play?.overlay === id}
          disabled={!play}
          onchange={() => api.setOverlay(id).then(onchange)}
        />
        {name}
      </label>
    {/each}
  </div>
  <button
    type="button"
    class="row"
    aria-pressed={play?.moving ?? false}
    disabled={!play}
    onclick={() => api.moveOverlay(!play?.moving).then(onchange)}
  >
    {#if play?.moving}
      <span>
        اسحبها الآن إلى المكان المناسب
        <small>يُحفظ المكان وحده. اضغط هنا عندما تنتهي.</small>
      </span>
      <b>تم</b>
    {:else}
      <span>تغيير مكان النافذة الصغيرة</span>
    {/if}
  </button>
  <button
    type="button"
    class="row"
    aria-pressed={listening}
    disabled={!play}
    onclick={() => {
      listening = !listening;
      refused = false;
    }}
    onblur={() => (listening = false)}
  >
    <span>
      مفتاح «حسيت بلاق»
      <small aria-live="polite">
        {#if refused}
          هذا المفتاح قد تحتاجه في اللعب. اختر من <bdi>F1</bdi> إلى <bdi>F11</bdi>، أو مثل
          <bdi>Insert</bdi> و<bdi>Home</bdi>.
        {:else if listening}
          اضغط المفتاح الجديد، أو <bdi>Esc</bdi> للإلغاء.
        {:else}
          يسجّل اللحظة واللعبة أمامك، ثم يبحث عن سببها.
        {/if}
      </small>
    </span>
    <kbd class={{ listening }}>{listening ? '…' : play?.key}</kbd>
  </button>
  <button type="button" class="row" onclick={() => leave(onservice)}>
    <span>
      خدمة توقيت الحزم
      <small>{service ? services[service] : '…'}</small>
    </span>
  </button>

  <h2>البرنامج</h2>
  <label class="switch row">
    <span>
      التشغيل مع ويندوز
      <small>يبدأ القياس بجانب الساعة دون فتح النافذة.</small>
    </span>
    <input
      type="checkbox"
      role="switch"
      checked={about.starts_with_windows}
      onchange={async (e) => {
        about.starts_with_windows = await api.startWithWindows(e.currentTarget.checked);
      }}
    />
  </label>
  <button type="button" class="row" onclick={() => leave(oneditroute)} disabled={!status}>
    <span>تعديل المسار <small>أسماء الأجهزة وأدوارها.</small></span>
  </button>
  <button
    type="button"
    class="row"
    onclick={() => leave(() => api.simulate('cable_weak'))}
    disabled={!status || status.simulation !== null}
  >
    <span>
      محاكاة الأعطال
      <small>أعطال وهمية لتعرف كيف يبدو كل عطل. لا تدخل سجلك.</small>
    </span>
  </button>
  <button type="button" class="row" onclick={copyReport}>
    <span>
      {copied === 'copied'
        ? 'نُسخت المعلومات'
        : copied === 'failed'
          ? 'تعذّر النسخ'
          : 'نسخ معلومات الفحص'}
      <small>نص تلصقه لمن يساعدك في حل المشكلة.</small>
    </span>
  </button>
  <button type="button" class="row" onclick={() => leave(onquit)}>
    <span>إنهاء البرنامج <small>يتوقف القياس حتى تفتحه من جديد.</small></span>
  </button>
  <p>الإصدار <bdi>{about.version}</bdi></p>
</div>

<style>
  .opener {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
    anchor-name: --settings;
  }
  [popover] {
    /* Where anchors are not known it stays at the corner that the button is in. */
    inset: 4.5rem auto auto 2rem;
    width: 22.5rem;
    max-height: calc(100vh - 5.5rem);
    margin: 0;
    padding: 0.5rem;
    overflow-y: auto;
    border: 1px solid var(--edge);
    border-radius: 14px;
    color: inherit;
    background: var(--raised);
    box-shadow: 0 1rem 3rem #0009;
    transition: opacity 120ms ease-out;

    &:popover-open {
      opacity: 1;
    }
    @starting-style {
      &:popover-open {
        opacity: 0;
      }
    }
  }
  @supports (anchor-name: --a) {
    [popover] {
      position-anchor: --settings;
      inset: calc(anchor(bottom) + 0.5rem) auto auto anchor(left);
    }
  }
  .games {
    line-height: 1.7;
  }
  h2 {
    margin: 0.4rem 0.75rem 0;
    color: var(--muted);
    font-size: 0.8125rem;
    font-weight: 600;

    &:not(:first-child) {
      margin-block-start: 0.6rem;
      padding-block-start: 0.7rem;
      border-block-start: 1px solid var(--edge);
    }
  }
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 1rem;
    width: 100%;
    height: auto;
    padding: 0.5rem 0.75rem;
    border: 0;
    border-radius: 8px;
    font-size: 0.9375rem;
    line-height: 1.5;
    text-align: start;

    &[aria-pressed='true'] {
      background: #ffffff14;
    }
  }
  .still {
    padding-block-end: 0.35rem;
  }
  .choice {
    display: flex;
    margin: 0 0.75rem 0.4rem;
    border: 1px solid var(--edge);
    border-radius: 8px;
  }
  .choice label {
    flex: 1 1 auto;
    padding: 0.2rem 0.5rem;
    border-radius: 7px;
    font-size: 0.875rem;
    text-align: center;
    transition: background-color 120ms ease-out;

    &:has(:checked) {
      color: var(--ground);
      background: var(--text);
      font-weight: 600;
    }
    &:hover:not(:has(:checked)) {
      background: #ffffff14;
    }
    &:has(:focus-visible) {
      outline: 2px solid var(--text);
      outline-offset: 2px;
    }
  }
  .choice input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }
  kbd {
    min-width: 2.75rem;
    padding: 0.1rem 0.6rem;
    border: 1px solid var(--edge);
    border-block-end-width: 2px;
    border-radius: 6px;
    font: inherit;
    font-size: 0.875rem;
    text-align: center;
    white-space: nowrap;
  }
  .listening {
    border-color: var(--text);
  }
  small {
    display: block;
    color: var(--muted);
    font-size: 0.8125rem;
  }
  p {
    margin: 0.2rem 0.75rem 0.35rem;
    color: var(--muted);
    font-size: 0.8125rem;
  }
</style>
