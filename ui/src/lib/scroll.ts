import { prefersReducedMotion } from 'svelte/motion';

const behavior = () => (prefersReducedMotion.current ? 'auto' : 'smooth');

/** Brings the beginning of something to the top of the window. */
export const bringUp = (element: HTMLElement) =>
  element.scrollIntoView({ behavior: behavior(), block: 'start' });

/** Shows as much of something as there is room for, while its beginning stays in the window. */
export function reveal(element: HTMLElement) {
  const MARGIN = 16;
  const covered = parseFloat(getComputedStyle(document.documentElement).scrollPaddingTop) || 0;
  const { top, bottom } = element.getBoundingClientRect();
  const by = Math.min(top - covered - MARGIN, bottom + MARGIN - window.innerHeight);
  if (by > 0) window.scrollBy({ top: by, behavior: behavior() });
}
