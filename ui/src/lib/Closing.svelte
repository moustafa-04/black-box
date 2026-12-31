<script lang="ts">
  import { t } from './language';
  import { api } from './api';
  import Mark from './Mark.svelte';

  let dialog: HTMLDialogElement;

  export const show = () => dialog.showModal();
</script>

<dialog bind:this={dialog} aria-labelledby="closing">
  <h2 id="closing">
    {t('تُغلق النافذة، ويستمر القياس', 'The window closes, but monitoring continues')}
  </h2>
  <p>
    {t(
      'يبقى البرنامج بجانب الساعة، وأيقونته تخبرك بحال الإنترنت:',
      'The app stays in the system tray, and its icon shows how the internet is doing:',
    )}
  </p>
  <ul>
    <li><Mark tone="good" size={26} />{t('سليم', 'Fine')}</li>
    <li><Mark tone="doubt" size={26} />{t('غير مؤكد', 'Uncertain')}</li>
    <li><Mark tone="bad" size={26} />{t('توجد مشكلة', "There's a problem")}</li>
  </ul>
  <p>
    {t(
      'اضغط الأيقونة لتفتح النافذة من جديد. إذا لم تجدها، فاضغط السهم',
      "Click the icon to reopen the window. If you can't find it, click the arrow",
    )} <bdi class="arrow">^</bdi>
    {t(
      'بجانب الساعة، واسحبها منه لتبقى ظاهرة.',
      'next to the clock and drag the icon out to keep it visible.',
    )}
  </p>
  <div>
    <button type="button" class="primary" onclick={api.closeWindow}>
      {t('فهمت، أغلق النافذة', 'Got it, close the window')}
    </button>
    <button type="button" class="plain" onclick={api.quit}>
      {t('أوقف القياس وأنهِ البرنامج', 'Stop monitoring and quit')}
    </button>
  </div>
</dialog>

<style>
  dialog {
    width: min(31rem, 100vw - 3rem);
    padding: 1.75rem;
    border: 1px solid var(--edge);
    border-radius: 16px;
    color: inherit;
    background: var(--raised);
  }
  dialog::backdrop {
    background: #000a;
  }
  h2 {
    font-size: 1.375rem;
  }
  p {
    margin: 0.5rem 0;
    color: var(--muted);
  }
  ul {
    display: flex;
    gap: 1.75rem;
    margin: 1rem 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: inline-flex;
    align-items: center;
    gap: 0.55rem;
    font-weight: 600;
  }
  .arrow {
    padding-inline: 0.4rem;
    border: 1px solid var(--edge);
    border-radius: 5px;
    color: var(--text);
  }
  div {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    margin-block-start: 1.5rem;
  }
</style>
