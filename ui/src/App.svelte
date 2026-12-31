<script lang="ts">
  import { t } from './lib/language';
  import { onMount, tick } from 'svelte';
  import { api, type About, type EventRow, type Review, type Status } from './lib/api';
  import Advice from './lib/Advice.svelte';
  import Closing from './lib/Closing.svelte';
  import Confidence from './lib/Confidence.svelte';
  import Events from './lib/Events.svelte';
  import Felt from './lib/Felt.svelte';
  import { clock, duration } from './lib/format';
  import Kind from './lib/Kind.svelte';
  import Mark from './lib/Mark.svelte';
  import Match from './lib/Match.svelte';
  import Path from './lib/Path.svelte';
  import RouteSetup from './lib/RouteSetup.svelte';
  import Search from './lib/Search.svelte';
  import Service from './lib/Service.svelte';
  import Settings from './lib/Settings.svelte';
  import Simulation from './lib/Simulation.svelte';
  import Targets from './lib/Targets.svelte';
  import Timeline from './lib/Timeline.svelte';
  import Update from './lib/Update.svelte';
  import Verdict from './lib/Verdict.svelte';

  let status = $state<Status | null>(null);
  let about = $state<About | null>(null);
  let rows = $state<EventRow[]>([]);
  let reviews = $state.raw<Review[]>([]);
  let missed = $state(0);
  let editing = $state(false);
  /** The user wants to confirm the route another time. */
  let postponed = $state(false);
  let closing: Closing;
  let service: Service;
  let timeline: Timeline | undefined = $state();
  let match: Match | undefined = $state();

  /** Changes only when another route is found, not with every new measurement. */
  const routeKey = $derived(status?.route?.hops.map((h) => h.address).join());
  const setup = $derived(status !== null && (editing || !(status.settled || postponed)));
  const found = $derived(status?.route?.hops.some((h) => h.address !== null) ?? false);
  const outage = $derived(
    status?.state === 'disconnected' ||
      (status?.state === 'problem' &&
        status.finding?.kind === 'outage' &&
        !status.finding.restless),
  );
  /** Why nothing is known about the game server, although the game runs. */
  const unheard = $derived.by((): [string, string] | null => {
    switch (status?.listening.state) {
      case 'missing':
        return [
          t(
            'الطريق إلى خادم اللعبة لا يُقاس بدون خدمة توقيت الحزم.',
            "The route to the game server isn't measured without the packet timing service.",
          ),
          t('ما هي؟', "What's that?"),
        ];
      case 'outdated':
        return [
          t(
            'خدمة توقيت الحزم من إصدار آخر، فلا يُقاس الطريق إلى خادم اللعبة.',
            "The packet timing service is from a different version, so the route to the game server isn't measured.",
          ),
          t('تحديث الخدمة', 'Update the service'),
        ];
      case 'fails':
        return [
          t(
            `خدمة توقيت الحزم لا تعمل الآن، والمحاولة مستمرة. رقم الخطأ من ويندوز: ${status.listening.error}.`,
            `The packet timing service isn't working, but the app keeps trying. Windows error code: ${status.listening.error}.`,
          ),
          t('عن الخدمة', 'About the service'),
        ];
      default:
        return null;
    }
  });
  /** Nobody wants to hear of it during play, and what is being pretended has no versions. */
  const update = $derived.by(() => {
    if (!status || status.simulation || status.game || status.mode === 'match') return null;
    const { version, wanted, hidden, step } = status.update;
    return version && ((wanted && !hidden) || step.state !== 'idle') ? status.update : null;
  });
  /** What was measured last says nothing about now. */
  const lost = $derived(missed > 3);

  async function refresh() {
    try {
      const next = await api.status();
      missed = next ? 0 : missed + 1;
      if (!next) return;
      const changed =
        next.headline.title !== status?.headline.title || next.moment?.at !== status?.moment?.at;
      const played = playing(next) !== playing(status) || next.moment?.at !== status?.moment?.at;
      if (next.simulation?.scenario !== status?.simulation?.scenario) {
        editing = postponed = false;
      }
      status = next;
      // Otherwise the list would contradict the headline until its next turn.
      if (changed) await refreshEvents();
      if (played || !reviewed) await refreshReviews();
    } catch {
      missed += 1;
    }
  }

  async function refreshEvents() {
    rows = await api.events().catch(() => rows);
  }

  /** What runs: a simulation, the game, and a match. */
  const playing = (s: Status | null) =>
    [s?.simulation === null, s?.game?.since, s?.server?.address].join();
  let reviewed = false;

  async function refreshReviews() {
    const found = await api.reviews().catch(() => null);
    reviewed = found !== null;
    if (found) reviews = found;
  }

  const MINUTE = 60_000;

  /** The start of the last match whose review was asked for. */
  let seen = $state(0);
  /** What was just played. */
  const ended = $derived.by(() => {
    const last = reviews[0];
    if (!last || last.end === null || last.start === seen || !status) return null;
    return status.at - last.end < 20 * MINUTE ? last : null;
  });

  /** Shows something that has happened in the timeline, with some time around it. */
  function openEvent({ at, start, end }: EventRow) {
    const long = (end ?? status!.at) - start;
    const around = Math.max(5 * MINUTE - long / 2, long * 0.75);
    timeline?.open(at, { from: start - around, to: start + long + around });
  }

  function openLag(at: number, match: Review) {
    const end = match.end ?? status!.at;
    const around = (end - match.start) / 20;
    timeline?.open(at, { from: match.start - around, to: end + around });
  }

  /** Another kind of line gives other names to the faults, and to the scenarios. */
  async function renamed() {
    await Promise.all([refresh(), refreshEvents(), refreshReviews()]);
    about = await api.about();
  }

  async function editRoute() {
    if (!status?.route) await api.trace();
    await refresh();
    editing = true;
  }

  function leaveSetup() {
    editing = false;
    postponed = true;
    refresh();
  }

  onMount(() => {
    refresh().then(tick).finally(api.ready);
    api.about().then((a) => (about = a));
    const explaining = api.onClosing(() => closing.show());

    const unlessHidden = (work: () => void) => () => document.hidden || work();
    const fast = setInterval(unlessHidden(refresh), 1000);
    const slow = setInterval(unlessHidden(refreshEvents), 5000);
    const slower = setInterval(unlessHidden(refreshReviews), 30_000);
    const back = unlessHidden(() => {
      refresh();
      refreshEvents();
      refreshReviews();
    });
    document.addEventListener('visibilitychange', back);
    return () => {
      clearInterval(fast);
      clearInterval(slow);
      clearInterval(slower);
      document.removeEventListener('visibilitychange', back);
      explaining.then((stop) => stop());
    };
  });
</script>

{#if status?.simulation && about}
  <Simulation simulation={status.simulation} scenarios={about.scenarios} onchange={refresh} />
{/if}

<main>
  <div class={['stage', { outage: outage && !setup && !lost }]}>
    <header>
      <p class="question">
        {setup && !lost ? '' : t('كيف حال الإنترنت الآن؟', "How's the internet right now?")}
      </p>
      {#if status?.mode === 'match' && !setup && !lost}
        <Felt {status} onmark={() => api.mark().then(refresh)} />
      {/if}
      {#if status && !status.simulation && !setup && !lost}
        <label class="switch">
          <input
            type="checkbox"
            role="switch"
            checked={status.mode === 'match'}
            onchange={(e) => api.setMatchMode(e.currentTarget.checked)}
          />
          <span>
            {t('وضع المباراة', 'Match mode')}
            {#if status.game}<small>
                <bdi>{status.game.name}</bdi>
                {t('تعمل الآن', 'is running')}
              </small>{/if}
          </span>
        </label>
      {/if}
      {#if about}
        <Settings
          bind:about
          {status}
          oneditroute={editRoute}
          onservice={() => service.show()}
          onquit={api.quit}
          onchange={refresh}
          onrename={renamed}
        />
      {/if}
    </header>

    {#if lost}
      <Verdict tone="doubt" title={t('القياس لا يرد', "Monitoring isn't responding")}>
        <p>
          {t(
            'لذلك لا أعرف حال الإنترنت الآن. أنهِ البرنامج من الإعدادات وافتحه من جديد.',
            'The current state of the internet is unknown. Quit the app in Settings and open it again.',
          )}
        </p>
      </Verdict>
    {:else if !status}
      <div class="late"><Verdict tone="waiting" title={t('جارٍ التشغيل', 'Starting')} /></div>
    {:else if setup}
      {const later = $derived(editing ? t('إلغاء', 'Cancel') : t('ليس الآن', 'Not now'))}
      {#if found && status.route}
        {#key routeKey}
          <RouteSetup
            hops={status.route.hops}
            stations={status.stations}
            tracing={status.tracing}
            confirmed={status.route_confirmed}
            {later}
            onsave={leaveSetup}
            onlater={leaveSetup}
          >
            <div class="line">
              <span id="kind">
                {t('كيف يصل الإنترنت إلى بيتك؟', 'How does the internet reach your home?')}
              </span>
              <Kind line={status.line} labelledby="kind" onchange={renamed} />
            </div>
            {#if about && !status.route_confirmed}
              <label class="switch start">
                <input
                  type="checkbox"
                  role="switch"
                  checked={about.starts_with_windows}
                  onchange={async (e) => {
                    const starts = await api.startWithWindows(e.currentTarget.checked);
                    if (about) about.starts_with_windows = starts;
                  }}
                />
                {t(
                  'شغّل البرنامج مع ويندوز، حتى لا يفوته شيء',
                  "Start the app with Windows so it doesn't miss anything",
                )}
              </label>
            {/if}
          </RouteSetup>
        {/key}
      {:else}
        <Search
          searching={status.tracing || !status.route}
          link={status.link.state}
          {later}
          onlater={leaveSetup}
        />
      {/if}
    {:else}
      <Verdict tone={status.headline.tone} title={status.headline.title}>
        {#if status.finding}
          <p class="meta">
            {#if status.headline.level}<Confidence level={status.headline.level} />{/if}
            {#if status.state === 'settling' && status.finding.until}
              <span>
                {t('استمرت', 'Lasted')}
                {duration(status.finding.until - status.finding.since, true)}
              </span>
            {:else}
              <span class={{ long: outage }}>
                {t('منذ', 'For')}
                {duration(status.at - status.finding.since, true)}
              </span>
            {/if}
            <span>{t('بدأت', 'Started at')} {clock(status.finding.since)}</span>
          </p>
        {/if}
        {#each status.headline.details as line}<p>{line}</p>{/each}
        {#if status.storage_error}
          <p class="warn">
            <Mark tone="doubt" size={18} />{t(
              'القياسات لا تُحفظ على القرص:',
              "Measurements aren't being saved to disk:",
            )}
            <bdi>{status.storage_error}</bdi>
          </p>
        {/if}
      </Verdict>

      <Path legs={status.legs} />
      {#if status.advice}<Advice advice={status.advice} />{/if}
      {#if update}<Update {update} onchange={refresh} />{/if}
      {#if !status.route_confirmed}
        <p class="aside">
          {t(
            'لم تؤكد المسار بعد، فالأسماء والأدوار تخمين.',
            "You haven't confirmed the route yet, so the names and roles are guesses.",
          )}
          <button type="button" onclick={() => (editing = true)}>
            {t('تأكيد المسار', 'Confirm the route')}
          </button>
        </p>
      {/if}
      {#if status?.listening.state === 'unsupported'}
        <p class="aside">
          <span>
            {t('مع', 'With')} <bdi>{status.game?.name}</bdi>
            {t(
              'يُقاس الإنترنت وحده، لا الطريق إلى خادم اللعبة.',
              'only the internet is measured, not the route to the game server.',
            )}
            {#if !status.play.others}
              {t(
                'النافذة الصغيرة ومفتاح التأخّر متوقفان معها، ويمكنك تفعيلهما من الإعدادات.',
                'The overlay and the lag hotkey are off for it. You can turn them on in Settings.',
              )}
            {/if}
          </span>
        </p>
      {:else if unheard}
        <p class="aside">
          {unheard[0]}
          <button type="button" onclick={() => service.show()}>{unheard[1]}</button>
        </p>
      {/if}
      {#if ended}
        <p class="aside">
          <span>
            {ended.whole_session
              ? t('انتهى اللعب', 'Session ended')
              : t('انتهت المباراة', 'The match is over')}:
            <b>{ended.conclusion}</b>
          </span>
          <button type="button" onclick={() => ((seen = ended.start), match?.show())}>
            {t('التحليل', 'Review')}
          </button>
        </p>
      {/if}
    {/if}
  </div>

  {#if status && !setup && !lost}
    <div class="more">
      {#key status.simulation === null}
        <Timeline
          bind:this={timeline}
          now={status.at}
          revision={status.simulation?.scenario}
          flagKey={status.play.key}
        />
      {/key}
      <Match bind:this={match} {reviews} now={status.at} onopen={openLag} />
      <Events {rows} now={status.at} onopen={openEvent} />
      <Targets {status} />
    </div>
  {/if}
</main>

<Closing bind:this={closing} />
<Service bind:this={service} />

<style>
  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.75rem;
    margin-block-start: 1rem;
  }
  :global(:root) {
    /* The content keeps its width, the fields behind it reach the edges of the window. */
    --side: max(2.25rem, (100vw - 60rem) / 2);
  }
  .stage {
    padding: 1.25rem var(--side) 1.75rem;
    transition: background-color 160ms ease-out;
  }
  .outage {
    background: var(--alarm);
  }
  .more {
    display: grid;
    /* The drawings are as wide as there is room for, and must not claim more when it shrinks. */
    grid-template-columns: minmax(0, 1fr);
    gap: 2.25rem;
    padding: 1.5rem var(--side) 2.5rem;
    border-block-start: 1px solid var(--line);
  }
  header {
    display: flex;
    align-items: center;
    gap: 1.5rem;
    min-height: 2.5rem;
  }
  header small {
    display: block;
    color: var(--muted);
    font-size: 0.8125rem;
    line-height: 1.2;
  }
  .question {
    margin: 0;
    margin-inline-end: auto;
    color: var(--muted);
    font-size: 1.25rem;
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    gap: 0 1.5rem;
    margin-block-end: 0.35rem !important;
    color: var(--muted);
  }
  /* How long it has been out is what matters most then. */
  .long {
    color: var(--text);
    font-weight: 600;
  }
  /* Usually the first numbers are there before anybody could read this. */
  .late {
    animation: appear 140ms 400ms ease-out backwards;
  }
  @keyframes appear {
    from {
      opacity: 0;
    }
  }
  .warn {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    color: var(--doubt);
  }
  .aside {
    display: flex;
    align-items: center;
    gap: 1rem;
    margin: 1.5rem 0 0;
    color: var(--muted);
  }
  .start {
    margin-block-start: 1.5rem;
  }
</style>
