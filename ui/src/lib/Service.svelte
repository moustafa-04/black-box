<script lang="ts">
  import { t } from './language';
  import { api, type Service } from './api';

  /** Windows gives this number when the user declines. */
  const DECLINED = 1223;

  let dialog: HTMLDialogElement;
  let service = $state<Service>('missing');
  let working = $state(false);
  let error = $state<number | null>(null);
  let done = $state(false);
  /** Nobody who has just removed it wants to be talked into it. */
  const removed = $derived(done && service === 'missing');

  export async function show() {
    service = await api.service();
    error = null;
    done = false;
    dialog.showModal();
  }

  async function change(on: boolean) {
    working = true;
    error = await api.setService(on).catch(() => 0);
    service = await api.service();
    working = false;
    done = error === null;
  }
</script>

<dialog
  bind:this={dialog}
  aria-labelledby="service"
  oncancel={(e) => {
    if (working) e.preventDefault();
  }}
>
  <h2 id="service">{t('خدمة توقيت الحزم', 'Packet timing service')}</h2>
  {#if removed}
    <p>
      {t(
        'أُزيلت الخدمة، ولم يبقَ منها شيء يعمل. كل شيء آخر في البرنامج يعمل كما كان.',
        'The service was removed and is no longer running. Everything else in the app works as before.',
      )}
    </p>
  {:else if service === 'missing'}
    <p>
      {t(
        'خدمة صغيرة اختيارية، تخبر البرنامج متى تصل كل حزمة من خادم اللعبة ومتى تخرج إليه. معها يعرف:',
        'A small optional service that tells the app when each packet to and from the game server passes. With it, the app knows:',
      )}
    </p>
    <ul>
      <li>
        {t(
          'أي خادم تلعب عليه، وهل المشكلة في الطريق إليه.',
          "Which server you're playing on, and whether the problem is on the route to it.",
        )}
      </li>
      <li>
        {t(
          'التوقفات القصيرة التي تعيدك إلى الخلف، حتى لو بقي زمن الاستجابة طبيعيًا.',
          'The short stalls behind rubber banding, even when latency looks normal.',
        )}
      </li>
      <li>
        {t(
          'هل يضيع ما ترسله أم ما يصلك، وأي برنامج يستهلك الإنترنت بالضبط.',
          'Whether packets are lost on upload or download, and exactly which program is using the internet.',
        )}
      </li>
    </ul>
    <p>
      {t('تعمل مع', 'It works with')} <bdi>Overwatch</bdi>
      {t('فقط، لا مع الألعاب الأخرى.', 'only, not with the other games.')}
    </p>
    <h3>{t('ماذا تقرأ؟', 'What does it read?')}</h3>
    <p>
      {t(
        'عنوان كل حزمة وحجمها ووقتها من سجل ويندوز، أثناء اللعب فقط. لا تقرأ محتوى الحزم ولا تغيّرها، ولا تلمس اللعبة.',
        "Only the address, size and time of each packet, as logged by Windows, and only while you play. It never reads or changes packet contents, and it doesn't touch the game.",
      )}
    </p>
    <h3>{t('هل فيها خطر على حسابك؟', 'Is it a risk to your account?')}</h3>
    <p>
      {t(
        'قليل، لكنه ليس صفرًا. لم أجد حالة حظر بسبب قراءة هذا السجل، لكن اتفاقية',
        'A small one, but not zero. No bans for reading these logs are known, but the license agreement of',
      )} <bdi>Blizzard</bdi>
      {t(
        'تمنع بعبارة عامة كل برنامج غير مصرّح به يجمع معلومات عن ألعابها. القرار لك، وكل شيء آخر يعمل بدونها.',
        'broadly forbids any unauthorized program that collects information about its games. The decision is yours, and everything else works without the service.',
      )}
    </p>
  {:else if service === 'outdated'}
    <p>
      {t(
        'الخدمة المثبّتة من إصدار آخر، فلا يفهمها هذا البرنامج. حدّثها ليعمل التوقيت من جديد.',
        "The installed service is from a different version that this app can't read. Update it to get packet timing back.",
      )}
    </p>
  {:else}
    <p>
      {t(
        'الخدمة مثبّتة. تعمل وحدها عندما تفتح',
        'The service is installed. It starts automatically when you open',
      )} <bdi>Overwatch</bdi>{t('، وتتوقف بعد إغلاقها.', ' and stops when you close it.')}
    </p>
  {/if}

  <p class="answer" aria-live="polite">
    {#if working}
      {t(
        'ينتظر ويندوز موافقتك. قد يكتب «ناشر غير معروف»، لأن البرنامج غير موقّع.',
        'Windows is waiting for your permission. It may say “Unknown publisher”, because the app is not signed.',
      )}
    {:else if error === DECLINED}
      {t(
        'لم يتغير شيء، لأنك لم تعطِ الإذن.',
        "Nothing was changed, because permission wasn't granted.",
      )}
    {:else if error !== null}
      {t('لم ينجح ذلك. رقم الخطأ من ويندوز:', "That didn't work. Windows error code:")}
      <bdi>{error}</bdi>.
    {:else if removed}
      {t(
        'يمكنك تثبيتها من جديد متى شئت من الإعدادات.',
        'You can reinstall it in Settings at any time.',
      )}
    {:else if done}
      {t('تم. لا تحتاج أن تفعل شيئًا آخر.', "Done. There's nothing else you need to do.")}
    {:else if service === 'installed'}
      {t(
        'إزالتها تحتاج إذن المدير أيضًا، ولا تؤثر في بقية البرنامج.',
        "Removing it also needs administrator permission, and doesn't affect the rest of the app.",
      )}
    {:else}
      {t(
        'سيطلب ويندوز إذن المدير مرة واحدة.',
        'Windows will ask for administrator permission once.',
      )}
    {/if}
  </p>

  <div>
    {#if service !== 'installed' && !removed}
      <button type="button" class="primary" disabled={working} onclick={() => change(true)}>
        {service === 'outdated'
          ? t('تحديث الخدمة', 'Update the service')
          : t('تثبيت الخدمة', 'Install the service')}
      </button>
    {/if}
    <button
      type="button"
      class={{ primary: service === 'installed' || removed }}
      disabled={working}
      onclick={() => dialog.close()}
    >
      {service === 'installed' || done ? t('إغلاق', 'Close') : t('ليس الآن', 'Not now')}
    </button>
    {#if service !== 'missing'}
      <button type="button" class="plain" disabled={working} onclick={() => change(false)}>
        {t('إزالة الخدمة', 'Remove the service')}
      </button>
    {/if}
  </div>
</dialog>

<style>
  dialog {
    width: min(35rem, 100vw - 3rem);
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
  h3 {
    margin: 1rem 0 0;
    font-size: 1rem;
    font-weight: 600;
  }
  p {
    margin: 0.35rem 0;
    color: var(--muted);
  }
  ul {
    margin: 0.35rem 0;
    padding-inline-start: 1.25rem;
    color: var(--muted);
  }
  .answer {
    /* Nothing moves when it changes. */
    min-height: 1.65em;
    margin-block-start: 1.25rem;
    color: var(--text);
  }
  div {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    margin-block-start: 0.75rem;
  }
</style>
