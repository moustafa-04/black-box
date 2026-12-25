<script lang="ts">
  import { rightToLeft, t } from './language';
  import {
    api,
    type Flag,
    type Lane,
    type Period,
    type Point,
    type Span,
    type Timeline,
  } from './api';
  import { cubicOut } from 'svelte/easing';
  import { prefersReducedMotion, Tween } from 'svelte/motion';
  import { roundTop, ticks } from './axis';
  import { clock, day, hour, inline } from './format';
  import type { View } from './view.svelte';

  /**
   * What happened in a part of the time: the reply time, and below it a row for every place where
   * something can go wrong. Time goes on in the direction of the language.
   */
  let {
    view,
    label,
    live = false,
    revision = null,
    selected = null,
    onselect,
    onload,
  }: {
    view: View;
    label: string;
    /** New measurements arrive all the time. */
    live?: boolean;
    /** Changes when these are other records than before. */
    revision?: unknown;
    selected?: number | null;
    onselect: (at: number | null) => void;
    onload?: (data: Timeline) => void;
  } = $props();

  const FLAGS = 22;
  const PING = 96;
  const PLACES = FLAGS + PING + 34;
  const ROW = 24;
  const BAR = 12;
  const AXIS = 28;
  /** So close to a mark, in pixels, the pointer means the mark. */
  const NEAR = 8;
  /** Shorter pauses between two measurements are no gap. */
  const BRIDGE_MS = 15_000;
  /** It waves towards the past, so that the latest one is not cut off. */
  const FLAG = rightToLeft ? 'M0 0v16M0 1h9l-2 3.5 2 3.5h-9' : 'M0 0v16M0 1h-9l2 3.5 -2 3.5h9';
  const id = $props.id();

  let data = $state.raw<Timeline | null>(null);
  let failed = $state(false);
  let width = $state(0);
  let loadedAt = 0;
  let asked = 0;

  /** Finer steps than this nobody can see. */
  const step = $derived(Math.max(1_000, Math.round((view.length / Math.max(width, 200)) * 1.5)));

  async function load() {
    const time = ++asked;
    const { from, to } = view.follows
      ? { from: view.last - view.length, to: view.last }
      : view.goal;
    // Some more on both sides, so that there is something when it is moved.
    const more = (to - from) / 2;
    const found = await api
      .timeline(Math.floor(from - more), Math.ceil(Math.min(to + more, view.last)), step)
      .catch(() => null);
    if (time !== asked) return;
    failed = !found;
    if (!found) return;
    loadedAt = Date.now();
    data = found;
    const before = found.voids.find((v) => v.kind === 'before');
    if (before) view.first = before.end;
    onload?.(found);
  }

  $effect(() => {
    void [view.goal, step, revision];
    if (width === 0) return;
    const wait = setTimeout(load, loadedAt ? 90 : 0);
    return () => clearTimeout(wait);
  });

  $effect(() => {
    if (!live) return;
    const timer = setInterval(() => {
      const old = Math.max(2_000, Math.min(data?.step_ms ?? 0, 30_000));
      if (document.hidden || !(view.follows || failed)) return;
      if (Date.now() - loadedAt >= old) load();
    }, 1_000);
    return () => clearInterval(timer);
  });

  // ---- where everything is ---------------------------------------------------------------------

  const scale = $derived(width / (view.to - view.from));
  const x = (at: number) => (rightToLeft ? view.to - at : at - view.from) * scale;
  const timeAt = (px: number) => (rightToLeft ? view.to - px / scale : view.from + px / scale);
  /** How much later it is so many pixels further to the right. */
  const later = (px: number) => (rightToLeft ? -px : px) / scale;
  const end = (period: Period) => period.end ?? view.last;
  const visible = (from: number, to: number) => to >= view.from && from <= view.to;

  const rows = $derived(data?.rows ?? []);
  const height = $derived(PLACES + ROW * (rows.length + 1) + 6);
  const playing = $derived(PLACES + ROW * rows.length + 6);

  const top = $derived.by(() => {
    if (!data) return 60;
    const usual = data.usual_ms ?? 0;
    let highest = usual * 1.25;
    for (const p of data.points) {
      if (visible(p.at, p.at + data.step_ms))
        highest = Math.max(highest, p.ms ?? 0, p.high_ms ?? 0);
    }
    // One bad moment must not flatten everything else.
    return roundTop(Math.min(highest * 1.1, Math.max(250, usual * 5)));
  });
  const growing = Tween.of(() => top, {
    duration: () => (prefersReducedMotion.current ? 0 : 160),
    easing: cubicOut,
  });
  const y = (ms: number) => FLAGS + PING * (1 - Math.min(ms / growing.current, 1.1));

  /** The stretches without a break. */
  const stretches = $derived.by(() => {
    const found: (Point & { ms: number })[][] = [];
    if (!data) return found;
    const bridge = Math.max(BRIDGE_MS, data.step_ms * 1.5);
    let last: Point | null = null;
    for (const p of data.points) {
      const broken = p.lost === p.sent;
      if (p.ms !== null && !broken) {
        if (last && p.at - last.at <= bridge) found.at(-1)!.push(p as Point & { ms: number });
        else found.push([p as Point & { ms: number }]);
        last = p;
      } else if (broken) {
        last = null;
      }
    }
    return found;
  });
  /** The value of a step belongs to its middle. */
  const middle = (p: Point) => Math.min(p.at + (data?.step_ms ?? 0) / 2, view.last);
  const point = (at: number, ms: number) => `${x(at).toFixed(1)} ${y(ms).toFixed(1)}`;
  const line = $derived(
    stretches
      .map((s) => `M${s.map((p) => point(middle(p), p.ms)).join('L')}${s.length === 1 ? 'h0' : ''}`)
      .join(''),
  );
  const band = $derived(
    stretches
      .filter((s) => s.length > 1)
      .map((s) => {
        const high = s.map((p) => point(middle(p), p.high_ms ?? p.ms));
        const low = s.map((p) => point(middle(p), p.ms)).reverse();
        return `M${[...high, ...low].join('L')}Z`;
      })
      .join(''),
  );

  const axis = $derived(width ? ticks(view.from, view.to, width, view.last) : []);
  /** Rows with trouble in what can be seen. */
  const troubled = $derived(
    new Set(data?.spans.filter((s) => visible(s.start, end(s))).flatMap((s) => s.lanes)),
  );

  /** Those that would cover each other stand together. */
  const flags = $derived.by(() => {
    const groups: { at: number; count: number }[] = [];
    let first = -Infinity;
    for (const { at } of data?.flags ?? []) {
      if (!visible(at, at)) continue;
      const last = groups.at(-1);
      if (last && (at - first) * scale < 26) {
        last.count += 1;
        last.at = (first + at) / 2;
      } else {
        groups.push({ at, count: 1 });
        first = at;
      }
    }
    return groups;
  });

  /** A bar that can always be seen. */
  function bar(period: Period, least: number) {
    const start = x(period.start);
    const wide = Math.max(Math.abs(x(end(period)) - start), least);
    return { x: rightToLeft ? start - wide : start, width: wide };
  }
  const rowOf = (lane: Lane) => PLACES + ROW * rows.findIndex((r) => r.lane === lane);

  // ---- what is there ---------------------------------------------------------------------------

  interface Found {
    at: number;
    ping: Point | null;
    spans: Span[];
    flags: Flag[];
    empty: string | null;
    played: boolean;
  }

  function find(at: number): Found {
    const near = NEAR / scale;
    const touches = (p: Period) => at >= p.start - near && at <= end(p) + near;
    const within = (p: Period) => at >= p.start && at <= end(p);
    const reach = Math.max(BRIDGE_MS, data!.step_ms);
    let ping: Point | null = null;
    for (const p of data!.points) {
      // Something came back, but nothing that tells how long it usually takes.
      if (p.ms === null && p.lost < p.sent) continue;
      if (!ping || Math.abs(middle(p) - at) < Math.abs(middle(ping) - at)) ping = p;
    }
    if (ping && Math.abs(middle(ping) - at) > reach) ping = null;
    return {
      at,
      ping,
      spans: data!.spans.filter(touches),
      flags: data!.flags.filter((f) => Math.abs(f.at - at) <= near),
      empty: data!.voids.find(within)?.text ?? null,
      played: [...data!.games, ...data!.matches].some(within),
    };
  }

  /** The moment that is meant by a place in the chart. */
  function meant(at: number, down: number | null): number {
    const { spans, flags } = find(at);
    const away = (f: Flag) => Math.abs(f.at - at);
    // A flag waves to the side.
    const waving = down !== null && down < FLAGS;
    const meantFlags = waving ? data!.flags.filter((f) => away(f) * scale < 28) : flags;
    const flag = meantFlags.toSorted((a, b) => away(a) - away(b))[0];
    const lane = down === null ? undefined : rows[Math.floor((down - PLACES) / ROW)]?.lane;
    const span = spans.find((s) => lane && s.lanes.includes(lane)) ?? spans[0];
    if (flag && !(span && lane && span.lanes.includes(lane) && !flag.lanes.includes(lane))) {
      return flag.at;
    }
    if (!span) return at;
    const long = (end(span) - span.start) * scale >= 2 * NEAR;
    // Of several, the first one. The next ones are a step away.
    return long && span.count === 1
      ? Math.max(span.start, Math.min(at, end(span)))
      : span.start + Math.min(500, (end(span) - span.start) / 2);
  }

  const finely = $derived((data?.step_ms ?? 0) < 60_000);
  const time = (at: number) => {
    const name = day(at, view.last, true);
    return `${finely ? clock(at) : hour(at)}${name === t('اليوم', 'Today') ? '' : `${t('،', ',')} ${name}`}`;
  };
  function reply(p: Point): string {
    if (p.lost === p.sent) return t('لم يرجع أي رد', 'No reply came back');
    const ping =
      p.ms === null ? '' : t(`زمن الاستجابة ${inline(p.ms)}`, `Reply time ${inline(p.ms)}`);
    const most = p.high_ms !== null && p.ms !== null && p.high_ms > p.ms + 5;
    const high = most
      ? t(
          `، ووصل إلى ${inline(p.worst_ms ?? p.high_ms!)}`,
          `, up to ${inline(p.worst_ms ?? p.high_ms!)}`,
        )
      : '';
    return p.lost
      ? t(
          `${ping}${high}، وضاع ${p.lost} من ${p.sent}`,
          `${ping}${high}, ${p.lost} of ${p.sent} lost`,
        )
      : `${ping}${high}`;
  }
  function words(found: Found): string[] {
    const texts = [...new Set([...found.flags, ...found.spans].map((it) => it.text))];
    const said = texts.slice(0, 3);
    if (texts.length > 3)
      said.push(t('وغيرها. كبّر لتراها كلها.', 'And more. Zoom in to see all of it.'));
    if (found.empty) said.push(found.empty);
    else if (found.ping) said.push(reply(found.ping));
    if (found.played) said.push(t('أثناء اللعب', 'During play'));
    return said;
  }

  // ---- pointer and keys ------------------------------------------------------------------------

  const choose = (at: number, down: number | null) => onselect(Math.round(meant(at, down)));

  /** Where the pointer or the keyboard is. */
  let cursor = $state<number | null>(null);
  let byKey = $state(false);
  let hint = $state(false);
  let drag = $state<{ from: number; moved: boolean } | null>(null);
  const here = $derived.by(() => {
    if (cursor === null || !data || drag?.moved) return null;
    // What it was set to by a key goes along with the latest time.
    const at = byKey ? Math.max(view.from, Math.min(cursor, view.to)) : cursor;
    return view.includes(at) ? find(at) : null;
  });

  const place = (e: MouseEvent) => {
    const box = (e.currentTarget as HTMLElement).getBoundingClientRect();
    return { px: e.clientX - box.left, down: e.clientY - box.top };
  };

  function down(e: PointerEvent & { currentTarget: HTMLElement }) {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    drag = { from: e.clientX, moved: false };
  }
  function move(e: PointerEvent & { currentTarget: HTMLElement }) {
    byKey = false;
    cursor = timeAt(place(e).px);
    if (!drag) return;
    const by = e.clientX - drag.from;
    if (drag.moved || Math.abs(by) > 4) {
      drag = { from: e.clientX, moved: true };
      view.move(-later(by));
    }
  }
  function up(e: PointerEvent & { currentTarget: HTMLElement }) {
    if (!drag) return;
    const { moved } = drag;
    drag = null;
    if (moved || !data) return;
    const { px, down } = place(e);
    choose(timeAt(px), down);
  }

  let zoomed = false;
  let hiding: ReturnType<typeof setTimeout>;
  function wheel(plot: HTMLElement) {
    const turn = (e: WheelEvent) => {
      const sideways = e.shiftKey ? e.deltaY || e.deltaX : e.deltaX;
      if (e.ctrlKey) {
        e.preventDefault();
        zoomed = true;
        hint = false;
        const box = plot.getBoundingClientRect();
        // Two fingers on a touchpad arrive as many small turns of the wheel.
        const speed = Math.abs(e.deltaY) < 40 ? 0.012 : 0.0028;
        view.zoom(Math.exp(e.deltaY * speed), timeAt(e.clientX - box.left));
      } else if (Math.abs(sideways) > Math.abs(e.deltaY) || e.shiftKey) {
        e.preventDefault();
        view.move(later(sideways));
      } else if (!zoomed) {
        hint = true;
        clearTimeout(hiding);
        hiding = setTimeout(() => (hint = false), 1_600);
      }
    };
    plot.addEventListener('wheel', turn, { passive: false });
    return () => plot.removeEventListener('wheel', turn);
  }

  function key(e: KeyboardEvent) {
    if (!data) return;
    const small = Math.max(data.step_ms, 4 / scale);
    const by = e.shiftKey || e.ctrlKey ? small * 10 : small;
    const at = cursor ?? selected ?? view.to;
    const go = (to: number) => {
      cursor = Math.max(view.first, Math.min(to, view.last));
      byKey = true;
      if (cursor > view.to) view.move(cursor - view.to);
      if (cursor < view.from) view.move(cursor - view.from);
    };
    const keys: Record<string, () => void> = {
      ArrowLeft: () => go(rightToLeft ? at + by : at - by),
      ArrowRight: () => go(rightToLeft ? at - by : at + by),
      PageUp: () => go(at + view.length / 4),
      PageDown: () => go(at - view.length / 4),
      Home: () => go(view.from),
      End: () => go(view.to),
      '+': () => view.zoom(0.5, at),
      '=': () => view.zoom(0.5, at),
      '-': () => view.zoom(2, at),
      Enter: () => choose(at, null),
      ' ': () => choose(at, null),
      Escape: () => onselect(null),
    };
    const action = keys[e.key];
    if (!action) return;
    e.preventDefault();
    action();
  }
</script>

<div class="chart" style:height="{height + AXIS}px">
  <div class="labels" aria-hidden="true">
    <span class="lane" style:top="0" style:height="{FLAGS}px">{t('شعرتُ بتأخّر', 'I felt lag')}</span>
    <span class="caption" style:top="{FLAGS + 14}px">
      {t('الاستجابة', 'Reply time')} <bdi>(ms)</bdi>
    </span>
    <span class="unit" style:top="{FLAGS}px">{top}</span>
    <span class="unit" style:top="{FLAGS + PING / 2}px">{top / 2}</span>
    <span class="unit" style:top="{FLAGS + PING}px">0</span>
    <span class="caption" style:top="{PLACES - 24}px">
      {t('مكان العطل', 'Place of fault')}
    </span>
    {#each rows as row, i (row.lane)}
      <span
        class={['lane', { troubled: troubled.has(row.lane) }]}
        style:top="{PLACES + ROW * i}px"
        style:height="{ROW}px"
      >
        {row.name}
      </span>
    {/each}
    <span class="lane" style:top="{playing}px" style:height="{ROW}px">{t('اللعب', 'Play')}</span>
  </div>

  <div
    class={['plot', { moving: drag?.moved }]}
    bind:clientWidth={width}
    role="slider"
    tabindex="0"
    aria-label={label}
    aria-valuemin={view.from}
    aria-valuemax={view.to}
    aria-valuenow={cursor ?? selected ?? view.to}
    aria-valuetext={here ? `${time(here.at)}: ${words(here).join(t('، ', ', '))}` : undefined}
    onpointerdown={down}
    onpointermove={move}
    onpointerup={up}
    onpointercancel={() => (drag = null)}
    onpointerleave={() => (cursor = null)}
    ondblclick={(e) => view.zoom(1 / 3, timeAt(place(e).px))}
    onkeydown={key}
    onblur={() => byKey && (cursor = null)}
    {@attach wheel}
  >
    {#if data}
      <svg {width} {height} aria-hidden="true">
        <defs>
          <pattern id="{id}-empty" width="7" height="7" patternUnits="userSpaceOnUse">
            <path d="M-1 8 8 -1M-1 1 1 -1M6 8 8 6" class="stripe" />
          </pattern>
          <clipPath id="{id}-ping">
            <rect x="0" y={FLAGS - 2} {width} height={PING + 4} />
          </clipPath>
        </defs>

        {#each axis as tick (tick.at)}
          <line
            class={['grid', { midnight: tick.midnight }]}
            x1={x(tick.at)}
            x2={x(tick.at)}
            y1={FLAGS}
            y2={height}
          />
        {/each}
        {#each [0, 0.5, 1] as part}
          <line class="grid" x1="0" x2={width} y1={FLAGS + PING * part} y2={FLAGS + PING * part} />
        {/each}
        {#each rows as row, i (row.lane)}
          <line
            class="grid"
            x1="0"
            x2={width}
            y1={PLACES + ROW * (i + 0.5)}
            y2={PLACES + ROW * (i + 0.5)}
          />
        {/each}

        {#if data.usual_ms !== null}
          <line class="usual" x1="0" x2={width} y1={y(data.usual_ms)} y2={y(data.usual_ms)} />
        {/if}
        {#each data.voids as empty (empty.start)}
          {#if visible(empty.start, empty.end)}
            <rect class="cover" {...bar(empty, 1)} y={FLAGS} height={height - FLAGS} />
            <rect fill="url(#{id}-empty)" {...bar(empty, 1)} y={FLAGS} height={height - FLAGS} />
          {/if}
        {/each}

        <g clip-path="url(#{id}-ping)">
          <path class="band" d={band} />
          <path class="ping" d={line} />
        </g>

        {#each data.games as game (game.start)}
          {#if visible(game.start, end(game))}
            <rect
              class="game"
              {...bar(game, 3)}
              y={playing + (ROW - BAR) / 2}
              height={BAR}
              rx="3"
            />
          {/if}
        {/each}
        {#each data.matches as match (match.start)}
          {#if visible(match.start, end(match))}
            <rect
              class="match"
              {...bar(match, 3)}
              y={playing + (ROW - BAR) / 2 + 2}
              height={BAR - 4}
              rx="2"
            />
          {/if}
        {/each}

        {#each data.spans as span (span.start + span.text)}
          {#if visible(span.start, end(span))}
            {#each span.lanes as lane (lane)}
              <rect
                class={span.level === 'low' ? 'doubt' : 'bad'}
                {...bar(span, span.level === 'low' ? 6 : 4)}
                y={rowOf(lane) + (ROW - BAR) / 2}
                height={BAR}
                rx="2.5"
              />
            {/each}
          {/if}
        {/each}

        {#each flags as flag (flag.at)}
          <g class="flag" transform="translate({x(flag.at)} 4)">
            <path d={FLAG} />
            {#if flag.count > 1}<text
                x={rightToLeft ? 13 : -13}
                y="10"
                text-anchor={rightToLeft ? 'start' : 'end'}
              >
                {flag.count}
              </text>{/if}
          </g>
        {/each}

        {#if selected !== null && view.includes(selected)}
          {const around = $derived(bar({ start: selected - 30_000, end: selected + 30_000 }, 0))}
          {#if around.width > 12}
            <rect class="around" {...around} y={FLAGS} height={height - FLAGS} />
          {/if}
          <line class="chosen" x1={x(selected)} x2={x(selected)} y1={FLAGS - 2} y2={height} />
          <path class="handle" d="M{x(selected) - 6} {height}h12l-6 -7z" />
        {/if}
        {#if here}
          <line class="cursor" x1={x(here.at)} x2={x(here.at)} y1={FLAGS} y2={height} />
          {#if here.ping && here.ping.ms !== null && !here.empty}
            <circle class="dot" cx={x(middle(here.ping))} cy={y(here.ping.ms)} r="4.5" />
          {/if}
        {/if}
      </svg>

      {#each data.voids as empty (empty.start)}
        {const left = $derived(Math.max(0, Math.min(x(empty.start), x(empty.end))))}
        {const wide = $derived(Math.min(width, Math.max(x(empty.start), x(empty.end))) - left)}
        {#if visible(empty.start, empty.end) && wide > 112}
          <span
            class="empty"
            style:left="{left}px"
            style:width="{wide}px"
            style:top="{FLAGS + 34}px"
          >
            <span>
              {empty.kind === 'before'
                ? t('قبل بدء التسجيل', 'Before recording began')
                : t('لا توجد بيانات', 'No data')}
            </span>
          </span>
        {/if}
      {/each}
      {#each axis as tick (tick.at)}
        {const left = $derived(x(tick.at))}
        {const toEnd = $derived(rightToLeft ? left : width - left)}
        {#if toEnd > (view.follows && live ? 66 : 36) && toEnd < width - 36}
          <span
            class={['tick', { midnight: tick.midnight }]}
            style:left="{left}px"
            style:top="{height}px"
          >
            {tick.label}
          </span>
        {/if}
      {/each}
      {#if view.follows && live}
        <span class="tick now" style:top="{height}px">{t('الآن', 'Now')}</span>
      {/if}

      {#if here}
        {const left = $derived(x(here.at))}
        <div
          class={['tip', { flipped: left > width / 2 }]}
          style:left={left > width / 2 ? undefined : `${left + 14}px`}
          style:right={left > width / 2 ? `${width - left + 14}px` : undefined}
        >
          <strong>{time(here.at)}</strong>
          {#each words(here) as said}<span>{said}</span>{/each}
        </div>
      {/if}
      {#if hint}
        <p class="hint">
          {t('للتكبير:', 'To zoom:')} <bdi>Ctrl</bdi>
          {t('مع عجلة الفأرة', 'with the mouse wheel')}
        </p>
      {/if}
    {:else if failed}
      <p class="failed">
        {t(
          'تعذّرت قراءة السجل. سأحاول من جديد.',
          'The records could not be read. I will try again.',
        )}
      </p>
    {/if}
  </div>
</div>

<style>
  .chart {
    display: grid;
    grid-template-columns: 6.75rem minmax(0, 1fr);
    min-height: 20rem;
  }
  .labels {
    position: relative;
    color: var(--muted);
    font-size: 0.8125rem;
    line-height: 1.2;
  }
  .labels > * {
    position: absolute;
    white-space: nowrap;
  }
  .lane {
    display: flex;
    align-items: center;
    inset-inline: 0 0.5rem;
  }
  .troubled {
    color: var(--text);
  }
  .caption {
    color: var(--muted);
  }
  .unit {
    inset-inline-end: 0.6rem;
    font-size: 0.75rem;
    translate: 0 -50%;
  }

  .plot {
    position: relative;
    overflow: hidden;
    border-radius: 6px;
    cursor: crosshair;
    touch-action: pan-y;
  }
  .moving {
    cursor: grabbing;
  }
  svg {
    display: block;
    overflow: visible;
  }
  .grid {
    stroke: var(--line);
    shape-rendering: crispEdges;
  }
  .grid.midnight {
    stroke: var(--edge);
  }
  .cover {
    fill: var(--ground);
  }
  .stripe {
    stroke: var(--edge);
    stroke-width: 1;
    opacity: 0.55;
  }
  .ping {
    fill: none;
    stroke: var(--ping);
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .band {
    fill: var(--ping);
    opacity: 0.18;
  }
  .usual {
    stroke: var(--muted);
    stroke-dasharray: 5 5;
    opacity: 0.8;
  }
  .bad {
    fill: var(--bad);
    stroke: var(--ground);
    stroke-width: 1;
  }
  .doubt {
    fill: color-mix(in srgb, var(--doubt) 14%, var(--ground));
    stroke: var(--doubt);
    stroke-width: 1.5;
  }
  .game {
    fill: #ffffff0f;
    stroke: var(--edge);
  }
  .match {
    fill: #62707c;
  }
  .flag path {
    fill: none;
    stroke: var(--text);
    stroke-width: 1.75;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .flag text {
    fill: var(--text);
    font-size: 0.75rem;
    direction: ltr;
  }
  .around {
    fill: #ffffff14;
  }
  .chosen {
    stroke: var(--text);
    stroke-width: 2;
  }
  .handle {
    fill: var(--text);
  }
  .cursor {
    stroke: var(--muted);
    shape-rendering: crispEdges;
  }
  .dot {
    fill: var(--ping);
    stroke: var(--ground);
    stroke-width: 2;
  }

  .empty {
    position: absolute;
    display: grid;
    place-items: center;
    pointer-events: none;
    font-size: 0.8125rem;
  }
  .empty span {
    padding: 0.05rem 0.6rem;
    border-radius: 99px;
    color: var(--muted);
    background: var(--ground);
  }
  .tick {
    position: absolute;
    padding-block-start: 0.35rem;
    color: var(--muted);
    font-size: 0.75rem;
    white-space: nowrap;
    translate: -50% 0;
  }
  .tick.midnight {
    color: var(--text);
  }
  .now {
    inset-inline-end: 0;
    color: var(--text);
    translate: none;
  }
  .tip {
    position: absolute;
    top: 0.25rem;
    z-index: 1;
    display: grid;
    max-width: min(22rem, 46%);
    padding: 0.45rem 0.75rem 0.5rem;
    border: 1px solid var(--edge);
    border-radius: 8px;
    background: var(--raised);
    box-shadow: 0 6px 20px #0008;
    font-size: 0.8125rem;
    line-height: 1.5;
    pointer-events: none;
  }
  .tip strong {
    font-weight: 600;
  }
  .tip span {
    color: var(--muted);
  }
  .hint,
  .failed {
    position: absolute;
    inset-inline: 0;
    top: 3.4rem;
    width: fit-content;
    margin: 0 auto;
    padding: 0.35rem 0.9rem;
    border-radius: 99px;
    background: var(--raised);
    font-size: 0.875rem;
    pointer-events: none;
  }
</style>
