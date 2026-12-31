<script lang="ts">
  import { t } from './language';
  import Kind from './Kind.svelte';
  import {
    api,
    type About,
    type Found,
    type Language,
    type Overlay,
    type Service,
    type Status,
  } from './api';

  interface Props {
    about: About;
    status: Status | null;
    oneditroute: () => void;
    onservice: () => void;
    onquit: () => void;
    /** Asks for the new state right away. */
    onchange: () => void;
    /** Faults have other names from now on. */
    onrename: () => void;
  }
  let {
    about = $bindable(),
    status,
    oneditroute,
    onservice,
    onquit,
    onchange,
    onrename,
  }: Props = $props();

  const overlays: [Overlay, string][] = [
    ['always', t('دائمًا', 'Always')],
    ['trouble', t('عند المشكلة', 'On problems')],
    ['never', t('مخفية', 'Hidden')],
  ];

  // Whoever cannot read the page still finds their own.
  const languages: [Language, string][] = [
    ['arabic', 'العربية'],
    ['english', 'English'],
  ];

  const services: Record<Service, string> = {
    missing: t(
      'اختيارية، وغير مثبّتة. تكشف خادم اللعبة وتوقفات حزمها.',
      'Optional and not installed. Shows the game server and stalls in its packets.',
    ),
    outdated: t(
      'مثبّتة من إصدار آخر، وتحتاج تحديثًا.',
      'Installed from a different version and needs an update.',
    ),
    installed: t('مثبّتة، وتعمل أثناء اللعب فقط.', 'Installed, and runs only during play.'),
  };

  const play = $derived(status?.play);

  let panel: HTMLElement;
  let copied = $state<'' | 'copied' | 'failed'>('');
  let listening = $state(false);
  let refused = $state(false);
  let service = $state<Service | null>(null);
  let looking = $state(false);
  let found = $state<Found | null>(null);
  const update = $derived(status?.update);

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

  async function look() {
    looking = true;
    found = await api.lookForUpdates().catch(() => 'no_answer' as const);
    looking = false;
    onchange();
  }

  function takeUpdate() {
    api.update();
    setTimeout(onchange, 100);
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
    found = null;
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
  {t('الإعدادات', 'Settings')}
</button>

<div id="settings" popover bind:this={panel} ontoggle={toggled}>
  <h2 id="playing">{t('أثناء اللعب', 'During play')}</h2>
  <p>
    {t('يبدأ وضع المباراة وحده مع', 'Match mode starts automatically with')} <bdi>Overwatch</bdi>
    {t(
      'ومع الألعاب التالية، وينتهي عند إغلاق اللعبة.',
      'and the games below, and ends when you close the game.',
    )}
  </p>
  <p class="games" dir="ltr">{about.games.join(' · ')}</p>
  <label class="switch row">
    <span>
      {t('النافذة والمفتاح مع هذه الألعاب أيضًا', 'Use the overlay and hotkey in these games too')}
      <small>
        {t(
          'بدونهما يُقاس الإنترنت فقط ولا يظهر شيء فوق اللعبة. هذا أسلم مع ألعاب حمايتها متشددة، مثل',
          "When off, only the internet is measured and nothing appears over the game. That's safer with games that have strict anti-cheat, such as",
        )}
        <bdi>Valorant</bdi>
        {t('و', 'and ')}<bdi>Call of Duty</bdi>{t(
          '. لم تُجرَّب أي منها بعد.',
          '. None of them has been tested yet.',
        )}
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
      {t('النافذة الصغيرة فوق اللعبة', 'In-game overlay')}
      <small>
        {t(
          'تعرض زمن الاستجابة ومكان المشكلة، ولا تعترض الفأرة.',
          'Shows latency and where the problem is. Clicks pass through it.',
        )}
      </small>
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
        {t('اسحبها الآن إلى المكان المناسب', 'Drag it where you want it')}
        <small>
          {t(
            'يُحفظ المكان وحده. اضغط هنا عندما تنتهي.',
            "The position is saved automatically. Click here when you're done.",
          )}
        </small>
      </span>
      <b>{t('تم', 'Done')}</b>
    {:else}
      <span>{t('تغيير مكان النافذة الصغيرة', 'Move the overlay')}</span>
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
      {t('مفتاح «شعرتُ بتأخّر»', '“I felt lag” hotkey')}
      <small aria-live="polite">
        {#if refused}
          {t(
            'هذا المفتاح قد تحتاجه في اللعب. اختر من',
            'The game may need this key. Choose one from',
          )} <bdi>F1</bdi>
          {t('إلى', 'to')} <bdi>F11</bdi>{t('، أو مثل', ', or one such as')}
          <bdi>Insert</bdi>
          {t('و', 'or ')}<bdi>Home</bdi>.
        {:else if listening}
          {t('اضغط المفتاح الجديد، أو', 'Press the new key, or')} <bdi>Esc</bdi>
          {t('للإلغاء.', 'to cancel.')}
        {:else}
          {t(
            'يسجّل اللحظة واللعبة أمامك، ثم يبحث عن سببها.',
            'Marks the moment while you play, then looks for the cause.',
          )}
        {/if}
      </small>
    </span>
    <kbd class={{ listening }}>{listening ? '…' : play?.key}</kbd>
  </button>
  <button type="button" class="row" onclick={() => leave(onservice)}>
    <span>
      {t('خدمة توقيت الحزم', 'Packet timing service')}
      <small>{service ? services[service] : '…'}</small>
    </span>
  </button>

  <h2>{t('الاتصال', 'Connection')}</h2>
  <div class="row still">
    <span id="line">
      {t('نوع الاتصال', 'Connection type')}
      <small>
        {t(
          'يحدد تسمية العطل، وما ينبغي فحصه أولًا.',
          'Determines what faults are called and what to check first.',
        )}
      </small>
    </span>
  </div>
  {#if status}
    <div class="kind"><Kind line={status.line} labelledby="line" onchange={onrename} /></div>
  {/if}
  <button type="button" class="row" onclick={() => leave(oneditroute)} disabled={!status}>
    <span>
      {t('تعديل المسار', 'Edit the route')}
      <small>{t('أسماء الأجهزة وأدوارها.', 'Names and roles of the devices.')}</small>
    </span>
  </button>

  <h2>{t('البرنامج', 'App')}</h2>
  <div class="row still"><span id="language">{t('اللغة', 'Language')}</span></div>
  <div class="choice" role="radiogroup" aria-labelledby="language">
    {#each languages as [id, name] (id)}
      <label>
        <input
          type="radio"
          name="language"
          checked={about.language === id}
          onchange={() => api.setLanguage(id).then(() => location.reload())}
        />
        <bdi lang={id === 'arabic' ? 'ar' : 'en'}>{name}</bdi>
      </label>
    {/each}
  </div>
  <label class="switch row">
    <span>
      {t('التشغيل مع ويندوز', 'Start with Windows')}
      <small>
        {t(
          'يبدأ القياس بجانب الساعة دون فتح النافذة.',
          'Monitoring starts in the system tray, without opening the window.',
        )}
      </small>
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
  <button
    type="button"
    class="row"
    onclick={() => leave(() => api.simulate('cable_weak'))}
    disabled={!status || status.simulation !== null}
  >
    <span>
      {t('محاكاة الأعطال', 'Simulate faults')}
      <small>
        {t(
          'أعطال وهمية لتعرف كيف يبدو كل عطل. لا تدخل سجلك.',
          'Simulated faults that show what each one looks like. They stay out of your history.',
        )}
      </small>
    </span>
  </button>
  <button type="button" class="row" onclick={copyReport}>
    <span>
      {copied === 'copied'
        ? t('نُسخت المعلومات', 'Copied')
        : copied === 'failed'
          ? t('تعذّر النسخ', "Couldn't copy")
          : t('نسخ معلومات الفحص', 'Copy diagnostic information')}
      <small>
        {t(
          'نص تلصقه لمن يساعدك في حل المشكلة.',
          'Text to paste for someone helping you with a problem.',
        )}
      </small>
    </span>
  </button>
  <button type="button" class="row" onclick={() => leave(() => api.openSite('report'))}>
    <span>
      {t('الإبلاغ عن تشخيص خاطئ', 'Report a wrong diagnosis')}
      <small>
        {t(
          'يفتح نموذجًا على GitHub في المتصفح. ما تكتبه فيه يراه الجميع.',
          'Opens a form on GitHub in your browser. What you write there is public.',
        )}
      </small>
    </span>
  </button>
  <button type="button" class="row" onclick={() => leave(onquit)}>
    <span>
      {t('إنهاء البرنامج', 'Quit')}
      <small>
        {t('يتوقف القياس حتى تفتحه من جديد.', 'Monitoring stops until you open the app again.')}
      </small>
    </span>
  </button>

  <h2>{t('الإصدار', 'Version')} <bdi>{about.version}</bdi></h2>
  <label class="switch row">
    <span>
      {t('إخباري بالإصدارات الجديدة', 'Tell me about new versions')}
      <small>
        {t(
          'يسأل GitHub مرة في اليوم، ولا يرسل شيئًا عنك. لا يُنزَّل شيء إلا إذا ضغطت «تحديث».',
          'Checks GitHub once a day and sends nothing about you. Nothing is downloaded until you click Update.',
        )}
      </small>
    </span>
    <input
      type="checkbox"
      role="switch"
      checked={update?.wanted ?? true}
      disabled={!update}
      onchange={(e) => api.wantUpdates(e.currentTarget.checked).then(onchange)}
    />
  </label>
  {#if update?.version}
    <button
      type="button"
      class="row"
      disabled={!!status?.game || status?.mode === 'match'}
      onclick={() => leave(takeUpdate)}
    >
      <span>
        {t('التحديث إلى', 'Update to')} <bdi>{update.version}</bdi>
        <small>
          {status?.game || status?.mode === 'match'
            ? t('متاح بعد انتهاء اللعب.', 'Available after you finish playing.')
            : t('يُثبَّت ثم يُفتح البرنامج وحده.', 'Installs it and reopens the app.')}
        </small>
      </span>
    </button>
  {:else}
    <button type="button" class="row" onclick={look} disabled={looking}>
      <span>
        {t('البحث عن إصدار جديد', 'Check for a new version')}
        <small aria-live="polite">
          {#if looking}
            {t('جارٍ البحث…', 'Checking…')}
          {:else if found === 'nothing'}
            {t('لديك أحدث إصدار.', 'You have the latest version.')}
          {:else if found === 'no_answer'}
            {t('لا يرد GitHub الآن. حاول لاحقًا.', "GitHub isn't responding. Try again later.")}
          {:else}
            {t(
              'يبحث الآن بدل انتظار الفحص اليومي.',
              'Checks now instead of waiting for the daily check.',
            )}
          {/if}
        </small>
      </span>
    </button>
  {/if}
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
    inset-block: 4.5rem auto;
    inset-inline: auto 2rem;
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
      inset-block: calc(anchor(bottom) + 0.5rem) auto;
      inset-inline: auto anchor(end);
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
  .kind {
    margin: 0 0.75rem 0.4rem;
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
