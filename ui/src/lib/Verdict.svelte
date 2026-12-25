<script lang="ts">
  import { t } from './language';
  import type { Snippet } from 'svelte';
  import { prefersReducedMotion } from 'svelte/motion';
  import { fade } from 'svelte/transition';
  import type { Tone } from './api';
  import Mark from './Mark.svelte';

  let { tone, title, children }: { tone: Tone; title: string; children?: Snippet } = $props();

  /** Most sentences have two parts: what is the matter, and where or why. */
  const parts = $derived.by(() => {
    const [first = '', second] = title.split(t('، ', ', '));
    return { first, second, size: first.length <= 15 ? 'l' : first.length <= 24 ? 'm' : 's' };
  });
</script>

<section>
  <!-- Only the sentence is read out when it changes, not the seconds that are counted below it. -->
  <div aria-live="polite">
    {#key title}
      <h1 class={parts.size} in:fade={{ duration: prefersReducedMotion.current ? 0 : 140 }}>
        <Mark {tone} size="100%" />
        <span>
          {parts.first}
          {#if parts.second}<span class="second">{parts.second}</span>{/if}
        </span>
      </h1>
    {/key}
  </div>
  <div class="details">{@render children?.()}</div>
</section>

<style>
  section {
    --mark: 3.5rem;
    --gap: 1.25rem;
    display: flex;
    flex-direction: column;
    justify-content: center;
    /* Room for the longest sentences, so that the path below never moves. */
    min-height: 17.75rem;
  }
  h1 {
    display: flex;
    align-items: flex-start;
    gap: var(--gap);
    margin: 0 0 0.35rem;
    font-weight: 700;
    line-height: 1.3;
    text-wrap: balance;
  }
  h1 > :global(.mark) {
    width: var(--mark);
    height: var(--mark);
    /* In the middle of the first line. */
    margin-block-start: calc((1.3em - var(--mark)) / 2);
  }
  .l {
    font-size: clamp(3.25rem, 8.5vw, 5rem);
  }
  .m {
    font-size: clamp(2.5rem, 6.2vw, 3.75rem);
  }
  .s {
    font-size: clamp(2rem, 4.6vw, 3rem);
  }
  .second {
    display: block;
    font-size: clamp(1.625rem, 4vw, 2.375rem);
  }
  .details {
    padding-inline-start: calc(var(--mark) + var(--gap));
    font-size: 1.0625rem;
  }
  .details :global(p) {
    margin: 0.1rem 0;
  }
  @media (width < 52rem) {
    section {
      --mark: 2.75rem;
      --gap: 1rem;
    }
  }
</style>
