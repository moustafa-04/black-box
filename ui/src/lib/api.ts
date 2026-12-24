import { invoke } from '@tauri-apps/api/core';

export type Role = 'router' | 'middle' | 'provider' | 'internet' | 'game';
export type Level = 'low' | 'medium' | 'high';
export type Tone = 'good' | 'waiting' | 'doubt' | 'bad';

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
  headline: { title: string; details: string[]; tone: Tone };
  finding: {
    kind: 'dns' | 'delay' | 'large_loss' | 'loss' | 'outage';
    level: Level;
    since: number;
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

export const api = {
  status: () => invoke<Status | null>('status'),
  events: () => invoke<EventRow[]>('events'),
  saveRoute: (choices: Choice[]) => invoke<void>('save_route', { choices }),
  trace: () => invoke<void>('trace'),
  answers: (address: string) => invoke<boolean>('answers', { address }),
  setMatchMode: (on: boolean) => invoke<void>('set_match_mode', { on }),
  debugReport: () => invoke<string>('debug_report'),
  ready: () => invoke<void>('ready'),
};
