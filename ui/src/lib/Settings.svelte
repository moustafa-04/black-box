<script lang="ts">
  import { api, type About, type Status } from './api';

  interface Props {
    about: About;
    status: Status | null;
    oneditroute: () => void;
    onquit: () => void;
  }
  let { about = $bindable(), status, oneditroute, onquit }: Props = $props();

  let panel: HTMLElement;
  let copied = $state<'' | 'copied' | 'failed'>('');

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
</script>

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

<div id="settings" popover bind:this={panel}>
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
    width: 21rem;
    margin: 0;
    padding: 0.5rem;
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
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 1rem;
    width: 100%;
    height: auto;
    padding: 0.6rem 0.75rem;
    border: 0;
    border-radius: 8px;
    font-size: 0.9375rem;
    line-height: 1.5;
    text-align: start;
  }
  small {
    display: block;
    color: var(--muted);
    font-size: 0.8125rem;
  }
  p {
    margin: 0.35rem 0.75rem;
    color: var(--muted);
    font-size: 0.8125rem;
  }
</style>
