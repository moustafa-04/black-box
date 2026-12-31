<script lang="ts">
  import { t } from './language';
  import { api, type Update } from './api';

  interface Props {
    update: Update;
    /** Asks for the new state right away. */
    onchange: () => void;
  }
  let { update, onchange }: Props = $props();

  const step = $derived(update.step);
  const busy = $derived(step.state === 'loading' || step.state === 'installing');

  const troubles = {
    no_answer: t(
      'تعذّر التنزيل. تأكد من الإنترنت، ثم حاول من جديد.',
      "The download didn't work. Check your internet connection and try again.",
    ),
    damaged: t(
      'الملف الذي وصل لا يطابق الملف المنشور، فلم يُثبَّت.',
      "The downloaded file doesn't match the published one, so it wasn't installed.",
    ),
    refused: t(
      'لم يسمح ويندوز بتشغيل المثبّت. يمكنك تنزيله من صفحة الإصدار.',
      "Windows didn't let the installer start. You can download it from the release page.",
    ),
  };

  function start() {
    api.update();
    setTimeout(onchange, 100);
  }
</script>

<section aria-labelledby="update">
  <div class="text">
    <h2 id="update">
      {t('يتوفر الإصدار', 'Version')} <bdi>{update.version}</bdi>
      {t('', 'is available')}
    </h2>
    <p aria-live="polite">
      {#if step.state === 'loading'}
        {t('جارٍ التنزيل', 'Downloading')}
        <span aria-live="off">{step.percent}%</span>
      {:else if step.state === 'installing'}
        {t(
          'يُثبَّت الآن. يُغلق البرنامج ثم يُفتح وحده.',
          'Installing. The app closes and opens again by itself.',
        )}
      {:else if step.state === 'failed'}
        {troubles[step.why]}
      {:else}
        {t(
          'يُنزَّل ويُثبَّت بضغطة واحدة، ويبقى سجلّك. يتوقف القياس قليلًا أثناء ذلك.',
          'One click downloads and installs it. Your history stays, and monitoring pauses briefly.',
        )}
      {/if}
    </p>
  </div>
  {#if !busy}
    <div class="buttons">
      <button type="button" class="primary" onclick={start}>
        {step.state === 'failed' ? t('حاول من جديد', 'Try again') : t('تحديث الآن', 'Update now')}
      </button>
      <button type="button" onclick={() => api.openSite('news')}>
        {step.state === 'failed'
          ? t('صفحة الإصدار', 'Release page')
          : t('ما الجديد؟', "What's new?")}
      </button>
      <button type="button" class="plain" onclick={() => api.hideUpdate().then(onchange)}>
        {t('ليس هذا الإصدار', 'Skip this version')}
      </button>
    </div>
  {/if}
</section>

<style>
  section {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem 1.5rem;
    margin-block-start: 1.5rem;
    padding: 0.9rem 1.25rem;
    border: 1px solid var(--edge);
    border-radius: 14px;
    background: var(--raised);
  }
  .text {
    flex: 1 1 20rem;
  }
  h2 {
    font-size: 1rem;
  }
  p {
    margin: 0;
    color: var(--muted);
    font-size: 0.9375rem;
  }
  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
</style>
