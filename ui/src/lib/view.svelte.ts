import { cubicOut } from 'svelte/easing';
import { prefersReducedMotion, Tween } from 'svelte/motion';

/** Two times, in Unix milliseconds. */
export interface Range {
  from: number;
  to: number;
}

const SHORTEST = 2 * 60_000;

const between = (least: number, value: number, most: number) =>
  Math.max(least, Math.min(value, most));

/** The part of the time that a chart shows. */
export class View {
  /** Where the records begin, as soon as that is known. */
  first = $state(-Infinity);
  /** The latest moment there is. */
  last = $state(0);
  /** It stays at the latest moment while the time goes on. */
  follows = $state(true);
  /** What was chosen, and where the motion ends. */
  goal = $state.raw<Range>({ from: 0, to: 0 });
  #longest: number;
  #moving: Tween<Range>;
  /** How far the time has gone on since the choice. */
  #drift = $derived(this.follows ? this.last - this.goal.to : 0);

  constructor(range: Range, longest: number) {
    this.goal = range;
    this.last = range.to;
    this.#longest = longest;
    this.#moving = new Tween(range, { easing: cubicOut });
  }

  /** What can be seen right now. */
  get from() {
    return this.#moving.current.from + this.#drift;
  }
  get to() {
    return this.#moving.current.to + this.#drift;
  }

  get length() {
    return this.goal.to - this.goal.from;
  }
  get canGrow() {
    return this.length < this.#longest;
  }
  get canShrink() {
    return this.length > SHORTEST;
  }

  includes = (at: number) => at >= this.from && at <= this.to;

  /** Goes there, as far as there is something. */
  show(range: Range, smoothly = true) {
    const length = between(SHORTEST, range.to - range.from, this.#longest);
    const wanted = (range.from + range.to + length) / 2;
    // There is nothing to see before the records begin, apart from what the latest time leaves.
    const to = between(Math.min(this.first + length, this.last), wanted, this.last);
    const now = { from: this.from, to: this.to };
    this.follows = to > this.last - length / 200;
    this.goal = { from: to - length, to };
    this.#moving.set(now, { duration: 0 });
    const duration = smoothly && !prefersReducedMotion.current ? 220 : 0;
    this.#moving.set(this.goal, { duration });
  }

  /** The latest time, for so long. */
  latest(length: number, smoothly = true) {
    this.show({ from: this.last - length, to: this.last }, smoothly);
  }

  /** Shows `factor` times as much, while one moment stays where it is. */
  zoom(factor: number, around = this.follows ? this.last : (this.from + this.to) / 2) {
    const to = this.goal.to + this.#drift;
    const length = between(SHORTEST, this.length * factor, this.#longest);
    const end = around + ((to - around) * length) / this.length;
    this.show({ from: end - length, to: end });
  }

  move(by: number) {
    const to = this.goal.to + this.#drift + by;
    this.show({ from: to - this.length, to }, false);
  }
}
