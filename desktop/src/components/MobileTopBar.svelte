<script lang="ts">
  import { go, router } from '../lib/router.svelte';
  import { t } from '../lib/i18n.svelte';
  import { updateState } from '../lib/update.svelte';
</script>

<header class="mobile-topbar">
  <button
    class="mobile-settings"
    class:on={router.route.name === 'settings'}
    type="button"
    title={t('设置')}
    aria-label={t('设置')}
    aria-current={router.route.name === 'settings' ? 'page' : undefined}
    onclick={() => go({ name: 'settings' })}
  >
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M12 2.7 20.1 7.4v9.2L12 21.3 3.9 16.6V7.4L12 2.7Z" />
      <path d="m10 14.8 4-6.6" />
    </svg>
    {#if updateState.version}
      <span
        class="mobile-update-dot"
        title={t('有新版本 {version}，点进来查看更新', { version: updateState.version })}
      ></span>
    {/if}
  </button>
</header>
