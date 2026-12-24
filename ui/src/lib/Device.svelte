<script lang="ts">
  import type { Role } from './api';

  let { role, size = 28 }: { role: Role | 'pc' | 'unknown'; size?: number } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.6"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  {#if role === 'pc'}
    <rect x="2.5" y="4" width="19" height="12.5" rx="2" />
    <path d="M12 16.5V20M8 20h8" />
  {:else if role === 'router'}
    <rect x="2.5" y="13" width="19" height="6.5" rx="2" />
    <path d="M5.5 13V4.5M9.8 13V4.5M14.2 13V4.5M18.5 13V4.5M6 16.25h.01M9 16.25h.01M12 16.25h.01" />
  {:else if role === 'middle'}
    <rect x="2.5" y="13" width="19" height="6.5" rx="2" />
    <path d="M7 13 5 5.5M17 13l2-7.5M6 16.25h.01M9 16.25h.01" />
  {:else if role === 'provider'}
    <path d="M12 11.5 8 21h8ZM9.7 17h4.6" />
    <circle cx="12" cy="9" r="1.8" />
    <path
      d="M8 12.6a5.4 5.4 0 0 1 0-7.2M16 5.4a5.4 5.4 0 0 1 0 7.2M5.2 15a9 9 0 0 1 0-12M18.8 3a9 9 0 0 1 0 12"
    />
  {:else if role === 'internet'}
    <circle cx="12" cy="12" r="9" />
    <path d="M3 12h18M12 3c3.6 3.4 3.6 14.6 0 18M12 3c-3.6 3.4-3.6 14.6 0 18" />
  {:else if role === 'game'}
    <path
      d="M7.4 7h9.2a5 5 0 0 1 4.9 4l.9 4.6a2.7 2.7 0 0 1-4.7 2.3L15.6 15.5H8.4L6.3 17.9a2.7 2.7 0 0 1-4.7-2.3L2.5 11a5 5 0 0 1 4.9-4Z"
    />
    <path d="M8.3 9.7v3M6.8 11.2h3M15 12.2h.01M17 10.2h.01" />
  {:else}
    <path d="M9 9.2a3.1 3.1 0 1 1 4.6 2.7c-1 .6-1.6 1.2-1.6 2.3M12 17.6v.01" />
  {/if}
</svg>
