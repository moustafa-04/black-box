import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type Language = 'arabic' | 'english';

/** How the internet gets into this home. */
export type Line =
  'unknown' | 'fiber' | 'dsl' | 'coax' | 'mobile' | 'satellite' | 'radio' | 'cable';

export type Role = 'router' | 'middle' | 'provider' | 'internet' | 'game';
export type Level = 'low' | 'medium' | 'high';
export type Tone = 'good' | 'waiting' | 'doubt' | 'bad';
export type Condition = 'good' | 'bad' | 'doubt' | 'behind' | 'unknown';
export type Harm = 'cut' | 'loss' | 'delay';

export interface Quantity {
  amount: string;
  unit: string;
}

/** One link of the path and the device at its far end. */
export interface Leg {
  role: Role;
  name: string;
  condition: Condition;
  harm: Harm | null;
  says: string;
  value: Quantity | null;
  remark: string | null;
  trouble: boolean;
}

export interface Station {
  id: number;
  role: Role;
  name: string;
  address: string;
  figures: {
    sent: number;
    lost: number;
    last_us: number | null;
    median_us: number | null;
    jitter_us: number | null;
  };
  baseline_us: number | null;
  silent: boolean;
  down: boolean;
  /** It is only the last device before the game server that answers pings. */
  stand_in: boolean;
}

export interface Hop {
  ttl: number;
  address: string | null;
  rtt_us: number | null;
  answers_ping: boolean;
}

export interface Share {
  program: string;
  amount: number;
}

/** What this PC does. */
export interface Load {
  cpu_pct: number;
  /** The program that uses most of the processors, apart from the game. */
  busiest: Share | null;
  down_kbps: number;
  up_kbps: number;
  /** The program that uses most of the network. */
  heaviest: Share | null;
  /** Whether that was measured and not guessed. */
  exact: boolean;
}

/** What the game exchanges with its server. */
export interface Server {
  address: string;
  /** Packets during the last whole second. */
  received: number;
  sent: number;
  /** The longest wait for a packet during the last minute. */
  longest_gap_ms: number;
}

/** How it goes with the optional service that times the game's packets, while the game runs. */
export type Listening =
  | { state: 'off' | 'unsupported' | 'missing' | 'outdated' | 'works' }
  | { state: 'fails'; error: number };

/** Whether that service is there at all. */
export type Service = 'missing' | 'outdated' | 'installed';

/** When the small window over the game is there. */
export type Overlay = 'always' | 'trouble' | 'never';

export interface Status {
  at: number;
  mode: 'normal' | 'match';
  state:
    | 'waking'
    | 'collecting'
    | 'healthy'
    | 'settling'
    | 'uncertain'
    | 'problem'
    | 'disconnected'
    | 'ping_blocked'
    | 'sign_in';
  headline: {
    title: string;
    details: string[];
    tone: Tone;
    /** How sure the title is, where that is a question. */
    level: Level | null;
  };
  /** What can be done about what is wrong now. */
  advice: Advice | null;
  legs: Leg[];
  finding: {
    kind: 'dns' | 'delay' | 'large_loss' | 'stall' | 'loss' | 'outage';
    level: Level;
    since: number;
    /** When it stopped, if it did. */
    until: number | null;
    /** It stops and comes back again and again. */
    restless: boolean;
  } | null;
  stations: Station[];
  dns: { state: 'unchecked' } | { state: 'works'; rtt_us: number } | { state: 'fails' };
  link: {
    state: 'unknown' | 'up' | 'down' | 'no_gateway';
    medium: 'unknown' | 'ethernet' | 'wifi' | 'mobile' | 'dialed' | 'tunnel';
    gateway: string | null;
    speed_mbps: number | null;
  };
  route: { hops: Hop[]; complete: boolean } | null;
  tracing: boolean;
  route_confirmed: boolean;
  /** A route was confirmed before, on this network or another one. */
  settled: boolean;
  /** What the user says about it. */
  line: Line;
  storage_error: string | null;
  load: Load | null;
  /** The latest moment at which the user felt lag, unless that is long ago. */
  moment: { at: number } | null;
  /** Set while the game runs. */
  game: { name: string; main: boolean; since: number } | null;
  listening: Listening;
  /** Set while the game talks to a server and the service listens. */
  server: Server | null;
  play: {
    overlay: Overlay;
    /** The name of the key that marks a moment of lag. */
    key: string;
    /** The key and the small window are there for every game, not only for Overwatch. */
    others: boolean;
    /** The small window over the game can be dragged to another place. */
    moving: boolean;
  };
  update: Update;
  /** Set while everything above is only pretended. */
  simulation: { scenario: string; pretends: string; tour: boolean } | null;
}

/** A page of Windows that helps with a step. */
export type Page = 'network' | 'wifi' | 'tasks';

/** What can be done about a fault. The first step is the first to try. */
export interface Advice {
  title: string;
  steps: { text: string; why: string; opens: Page | null }[];
}

/** Times are Unix milliseconds. */
export interface EventRow {
  /** A fault, a moment at which the user felt lag, or a period without data. */
  kind: 'fault' | 'lag' | 'gap';
  /** The time to look at for this one and no other. */
  at: number;
  start: number;
  end: number | null;
  text: string;
  details: string[];
  level: Level | null;
}

/** A place where something can go wrong, and a row of the timeline. */
export type Lane =
  | 'pc'
  | 'pc_router'
  | 'router_middle'
  | 'middle_provider'
  | 'router_provider'
  | 'provider'
  | 'game'
  | 'dns';

/** One step of the timeline. */
export interface Point {
  at: number;
  /** The usual reply time, the one that 19 of 20 stay below, and the longest, where known. */
  ms: number | null;
  high_ms: number | null;
  worst_ms: number | null;
  sent: number;
  lost: number;
}

export interface Period {
  start: number;
  /** Null while it is going on. */
  end: number | null;
}

/** A fault, or several that cannot be shown apart. */
export interface Span extends Period {
  /** If there is more than one, it was in one of them. */
  lanes: Lane[];
  count: number;
  text: string;
  level: Level;
}

/** A moment at which the user felt lag. */
export interface Flag {
  at: number;
  lanes: Lane[];
  text: string;
  level: Level | null;
}

/** A time of which nothing can be said. */
export interface Void {
  start: number;
  end: number;
  kind: 'before' | 'off' | 'blocked';
  text: string;
}

export interface Timeline {
  from: number;
  to: number;
  step_ms: number;
  points: Point[];
  usual_ms: number | null;
  rows: { lane: Lane; name: string }[];
  spans: Span[];
  flags: Flag[];
  voids: Void[];
  /** When the game ran, and when it talked to a game server, as far as anybody listened. */
  games: Period[];
  matches: Period[];
}

/** Everything about one moment. */
export interface Look {
  at: number;
  title: string;
  tone: Tone;
  level: Level | null;
  details: string[];
  advice: Advice | null;
  /** The fault that it is about, or the time without data. */
  period: Period | null;
  from: number;
  to: number;
  devices: {
    name: string;
    role: Role;
    sent: number;
    lost: number;
    median_ms: number | null;
    worst_ms: number | null;
    /** Empty when only the summary of the minute is left. */
    pings: { at: number; ms: number | null; late: boolean }[];
  }[];
  /** How long the game waited for a packet in each second. */
  waits: { at: number; ms: number }[];
  /** What this PC did. */
  pc: string | null;
  previous: number | null;
  next: number | null;
}

/** One moment of lag in a match. */
export interface Lag extends Period {
  /** The time to look at. */
  at: number;
  /** The user pressed the key. Otherwise only the measurements tell of it. */
  felt: boolean;
  text: string;
  level: Level | null;
  counted: boolean;
}

/** What was wrong in a match. */
export interface Review extends Period {
  /** Nobody listened to the game, so this is about the whole time that it ran. */
  whole_session: boolean;
  conclusion: string;
  details: string[];
  /** What to do before the next one. */
  advice: Advice | null;
  tone: Tone;
  level: Level | null;
  /** Oldest first. */
  lags: Lag[];
}

export interface Choice {
  ttl: number | null;
  address: string;
  role: Role;
  name: string;
}

/** A newer version, and what becomes of it. */
export interface Update {
  /** The user wants to be told. */
  wanted: boolean;
  version: string | null;
  /** The user does not want to hear of this one again. */
  hidden: boolean;
  step:
    | { state: 'idle' | 'installing' }
    | { state: 'loading'; percent: number }
    | { state: 'failed'; why: 'no_answer' | 'damaged' | 'refused' };
}

export type Found = 'newer' | 'nothing' | 'no_answer';

export interface About {
  language: Language;
  version: string;
  starts_with_windows: boolean;
  scenarios: { id: string; name: string }[];
  /** The other games that match mode knows. */
  games: string[];
}

export const api = {
  about: () => invoke<About>('about'),
  status: () => invoke<Status | null>('status'),
  events: () => invoke<EventRow[]>('events'),
  /** Everything between two times, in steps that are at least so long. */
  timeline: (from: number, to: number, step: number) =>
    invoke<Timeline | null>('timeline', { from, to, step }),
  look: (at: number) => invoke<Look | null>('look', { at }),
  /** The latest matches, newest first. */
  reviews: () => invoke<Review[] | null>('reviews'),
  saveRoute: (choices: Choice[]) => invoke<void>('save_route', { choices }),
  trace: () => invoke<void>('trace'),
  answers: (address: string) => invoke<boolean>('answers', { address }),
  setMatchMode: (on: boolean) => invoke<void>('set_match_mode', { on }),
  mark: () => invoke<void>('mark'),
  setLanguage: (language: Language) => invoke<void>('set_language', { language }),
  setLine: (line: Line) => invoke<void>('set_line', { line }),
  setOthers: (on: boolean) => invoke<void>('set_others', { on }),
  setOverlay: (when: Overlay) => invoke<void>('set_overlay', { when }),
  moveOverlay: (on: boolean) => invoke<void>('move_overlay', { on }),
  /** The name of the new key, or null if this one cannot be had. */
  setKey: (code: string) => invoke<string | null>('set_key', { code }),
  startWithWindows: (on: boolean) => invoke<boolean>('start_with_windows', { on }),
  service: () => invoke<Service>('service'),
  /** Installs or removes it. The error that Windows gives if that does not work, or null. */
  setService: (on: boolean) => invoke<number | null>('set_service', { on }),
  simulate: (scenario: string) => invoke<void>('simulate', { scenario }),
  setTour: (on: boolean) => invoke<void>('set_tour', { on }),
  endSimulation: () => invoke<void>('end_simulation'),
  /** What is new, or the form for a wrong verdict. */
  openSite: (site: 'news' | 'report') => invoke<void>('open_site', { site }),
  lookForUpdates: () => invoke<Found>('look_for_updates'),
  wantUpdates: (on: boolean) => invoke<void>('want_updates', { on }),
  hideUpdate: () => invoke<void>('hide_update'),
  /** The app ends if it works, and comes back as the new version. */
  update: () => invoke<void>('update'),
  openPage: (page: Page) => invoke<void>('open_page', { page }),
  debugReport: () => invoke<string>('debug_report'),
  ready: () => invoke<void>('ready'),
  closeWindow: () => invoke<void>('close_window'),
  quit: () => invoke<void>('quit'),
  /** The user closes the window for the first time. */
  onClosing: (explain: () => void) => listen('closing', explain),
};
