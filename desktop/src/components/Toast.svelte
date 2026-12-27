<script lang="ts">
  import { toast, copyText } from '../lib/toast.svelte';
  import { t } from '../lib/i18n.svelte';
</script>

{#if toast.visible}
  <div role="status" aria-live="polite">
    <button
      type="button"
      class="toast"
      style="text-align: start"
      title={t('点击复制这条提示')}
      onclick={() => copyText(toast.msg, t('已复制'))}
    >
      {toast.msg}
    </button>
  </div>
{/if}
