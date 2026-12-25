import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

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
  { state: 'off' | 'missing' | 'outdated' | 'works' } | { state: 'fails'; error: number };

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
    | 'ping_blocked';
  headline: {
    title: string;
    details: string[];
    tone: Tone;
    /** How sure the title is, where that is a question. */
    level: Level | null;
  };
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
    medium: 'unknown' | 'ethernet' | 'wifi' | 'tunnel';
    gateway: string | null;
    speed_mbps: number | null;
  };
  route: { hops: Hop[]; complete: boolean } | null;
  tracing: boolean;
  route_confirmed: boolean;
  storage_error: string | null;
  load: Load | null;
  /** The latest moment at which the user felt lag, unless that is long ago. */
  moment: { at: number } | null;
  /** Set while the game runs. */
  game: { since: number } | null;
  listening: Listening;
  /** Set while the game talks to a server and the service listens. */
  server: Server | null;
  play: {
    overlay: Overlay;
    /** The name of the key that marks a moment of lag. */
    key: string;
    /** The small window over the game can be dragged to another place. */
    moving: boolean;
  };
  /** Set while everything above is only pretended. */
  simulation: { scenario: string; pretends: string; tour: boolean } | null;
}

/** Times are Unix milliseconds. */
export interface EventRow {
  /** A fault, a moment at which the user felt lag, or a period without data. */
  kind: 'fault' | 'lag' | 'gap';
  start: number;
  end: number | null;
  text: string;
  details: string[];
  level: Level | null;
}

export interface Choice {
  ttl: number | null;
  address: string;
  role: Role;
  name: string;
}

export interface About {
  version: string;
  starts_with_windows: boolean;
  scenarios: { id: string; name: string }[];
}

export const api = {
  about: () => invoke<About>('about'),
  status: () => invoke<Status | null>('status'),
  events: () => invoke<EventRow[]>('events'),
  saveRoute: (choices: Choice[]) => invoke<void>('save_route', { choices }),
  trace: () => invoke<void>('trace'),
  answers: (address: string) => invoke<boolean>('answers', { address }),
  setMatchMode: (on: boolean) => invoke<void>('set_match_mode', { on }),
  mark: () => invoke<void>('mark'),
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
  debugReport: () => invoke<string>('debug_report'),
  ready: () => invoke<void>('ready'),
  closeWindow: () => invoke<void>('close_window'),
  quit: () => invoke<void>('quit'),
  /** The user closes the window for the first time. */
  onClosing: (explain: () => void) => listen('closing', explain),
};
