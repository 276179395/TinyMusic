<script lang="ts">
  import { HugeiconsIcon } from '@hugeicons/svelte';
  import { open } from '@tauri-apps/plugin-dialog';
  import FavoriteButton from '../components/FavoriteButton.svelte';
  import ErrorNotice from '../components/ErrorNotice.svelte';
  import { api, type LocalMusicItem, type Track } from '../lib/api';
  import { icons, ICON_SIZE } from '../lib/icons';
  import { t } from '../lib/i18n.svelte';
  import { go } from '../lib/router.svelte';
  import { LOCAL_MUSIC_CHANGED_EVENT, player, playTrack, removeAt } from '../lib/player.svelte';
  import { openTrackMenu } from '../lib/trackMenu.svelte';
  import { ctxMenu, openMenuAt } from '../lib/contextmenu.svelte';
  import { FAVORITES_FOLDER, createLocalFolder, initializeLocalFolders, localFolders, localTrackKey, refreshLocalFolders, setLocalFolderTrack } from '../lib/localFolders.svelte';

  let { folderId }: { folderId?: string } = $props();
  let items = $state<LocalMusicItem[]>([]);
  let searchQuery = $state('');
  let searchInput = $state<HTMLInputElement>();
  let addMenuOpen = $state(false);
  let creatingMobileFolder = $state(false);
  let mobileFolderName = $state('');
  let mobileFolderInput = $state<HTMLInputElement>();
  let mobileFolderForm = $state<HTMLFormElement>();
  let mobileFolderBusy = $state(false);
  const folder = $derived(localFolders.items.find((item) => item.id === folderId));
  const favorites = $derived(folderId === FAVORITES_FOLDER);
  const folderTitle = $derived(favorites ? t('喜欢') : folder?.name ?? t('本地音乐'));
  const customFolders = $derived(localFolders.items.filter(({ id }) => id !== FAVORITES_FOLDER));
  const baseItems = $derived(folderId === undefined
    ? items
    : [
        ...items.filter(({ track }) => folder?.tracks.includes(localTrackKey(track))),
        ...(folder?.cloud_tracks ?? []).map((track) => ({ track, source: 'cloud' as const })),
      ]);
  const searchTerm = $derived(searchQuery.trim().toLocaleLowerCase());
  const visibleItems = $derived(searchTerm
    ? baseItems.filter(({ track }) => track.title.toLocaleLowerCase().includes(searchTerm))
    : baseItems);
  const tracks = $derived(visibleItems.map(({ track }) => track));
  let loading = $state(true);
  let busy = $state(false);
  let error = $state('');
  let loadError = $state('');
  let refreshInFlight = false;
  let shownFolderId: string | undefined;

  $effect(() => {
    if (folderId === shownFolderId) return;
    shownFolderId = folderId;
    searchQuery = '';
    creatingMobileFolder = false;
  });

  $effect(() => {
    if (!ctxMenu.open) addMenuOpen = false;
  });

  $effect(() => {
    if (creatingMobileFolder) mobileFolderInput?.focus();
  });

  $effect(() => {
    if (!creatingMobileFolder) return;
    const onPointerDown = (event: PointerEvent) => {
      const input = mobileFolderInput;
      const target = event.target;
      if (input && target instanceof Node && input.contains(target)) return;
      cancelMobileFolder();
    };
    window.addEventListener('pointerdown', onPointerDown, true);
    return () => window.removeEventListener('pointerdown', onPointerDown, true);
  });

  async function refresh() {
    if (refreshInFlight) return;
    refreshInFlight = true;
    try {
      await initializeLocalFolders();
      items = await api.localMusicList();
      loadError = '';
    } catch (err) {
      loadError = String(err);
    } finally {
      loading = false;
      refreshInFlight = false;
    }
  }

  $effect(() => {
    void refresh();
    const localMusicChanged = () => void refresh();
    window.addEventListener(LOCAL_MUSIC_CHANGED_EVENT, localMusicChanged);
    return () => window.removeEventListener(LOCAL_MUSIC_CHANGED_EVENT, localMusicChanged);
  });

  async function addMusic(directory: boolean) {
    busy = true;
    error = '';
    try {
      const defaultPath = await api.localMusicInputDir();
      const selection = await open({
        defaultPath,
        directory,
        multiple: !directory,
        filters: directory ? undefined : [{ name: t('音频文件'), extensions: ['mp3', 'flac', 'm4a', 'aac', 'ogg', 'wav'] }],
      });
      if (selection) {
        const added = await api.localMusicAdd(Array.isArray(selection) ? selection : [selection]);
        if (!added.length) error = t('所选文件夹中没有支持的音频文件');
        searchQuery = '';
        await refreshLocalFolders();
        await refresh();
      }
    } catch (err) {
      error = String(err);
    } finally {
      busy = false;
    }
  }

  async function remove(track: Track) {
    if (busy) return;
    busy = true;
    error = '';
    try {
      if (folder) {
        await setLocalFolderTrack(folder.id, track, false);
        return;
      }
      await api.localMusicRemove(track.id);
      await refreshLocalFolders();
      await refresh();
      const index = player.queue.findIndex(
        (item) => item.provider === track.provider && item.id === track.id
      );
      if (index >= 0) removeAt(index);
    } catch (err) {
      error = String(err);
    } finally {
      busy = false;
    }
  }

  function chooseFolder(event: MouseEvent, track: Track) {
    const button = (event.currentTarget as HTMLButtonElement).getBoundingClientRect();
    openMenuAt(button.left, button.bottom, customFolders.map((item) => {
      const included = item.tracks.includes(localTrackKey(track));
      return {
        label: item.name,
        selected: included,
        run: async () => {
          try {
            await setLocalFolderTrack(item.id, track, !included);
          } catch (err) {
            error = String(err);
          }
        },
      };
    }));
  }

  function openAddMenu(event: MouseEvent) {
    if (loading || busy) return;
    const button = (event.currentTarget as HTMLButtonElement).getBoundingClientRect();
    addMenuOpen = true;
    openMenuAt(button.left, button.bottom + 6, [
      {
        label: t('添加音乐文件'),
        icon: icons.music,
        run: () => addMusic(false),
      },
      {
        label: t('添加文件夹'),
        icon: icons.folder,
        run: () => addMusic(true),
      },
    ]);
  }

  function clearSearch() {
    searchQuery = '';
    searchInput?.focus();
  }

  async function addMobileFolder(event: SubmitEvent) {
    event.preventDefault();
    const name = mobileFolderName.trim();
    if (!name || mobileFolderBusy) return;
    mobileFolderBusy = true;
    error = '';
    try {
      const id = await createLocalFolder(name);
      mobileFolderName = '';
      creatingMobileFolder = false;
      go({ name: 'local', folderId: id });
    } catch (err) {
      error = String(err);
    } finally {
      mobileFolderBusy = false;
    }
  }

  function cancelMobileFolder(force = false) {
    if (mobileFolderBusy) return;
    if (!force && mobileFolderName.trim()) return;
    creatingMobileFolder = false;
    mobileFolderName = '';
  }

  function onSearchKeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    if (searchQuery) searchQuery = '';
    else searchInput?.blur();
  }
</script>

<div class="page">
  <div class="summary local-summary">
    <span class="local-title" title={folderTitle}>{folderTitle}</span>
    <div class="local-tools">
      {#if baseItems.length || searchQuery}
        <div class="local-search">
          <span class="search-icon" aria-hidden="true">
            <HugeiconsIcon icon={icons.search} size={ICON_SIZE.inline} />
          </span>
          <input
            bind:this={searchInput}
            type="search"
            bind:value={searchQuery}
            placeholder={t('搜索本地音乐')}
            aria-label={t('搜索本地音乐')}
            autocomplete="off"
            spellcheck="false"
            disabled={loading}
            onkeydown={onSearchKeydown}
          />
          {#if searchQuery}
            <button
              class="search-clear"
              type="button"
              title={t('清空')}
              aria-label={t('清空')}
              onclick={clearSearch}
            >
              <HugeiconsIcon icon={icons.close} size={ICON_SIZE.inline} />
            </button>
          {/if}
        </div>
      {/if}
      {#if !folder}
        <button
          class="add-music"
          type="button"
          title={t('添加音乐文件或文件夹')}
          aria-label={t('添加音乐文件或文件夹')}
          aria-haspopup="menu"
          aria-expanded={addMenuOpen}
          disabled={loading || busy}
          onclick={openAddMenu}
        >
          <HugeiconsIcon icon={icons.plus} size={ICON_SIZE.control} />
        </button>
      {/if}
      {#if tracks.length}
        <button
          class="play-all"
          type="button"
          title={t('播放全部')}
          aria-label={t('播放全部')}
          disabled={busy}
          onclick={() => playTrack(tracks[0], tracks)}
        >
          <HugeiconsIcon icon={icons.play} size={ICON_SIZE.control} />
        </button>
      {/if}
    </div>
  </div>

  <div class="mobile-library-row">
    <div class="mobile-library-nav" aria-label={t('本地收藏夹')}>
      <button
        type="button"
        class:on={!folderId}
        aria-current={!folderId ? 'page' : undefined}
        onclick={() => go({ name: 'local' })}
      >
        {t('全部')}
      </button>
      {#each localFolders.items as item (item.id)}
        <button
          type="button"
          class:on={folderId === item.id}
          aria-current={folderId === item.id ? 'page' : undefined}
          onclick={() => go({ name: 'local', folderId: item.id })}
        >
          {item.id === FAVORITES_FOLDER ? t('喜欢') : item.name}
        </button>
      {/each}
    </div>
    {#if creatingMobileFolder}
      <form
        class="mobile-folder-form"
        bind:this={mobileFolderForm}
        onsubmit={addMobileFolder}
        onfocusout={(event) => {
          const next = event.relatedTarget;
          if (next instanceof Node && event.currentTarget.contains(next)) return;
          cancelMobileFolder();
        }}
      >
        <input
          bind:this={mobileFolderInput}
          bind:value={mobileFolderName}
          maxlength="60"
          placeholder={t('收藏夹名称')}
          aria-label={t('收藏夹名称')}
          disabled={mobileFolderBusy}
          onkeydown={(event) => {
            if (event.key === 'Escape') cancelMobileFolder(true);
          }}
        />
        <button
          class="mobile-folder-submit"
          type="submit"
          title={t('新建收藏夹')}
          aria-label={t('新建收藏夹')}
          disabled={!mobileFolderName.trim() || mobileFolderBusy}
        >
          <HugeiconsIcon icon={icons.plus} size={ICON_SIZE.inline} />
        </button>
      </form>
    {:else}
      <button
        class="mobile-folder-add"
        type="button"
        title={t('新建收藏夹')}
        aria-label={t('新建收藏夹')}
        aria-expanded={creatingMobileFolder}
        onclick={() => (creatingMobileFolder = true)}
      >
        <HugeiconsIcon icon={icons.plus} size={ICON_SIZE.inline} />
      </button>
    {/if}
  </div>

  {#if error || loadError}
    <ErrorNotice text={error || loadError} />
  {/if}
  {#if loading}
    <div class="empty" role="status">{t('加载中…')}</div>
  {:else if tracks.length === 0}
    {#if searchQuery.trim()}
      <div class="empty">
        <div class="big" aria-hidden="true"><HugeiconsIcon icon={icons.search} size={32} /></div>
        <p>{t('没有找到匹配的歌曲')}</p>
        <button class="mini" type="button" onclick={clearSearch}>{t('清空')}</button>
      </div>
    {:else}
      <div class="empty">
        <div class="big" aria-hidden="true"><HugeiconsIcon icon={icons.music} size={32} /></div>
        {favorites ? t('还没有喜欢的歌曲') : folder ? t('在「本地」选择曲目旁的收藏夹按钮来添加歌曲') : t('添加本机上的音频文件以开始播放')}
      </div>
    {/if}
  {:else}
    <ul aria-label={folderTitle}>
      {#each visibleItems as { track, source } (localTrackKey(track))}
        {@const current = player.current?.provider === track.provider && player.current.id === track.id}
        <li class:current>
          <button
            class="song"
            class:current
            aria-current={current ? 'true' : undefined}
            title={track.id}
            disabled={busy}
            onclick={() => playTrack(track, tracks)}
            oncontextmenu={(event) => openTrackMenu(event, track, { queue: tracks })}
          >
            <HugeiconsIcon icon={current && player.playing ? icons.music : icons.play} size={ICON_SIZE.inline} />
            <span>{track.title}</span>
            {#if source === 'download'}
              <small>{t('已下载')}</small>
            {/if}
          </button>
          <FavoriteButton {track} />
          {#if customFolders.length && !folder}
            <button class="song-action" title={t('选择收藏夹')} aria-label={t('选择收藏夹')}
              disabled={busy} onclick={(event) => chooseFolder(event, track)}>
              <HugeiconsIcon icon={icons.star} size={ICON_SIZE.inline} />
            </button>
          {/if}
          {#if !favorites && (folder || source === 'imported')}
            <button
            class="song-action delete"
            title={t(folder ? '从收藏夹移除 {title}' : '从本地音乐移除 {title}', { title: track.title })}
            aria-label={t(folder ? '从收藏夹移除 {title}' : '从本地音乐移除 {title}', { title: track.title })}
            disabled={busy}
            onclick={() => remove(track)}
          >
              <HugeiconsIcon icon={icons.trash} size={ICON_SIZE.inline} />
            </button>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .mobile-library-row {
    display: none;
  }

  .mobile-library-nav {
    display: none;
  }

  .local-summary {
    flex-wrap: wrap;
    gap: 12px 16px;
    padding: 0 0 16px;
    color: var(--fg);
    font-size: 26px;
    font-weight: 700;
    letter-spacing: -0.022em;
    line-height: 1.24;
  }
  .local-title {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .local-tools {
    display: flex;
    flex: 1 1 auto;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    min-width: 0;
  }
  .local-search {
    display: flex;
    flex: 1 1 200px;
    align-items: center;
    gap: 8px;
    max-width: 320px;
    height: 38px;
    padding: 0 10px 0 12px;
    border: 1px solid var(--line-strong);
    border-radius: 999px;
    background-color: transparent;
    color: var(--fg3);
    transition:
      background-color 160ms ease-out,
      border-color 160ms ease-out,
      box-shadow 160ms ease-out;
  }
  .local-search:hover {
    border-color: var(--fg3);
  }
  .local-search:focus-within {
    border-color: var(--focus-line);
    background-color: var(--field);
    box-shadow:
      var(--field-shadow),
      inset 0 0 0 1px var(--focus-line);
    color: var(--fg2);
  }
  .local-search :global(input:not([type='range']):not([type='checkbox']):not([type='radio'])) {
    width: 100%;
    min-width: 0;
    height: 100%;
    padding: 0;
    border: 0;
    border-radius: 0;
    background-color: transparent;
    box-shadow: none;
    color: var(--fg);
    font-size: 13px;
    outline: none;
  }
  .local-search :global(input:not([type='range']):not([type='checkbox']):not([type='radio']):focus) {
    border-color: transparent;
  }
  .local-search :global(input::-webkit-search-cancel-button) {
    display: none;
  }
  .search-icon {
    display: grid;
    flex: none;
    place-items: center;
  }
  .search-clear {
    display: grid;
    flex: none;
    width: 24px;
    height: 24px;
    place-items: center;
    border-radius: 50%;
    color: var(--fg3);
  }
  .search-clear:hover {
    background-color: var(--glass-control);
    color: var(--fg);
  }
  .add-music,
  .play-all {
    display: grid;
    flex: none;
    width: 40px;
    height: 40px;
    place-items: center;
    border-radius: 50%;
  }
  .add-music {
    border: 1px solid var(--line-strong);
    background-color: transparent;
    color: var(--fg2);
    transition:
      background-color 140ms ease-out,
      border-color 140ms ease-out,
      color 140ms ease-out,
      box-shadow 140ms ease-out,
      opacity 140ms ease-out;
  }
  .add-music:hover:not(:disabled) {
    border-color: var(--fg2);
    background-color: var(--hover);
    color: var(--fg);
  }
  .add-music:active:not(:disabled),
  .play-all:active:not(:disabled) {
    transform: scale(0.96);
  }
  .play-all {
    border: 0;
    background-color: color-mix(in oklch, var(--ink) var(--ink-solid), transparent);
    box-shadow: var(--ink-shadow);
    color: var(--ink-fg);
  }
  .play-all:hover:not(:disabled) {
    background-color: color-mix(in oklch, var(--ink) calc(var(--ink-solid) - 10%), transparent);
  }
  .empty p {
    margin: 0;
  }
  @media (max-width: 760px) {
    .mobile-library-row {
      display: flex;
      align-items: center;
      gap: 7px;
      margin: 0 -16px 12px;
      padding: 0 16px 2px;
    }
    .mobile-library-nav {
      display: flex;
      flex: 1 1 auto;
      flex-wrap: nowrap;
      gap: 7px;
      min-width: 0;
      padding: 0;
      overflow-x: auto;
      overflow-y: hidden;
      overscroll-behavior-x: contain;
      -webkit-overflow-scrolling: touch;
      scrollbar-width: none;
    }
    .mobile-library-nav::-webkit-scrollbar {
      display: none;
    }
    .mobile-library-nav button {
      flex: none;
      height: 32px;
      padding: 0 13px;
      border: 1px solid var(--line-strong);
      border-radius: 999px;
      color: var(--fg2);
      font-size: 12px;
      white-space: nowrap;
    }
    .mobile-library-nav button.on {
      border-color: transparent;
      background-color: var(--glass-state);
      box-shadow: var(--state-shadow);
      color: var(--fg);
    }
    .mobile-folder-add {
      width: 40px;
      height: 40px;
      padding: 0;
      display: grid;
      place-items: center;
      border: 0;
      border-radius: 50%;
      background: transparent;
      color: var(--fg3);
      transition:
        color 140ms ease-out,
        background-color 140ms ease-out,
        box-shadow 140ms ease-out,
        transform 120ms ease-out;
    }
    .mobile-folder-add:hover:not(:disabled),
    .mobile-folder-add:focus-visible {
      background-color: var(--glass-state);
      box-shadow: var(--state-shadow);
      color: var(--fg);
    }
    .mobile-folder-add:active:not(:disabled) {
      transform: scale(0.9);
    }
    .mobile-folder-add :global(svg) {
      transition: transform 140ms ease-out;
    }
    .mobile-folder-add:active:not(:disabled) :global(svg) {
      transform: rotate(90deg);
    }
    .mobile-folder-form {
      flex: none;
      display: flex;
      align-items: center;
      gap: 5px;
    }
    .mobile-folder-form input {
      width: 124px;
      height: 32px;
      padding: 0 10px;
      border: 1px solid var(--focus-line);
      border-radius: 999px;
      background-color: var(--field);
      color: var(--fg);
      font-size: 12px;
      outline: none;
    }
    .mobile-folder-submit {
      width: 40px;
      height: 40px;
      padding: 0;
      display: grid;
      place-items: center;
      border: 0;
      background: transparent;
      color: var(--fg2);
    }
    .local-summary {
      padding-right: 44px;
      font-size: 22px;
    }
    .local-tools {
      display: contents;
    }
    .local-search {
      order: 3;
      flex: 0 0 100%;
      max-width: none;
    }
    .local-title {
      order: 1;
    }
    .add-music,
    .play-all {
      order: 2;
    }
    .add-music {
      position: relative;
      top: 2px;
      width: 40px;
      height: 40px;
      border: 0;
      background: transparent;
    }
    .add-music::before {
      content: '';
      position: absolute;
      inset: 10px;
      border: 1px solid var(--line-strong);
      border-radius: 50%;
      transition:
        background-color 140ms ease-out,
        border-color 140ms ease-out;
    }
    .add-music:hover:not(:disabled) {
      background: transparent;
    }
    .add-music:hover:not(:disabled)::before {
      border-color: var(--fg2);
      background-color: var(--hover);
    }
    .add-music :global(svg) {
      position: relative;
      width: 13px;
      height: 13px;
    }
    .play-all {
      width: 34px;
      height: 34px;
    }
  }
  ul {
    list-style: none;
    padding: 0;
  }
  li {
    display: flex;
    align-items: center;
    gap: 8px;
    border-radius: 8px;
    transition:
      background-color 160ms ease-out,
      box-shadow 160ms ease-out;
  }
  li:hover,
  li:focus-within {
    background: var(--hover);
  }
  li.current,
  li.current:hover,
  li.current:focus-within {
    background-color: var(--glass-state);
    box-shadow: var(--state-shadow);
  }
  .song {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: 1;
    min-width: 0;
    min-height: 44px;
    padding: 0 12px;
    color: inherit;
    text-align: left;
  }
  .song.current {
    color: var(--brand);
  }
  .song span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .song small {
    color: var(--fg2);
    white-space: nowrap;
  }
  .song-action {
    display: grid;
    place-items: center;
    min-width: 44px;
    min-height: 44px;
    color: var(--fg2);
  }
  .song-action:hover:enabled {
    color: var(--fg);
  }
  .song-action.delete {
    color: var(--danger);
  }
  .song-action.delete:hover:enabled {
    filter: brightness(1.2);
  }
</style>
