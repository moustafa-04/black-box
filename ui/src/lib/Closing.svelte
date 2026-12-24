<script lang="ts">
  import { api } from './api';
  import Mark from './Mark.svelte';

  let dialog: HTMLDialogElement;

  export const show = () => dialog.showModal();
</script>

<dialog bind:this={dialog} aria-labelledby="closing">
  <h2 id="closing">تُغلق النافذة، ويستمر القياس</h2>
  <p>يبقى البرنامج بجانب الساعة، وأيقونته تخبرك بحال النت:</p>
  <ul>
    <li><Mark tone="good" size={26} />سليم</li>
    <li><Mark tone="doubt" size={26} />غير مؤكد</li>
    <li><Mark tone="bad" size={26} />توجد مشكلة</li>
  </ul>
  <p>
    اضغط الأيقونة لتفتح النافذة من جديد. إذا لم تجدها، فاضغط السهم <bdi class="arrow">^</bdi> بجانب الساعة،
    واسحبها منه لتبقى ظاهرة.
  </p>
  <div>
    <button type="button" class="primary" onclick={api.closeWindow}>فهمت، أغلق النافذة</button>
    <button type="button" class="plain" onclick={api.quit}>أوقف القياس وأنهِ البرنامج</button>
  </div>
</dialog>

<style>
  dialog {
    width: min(31rem, 100vw - 3rem);
    padding: 1.75rem;
    border: 1px solid var(--edge);
    border-radius: 16px;
    color: inherit;
    background: var(--raised);
  }
  dialog::backdrop {
    background: #000a;
  }
  h2 {
    font-size: 1.375rem;
  }
  p {
    margin: 0.5rem 0;
    color: var(--muted);
  }
  ul {
    display: flex;
    gap: 1.75rem;
    margin: 1rem 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: inline-flex;
    align-items: center;
    gap: 0.55rem;
    font-weight: 600;
  }
  .arrow {
    padding-inline: 0.4rem;
    border: 1px solid var(--edge);
    border-radius: 5px;
    color: var(--text);
  }
  div {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    margin-block-start: 1.5rem;
  }
</style>
