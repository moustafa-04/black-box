<script lang="ts">
  import { t } from './language';
  import { api, type Line } from './api';

  interface Props {
    line: Line;
    /** The id of what names this. */
    labelledby: string;
    onchange: () => void;
  }
  let { line, labelledby, onchange }: Props = $props();

  const kinds: [Line, string][] = [
    ['unknown', t('لا أعرف', "I don't know")],
    ['fiber', t('ألياف بصرية', 'Fiber')],
    ['dsl', t('خط الهاتف (DSL)', 'Phone line (DSL)')],
    ['coax', t('كيبل التلفاز', 'Cable (TV line)')],
    ['mobile', t('شبكة الجوال 4G أو 5G', 'Mobile network, 4G or 5G')],
    ['satellite', t('قمر صناعي، مثل Starlink', 'Satellite, such as Starlink')],
    ['radio', t('هوائي على السطح', 'Rooftop antenna')],
    ['cable', t('كبل شبكة إلى المزوّد', 'Ethernet cable to the provider')],
  ];
</script>

<span class="kind">
  <select
    aria-labelledby={labelledby}
    value={line}
    onchange={(e) => api.setLine(e.currentTarget.value as Line).then(onchange)}
  >
    {#each kinds as [id, name] (id)}
      <option value={id}>{name}</option>
    {/each}
  </select>
  <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
    <path d="m2 4 4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.75" />
  </svg>
</span>

<style>
  .kind {
    position: relative;
    display: grid;
  }
  select {
    padding-inline-end: 2.25rem;
    appearance: none;
  }
  svg {
    position: absolute;
    inset-block: 0;
    inset-inline-end: 0.9rem;
    margin-block: auto;
    pointer-events: none;
  }
</style>
