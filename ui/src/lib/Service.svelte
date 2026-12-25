<script lang="ts">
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
  <h2 id="service">خدمة توقيت الحزم</h2>
  {#if removed}
    <p>أُزيلت الخدمة، ولم يبقَ منها شيء يعمل. كل شيء آخر في البرنامج يعمل كما كان.</p>
  {:else if service === 'missing'}
    <p>
      خدمة صغيرة اختيارية، تخبر البرنامج متى تصل كل حزمة من سيرفر اللعبة ومتى تخرج إليه. معها يعرف:
    </p>
    <ul>
      <li>أي سيرفر تلعب عليه، وهل المشكلة في الطريق إليه.</li>
      <li>التوقفات القصيرة التي ترجّعك إلى الخلف، حتى لو بقي البنق طبيعيًا.</li>
      <li>هل يضيع ما ترسله أم ما يصلك، وأي برنامج يستهلك النت بالضبط.</li>
    </ul>
    <p>تعمل مع <bdi>Overwatch</bdi> فقط، لا مع الألعاب الأخرى.</p>
    <h3>ماذا تقرأ؟</h3>
    <p>
      عنوان كل حزمة وحجمها ووقتها من سجل ويندوز، أثناء اللعب فقط. لا تقرأ محتوى الحزم ولا تغيّرها،
      ولا تلمس اللعبة.
    </p>
    <h3>هل فيها خطر على حسابك؟</h3>
    <p>
      قليل، لكنه ليس صفرًا. لم أجد حالة حظر بسبب قراءة هذا السجل، لكن اتفاقية <bdi>Blizzard</bdi> تمنع
      بعبارة عامة كل برنامج غير مصرّح به يجمع معلومات عن ألعابها. القرار لك، وكل شيء آخر يعمل بدونها.
    </p>
  {:else if service === 'outdated'}
    <p>الخدمة المركّبة من إصدار آخر، فلا يفهمها هذا البرنامج. حدّثها ليعمل التوقيت من جديد.</p>
  {:else}
    <p>الخدمة مركّبة. تعمل وحدها عندما تفتح <bdi>Overwatch</bdi>، وتتوقف بعد إغلاقها.</p>
  {/if}

  <p class="answer" aria-live="polite">
    {#if working}
      ينتظر ويندوز موافقتك. قد يكتب «ناشر غير معروف»، لأن البرنامج غير موقّع.
    {:else if error === DECLINED}
      لم يتغير شيء، لأنك لم تعطِ الإذن.
    {:else if error !== null}
      لم ينجح ذلك. رقم الخطأ من ويندوز: <bdi>{error}</bdi>.
    {:else if removed}
      يمكنك تركيبها من جديد متى شئت من الإعدادات.
    {:else if done}
      تم. لا تحتاج أن تفعل شيئًا آخر.
    {:else if service === 'installed'}
      إزالتها تحتاج إذن المدير أيضًا، ولا تؤثر في بقية البرنامج.
    {:else}
      سيطلب ويندوز إذن المدير مرة واحدة.
    {/if}
  </p>

  <div>
    {#if service !== 'installed' && !removed}
      <button type="button" class="primary" disabled={working} onclick={() => change(true)}>
        {service === 'outdated' ? 'تحديث الخدمة' : 'تركيب الخدمة'}
      </button>
    {/if}
    <button
      type="button"
      class={{ primary: service === 'installed' || removed }}
      disabled={working}
      onclick={() => dialog.close()}
    >
      {service === 'installed' || done ? 'إغلاق' : 'ليس الآن'}
    </button>
    {#if service !== 'missing'}
      <button type="button" class="plain" disabled={working} onclick={() => change(false)}>
        إزالة الخدمة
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
