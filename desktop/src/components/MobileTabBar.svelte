<script lang="ts">
  import { HugeiconsIcon } from '@hugeicons/svelte';
  import { coverUrl } from '../lib/api';
  import { icons, ICON_SIZE } from '../lib/icons';
  import { t } from '../lib/i18n.svelte';
  import { openLyrics, player } from '../lib/player.svelte';
  import { go, router } from '../lib/router.svelte';

  const active = $derived.by(() => {
    if (router.route.name === 'local') return 'local';
    if (router.route.name === 'cloud') return 'cloud';
    if (router.route.name === 'track') {
      return router.route.track.provider === 'local' ? 'local' : 'cloud';
    }
    return null;
  });

  const progress = $derived(
    player.current && player.duration > 0
      ? Math.max(0, Math.min(1, player.progress / player.duration))
      : 0
  );

  let coverFailedFor = $state('');
  const coverKey = $derived(
    player.current
      ? `${player.current.provider}:${player.current.id}:${player.current.cover ?? ''}`
      : ''
  );
  const showCover = $derived(!!player.current?.cover && coverFailedFor !== coverKey);
</script>

<nav class="mobile-tabbar" aria-label={t('主导航')}>
  <button
    class="mobile-tab"
    class:on={active === 'local'}
    type="button"
    aria-current={active === 'local' ? 'page' : undefined}
    onclick={() => go({ name: 'local' })}
  >
    <span class="mobile-tab-icon">
      <HugeiconsIcon icon={icons.music} size={22} />
    </span>
    <span>{t('本地')}</span>
  </button>

  <button
    class="mobile-now"
    class:has-track={!!player.current}
    type="button"
    disabled={!player.current}
    title={player.current ? t('查看歌词') : t('还没有播放中的歌曲')}
    aria-label={player.current ? t('打开歌词页') : t('还没有播放中的歌曲')}
    onclick={openLyrics}
  >
    <svg class="mobile-ring" viewBox="0 0 60 60" aria-hidden="true">
      <circle class="mobile-ring-track" cx="30" cy="30" r="27" pathLength="100" />
      <circle
        class="mobile-ring-value"
        cx="30"
        cy="30"
        r="27"
        pathLength="100"
        stroke-dasharray="100"
        stroke-dashoffset={100 - progress * 100}
      />
    </svg>
    <span class="mobile-now-art">
      {#if showCover}
        <img
          src={coverUrl(player.current?.cover, 160)}
          alt=""
          onerror={() => {
            coverFailedFor = coverKey;
          }}
        />
      {:else if player.current}
        <HugeiconsIcon icon={icons.music} size={22} />
      {:else}
        <HugeiconsIcon icon={icons.play} size={20} />
      {/if}
    </span>
  </button>

  <button
    class="mobile-tab"
    class:on={active === 'cloud'}
    type="button"
    aria-current={active === 'cloud' ? 'page' : undefined}
    onclick={() => go({ name: 'cloud' })}
  >
    <span class="mobile-tab-icon">
      <HugeiconsIcon icon={icons.cloud} size={22} />
    </span>
    <span>{t('网盘')}</span>
  </button>
</nav>
