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
}

export interface Hop {
  ttl: number;
  address: string | null;
  rtt_us: number | null;
  answers_ping: boolean;
}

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
  headline: { title: string; details: string[]; tone: Tone };
  legs: Leg[];
  finding: {
    kind: 'dns' | 'delay' | 'large_loss' | 'loss' | 'outage';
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
  /** Set while everything above is only pretended. */
  simulation: { scenario: string; pretends: string; tour: boolean } | null;
}

/** An incident, or a period without data when `level` is null. Times are Unix milliseconds. */
export interface EventRow {
  start: number;
  end: number | null;
  text: string;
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
  startWithWindows: (on: boolean) => invoke<boolean>('start_with_windows', { on }),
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
