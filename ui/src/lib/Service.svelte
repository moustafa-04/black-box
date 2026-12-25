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
        'The service was removed, and nothing of it is left running. Everything else in the app works as before.',
      )}
    </p>
  {:else if service === 'missing'}
    <p>
      {t(
        'خدمة صغيرة اختيارية، تخبر البرنامج متى تصل كل حزمة من خادم اللعبة ومتى تخرج إليه. معها يعرف:',
        'A small optional service. It tells the app when each packet from the game server arrives and when one leaves for it. With it the app knows:',
      )}
    </p>
    <ul>
      <li>
        {t(
          'أي خادم تلعب عليه، وهل المشكلة في الطريق إليه.',
          'Which server you play on, and whether the problem is on the way to it.',
        )}
      </li>
      <li>
        {t(
          'التوقفات القصيرة التي تعيدك إلى الخلف، حتى لو بقي زمن الاستجابة طبيعيًا.',
          'The short stops that pull you back, even if the reply time stays normal.',
        )}
      </li>
      <li>
        {t(
          'هل يضيع ما ترسله أم ما يصلك، وأي برنامج يستهلك الإنترنت بالضبط.',
          'Whether what you send or what you receive is lost, and exactly which program uses the internet.',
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
        'The address, size and time of each packet from the notes of Windows, only during play. It never reads or changes what is in the packets, and does not touch the game.',
      )}
    </p>
    <h3>{t('هل فيها خطر على حسابك؟', 'Is it a risk for your account?')}</h3>
    <p>
      {t(
        'قليل، لكنه ليس صفرًا. لم أجد حالة حظر بسبب قراءة هذا السجل، لكن اتفاقية',
        'A small one, but not zero. I found no ban for reading these notes, but the agreement of',
      )} <bdi>Blizzard</bdi>
      {t(
        'تمنع بعبارة عامة كل برنامج غير مصرّح به يجمع معلومات عن ألعابها. القرار لك، وكل شيء آخر يعمل بدونها.',
        'forbids, in general words, every unauthorized program that collects information about its games. The decision is yours, and everything else works without the service.',
      )}
    </p>
  {:else if service === 'outdated'}
    <p>
      {t(
        'الخدمة المثبّتة من إصدار آخر، فلا يفهمها هذا البرنامج. حدّثها ليعمل التوقيت من جديد.',
        'The installed service is from another version, so this app does not understand it. Update it to get the timing back.',
      )}
    </p>
  {:else}
    <p>
      {t(
        'الخدمة مثبّتة. تعمل وحدها عندما تفتح',
        'The service is installed. It runs by itself when you open',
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
        'Nothing has changed, because you did not give permission.',
      )}
    {:else if error !== null}
      {t('لم ينجح ذلك. رقم الخطأ من ويندوز:', 'That did not work. The error number from Windows:')}
      <bdi>{error}</bdi>.
    {:else if removed}
      {t(
        'يمكنك تثبيتها من جديد متى شئت من الإعدادات.',
        'You can install it again in the settings at any time.',
      )}
    {:else if done}
      {t('تم. لا تحتاج أن تفعل شيئًا آخر.', 'Done. You do not have to do anything else.')}
    {:else if service === 'installed'}
      {t(
        'إزالتها تحتاج إذن المدير أيضًا، ولا تؤثر في بقية البرنامج.',
        "Removing it needs an administrator's permission too, and does not affect the rest of the app.",
      )}
    {:else}
      {t(
        'سيطلب ويندوز إذن المدير مرة واحدة.',
        "Windows will ask once for an administrator's permission.",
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
