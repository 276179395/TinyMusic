<script lang="ts">
  import { HugeiconsIcon } from '@hugeicons/svelte';
  import ErrorNotice from './ErrorNotice.svelte';
  import ProgressBar from './ProgressBar.svelte';
  import { icons, ICON_SIZE } from '../lib/icons';
  import { localeTag, t } from '../lib/i18n.svelte';
  import { showToast } from '../lib/toast.svelte';
  import {
    RELEASE_PAGE_URL,
    closeUpdateDialog,
    installUpdate,
    openReleasePage,
    showManualUpdate,
    updateIsBusy,
    updateState,
  } from '../lib/update.svelte';

  let dialogEl = $state<HTMLDivElement | null>(null);
  let primaryBtn = $state<HTMLButtonElement | null>(null);
  let closeBtn = $state<HTMLButtonElement | null>(null);

  type NoteBlock =
    | { kind: 'heading'; text: string }
    | { kind: 'bullet'; text: string }
    | { kind: 'text'; text: string }
    | { kind: 'rule' };

  const busy = $derived(updateIsBusy());
  const notes = $derived(
    updateState.notes || t('本次更新没有提供说明，可打开 GitHub Release 查看完整更新日志。')
  );
  const noteBlocks = $derived(parseNotes(notes));
  const dateLabel = $derived.by(() => {
    if (!updateState.date) return '';
    const date = new Date(updateState.date);
    if (Number.isNaN(date.getTime())) return '';
    return new Intl.DateTimeFormat(localeTag(), {
      year: 'numeric',
      month: 'short',
      day: 'numeric',
    }).format(date);
  });
  const primaryLabel = $derived(
    updateState.phase === 'downloading'
      ? t('正在下载更新…')
      : updateState.phase === 'installing'
        ? t('正在安装更新…')
        : updateState.phase === 'ready'
          ? t('更新完成，正在重启…')
          : updateState.phase === 'error'
            ? t('重试更新')
            : t('自动更新')
  );
  const statusLabel = $derived(
    updateState.phase === 'downloading'
      ? t('正在下载 v{version}', { version: updateState.version })
      : updateState.phase === 'installing'
        ? t('正在安装 v{version}', { version: updateState.version })
        : updateState.phase === 'ready'
          ? t('正在重启应用')
          : ''
  );
  const progressLabel = $derived(
    updateState.phase === 'downloading' && updateState.total > 0
      ? `${statusLabel} · ${formatBytes(updateState.downloaded)} / ${formatBytes(updateState.total)}`
      : statusLabel
  );

  $effect(() => {
    if (!updateState.open) return;
    const previous = document.activeElement;
    const frame = requestAnimationFrame(() => {
      (primaryBtn ?? closeBtn)?.focus();
    });
    return () => {
      cancelAnimationFrame(frame);
      if (previous instanceof HTMLElement) previous.focus();
    };
  });

  function formatBytes(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }

  function cleanInlineMarkdown(text: string): string {
    return text
      .replace(/!\[[^\]]*\]\([^)]*\)/g, '')
      .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
      .replace(/(\*\*|__)(.*?)\1/g, '$2')
      .replace(/`([^`]+)`/g, '$1')
      .trim();
  }

  function parseNotes(markdown: string): NoteBlock[] {
    const blocks: NoteBlock[] = [];
    for (const raw of markdown.replace(/\r\n/g, '\n').split('\n')) {
      const line = raw.trim();
      if (!line) continue;
      if (/^[-*_]{3,}$/.test(line)) {
        blocks.push({ kind: 'rule' });
        continue;
      }
      const heading = line.match(/^#{1,4}\s+(.+)$/);
      if (heading) {
        const text = cleanInlineMarkdown(heading[1]);
        if (text) blocks.push({ kind: 'heading', text });
        continue;
      }
      const bullet = line.match(/^[-*+]\s+(.+)$/);
      if (bullet) {
        const text = cleanInlineMarkdown(bullet[1]);
        if (text) blocks.push({ kind: 'bullet', text });
        continue;
      }
      const text = cleanInlineMarkdown(line);
      if (text) blocks.push({ kind: 'text', text });
    }
    return blocks;
  }

  function close() {
    closeUpdateDialog();
  }

  function onMaskClick(event: MouseEvent) {
    if (event.target === event.currentTarget) close();
  }

  function focusables(): HTMLElement[] {
    if (!dialogEl) return [];
    return Array.from(
      dialogEl.querySelectorAll<HTMLElement>(
        'button:not(:disabled), a[href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])'
      )
    ).filter((node) => !node.hasAttribute('aria-hidden') && node.offsetParent !== null);
  }

  function onKeydown(event: KeyboardEvent) {
    if (!updateState.open) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      close();
      return;
    }
    if (event.key !== 'Tab') return;

    const nodes = focusables();
    if (nodes.length === 0) return;
    const first = nodes[0];
    const last = nodes[nodes.length - 1];
    const active = document.activeElement;
    if (event.shiftKey && (active === first || !dialogEl?.contains(active))) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && (active === last || !dialogEl?.contains(active))) {
      event.preventDefault();
      first.focus();
    }
  }

  async function openManualRelease(event: MouseEvent) {
    event.preventDefault();
    try {
      await openReleasePage();
    } catch (error) {
      showToast(t('打开 Release 页面失败：{err}', { err: String(error) }));
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

{#if updateState.open}
  <div
    class="modal-mask update-mask"
    role="presentation"
    onclick={onMaskClick}
  >
    <div
      bind:this={dialogEl}
      class="modal update-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="update-dialog-title"
      aria-describedby="update-dialog-summary"
      aria-busy={busy}
    >
      <div class="update-head">
        <span class="update-mark" aria-hidden="true">
          <HugeiconsIcon icon={icons.refresh} size={ICON_SIZE.control} />
        </span>
        <div class="update-heading">
          <h2 id="update-dialog-title">{t('发现新版本')}</h2>
          <p id="update-dialog-summary" class="update-version">
            <span>v{updateState.currentVersion || '—'}</span>
            <span class="version-arrow" aria-hidden="true">→</span>
            <strong>v{updateState.version}</strong>
            <span class="source-tag">GitHub Release</span>
          </p>
        </div>
        <button
          bind:this={closeBtn}
          class="update-close"
          type="button"
          aria-label={t('关闭')}
          title={t('稍后更新')}
          disabled={busy}
          onclick={close}
        >
          <HugeiconsIcon icon={icons.close} size={ICON_SIZE.inline} />
        </button>
      </div>

      <div class="update-body">
        <section class="notes-card" aria-labelledby="update-notes-title">
          <div class="notes-head">
            <span id="update-notes-title">{t('更新日志')}</span>
            {#if dateLabel}<time datetime={updateState.date}>{t('发布于 {date}', { date: dateLabel })}</time>{/if}
          </div>
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <div
            class="release-notes"
            role="region"
            aria-label={t('更新日志')}
            tabindex="0"
          >
            {#each noteBlocks as block}
              {#if block.kind === 'heading'}
                <h3>{block.text}</h3>
              {:else if block.kind === 'bullet'}
                <div class="note-bullet">
                  <span class="note-dot" aria-hidden="true"></span>
                  <span>{block.text}</span>
                </div>
              {:else if block.kind === 'rule'}
                <hr />
              {:else}
                <p>{block.text}</p>
              {/if}
            {/each}
          </div>
        </section>

        {#if busy}
          <ProgressBar
            value={updateState.progress}
            label={progressLabel || statusLabel}
          />
        {/if}

        {#if updateState.phase === 'error' && updateState.error}
          <div class="update-error" role="alert">
            <ErrorNotice text={t('更新失败：{err}', { err: updateState.error })} compact />
          </div>
        {/if}
      </div>

      <div class="update-actions">
        <button
          class="mini manual-btn"
          type="button"
          disabled={busy}
          aria-expanded={updateState.manualOpen}
          onclick={showManualUpdate}
        >
          <HugeiconsIcon icon={icons.link} size={ICON_SIZE.inline} />
          {t('手动更新')}
        </button>
        <button
          bind:this={primaryBtn}
          class="primary auto-btn"
          type="button"
          disabled={busy}
          onclick={installUpdate}
        >
          <span class="btn-icon" class:spin={busy}>
            <HugeiconsIcon
              icon={busy ? icons.loading : icons.download}
              size={ICON_SIZE.inline}
            />
          </span>
          {primaryLabel}
        </button>
      </div>

      {#if updateState.manualOpen}
        <div class="manual-panel">
          <div class="manual-copy">
            <strong>{t('手动下载安装包')}</strong>
            <span>{t('打开 GitHub Release，按平台下载新版安装包覆盖安装。')}</span>
          </div>
          <a class="release-link" href={RELEASE_PAGE_URL} onclick={openManualRelease}>
            <span class="release-link-label">GitHub Release</span>
            <span class="release-url">{RELEASE_PAGE_URL}</span>
            <span class="release-open" aria-hidden="true">
              <HugeiconsIcon icon={icons.forward} size={ICON_SIZE.inline} />
            </span>
          </a>
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  .update-mask {
    z-index: 82;
  }

  .update-dialog {
    display: flex;
    flex-direction: column;
    width: min(640px, 100%);
    max-height: min(86vh, 760px);
    overflow: hidden;
  }

  .update-head {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 20px 20px 14px;
  }

  .update-mark {
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    background-color: color-mix(in oklch, var(--brand) 13%, transparent);
    box-shadow:
      inset 0 1px 0 color-mix(in oklch, var(--brand) 28%, transparent),
      0 0 0 1px color-mix(in oklch, var(--brand) 22%, transparent);
    color: var(--brand);
  }

  .update-heading {
    flex: 1;
    min-width: 0;
    padding-top: 1px;
  }

  .update-heading h2 {
    margin: 0;
    font-size: 17px;
    font-weight: 680;
    letter-spacing: -0.015em;
  }

  .update-version {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    margin: 5px 0 0;
    color: var(--fg3);
    font-size: 11.5px;
    line-height: 1.4;
  }

  .update-version strong {
    color: var(--fg2);
    font-weight: 600;
  }

  .version-arrow {
    color: var(--fg3);
  }

  .source-tag {
    margin-left: 2px;
    padding: 1px 7px;
    border-radius: 999px;
    background-color: var(--glass-control);
    box-shadow: var(--control-shadow);
    color: var(--fg3);
    font-size: 10px;
    letter-spacing: 0.01em;
  }

  .update-close {
    flex: none;
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    border-radius: var(--r-sm);
    color: var(--fg3);
  }

  .update-close:hover:not(:disabled) {
    background-color: var(--glass-state);
    box-shadow: var(--state-shadow);
    color: var(--fg);
  }

  .update-body {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-height: 0;
    overflow-y: auto;
    padding: 0 20px 2px;
    scrollbar-gutter: stable;
  }

  .notes-card {
    min-height: 0;
    padding: 13px 15px 14px;
    border-radius: var(--r-md);
    background-color: var(--panel);
    box-shadow: var(--pane-shadow-flat);
  }

  .notes-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 8px;
    color: var(--fg2);
    font-size: 11px;
    font-weight: 650;
  }

  .notes-head time {
    flex: none;
    color: var(--fg3);
    font-size: 10.5px;
    font-weight: 400;
    font-variant-numeric: tabular-nums;
  }

  .release-notes {
    max-height: min(36vh, 330px);
    overflow-y: auto;
    padding-right: 5px;
    outline: none;
    color: var(--fg2);
    font-size: 12.5px;
    line-height: 1.62;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }

  .release-notes :global(h3) {
    margin: 12px 0 6px;
    color: var(--fg);
    font-size: 12.5px;
    font-weight: 650;
    line-height: 1.45;
  }

  .release-notes :global(h3:first-child) {
    margin-top: 0;
  }

  .release-notes :global(p) {
    margin: 0 0 7px;
  }

  .release-notes :global(p:last-child) {
    margin-bottom: 0;
  }

  .release-notes :global(hr) {
    height: 1px;
    margin: 10px 0;
    border: 0;
    background-color: var(--line);
  }

  .note-bullet {
    display: grid;
    grid-template-columns: 7px minmax(0, 1fr);
    gap: 8px;
    margin: 0 0 5px;
  }

  .note-dot {
    width: 4px;
    height: 4px;
    margin-top: 0.72em;
    border-radius: 50%;
    background-color: var(--fg3);
  }

  .release-notes:focus-visible {
    border-radius: var(--r-sm);
    outline: 2px solid var(--focus-line);
    outline-offset: 4px;
  }

  .update-error {
    padding: 2px 0 0;
  }

  .update-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding: 14px 20px 18px;
  }

  .manual-btn,
  .auto-btn {
    min-height: 36px;
    padding: 0 16px;
    font-size: 12.5px;
    white-space: nowrap;
  }

  .manual-btn {
    background-color: var(--glass-control);
    box-shadow: var(--control-shadow);
    color: var(--fg2);
  }

  .manual-btn[aria-expanded='true'] {
    background-color: var(--glass-state);
    box-shadow: var(--state-shadow);
    color: var(--fg);
  }

  .spin {
    animation: update-spin 900ms linear infinite;
  }

  .btn-icon {
    display: inline-grid;
    place-items: center;
  }

  @keyframes update-spin {
    to {
      transform: rotate(360deg);
    }
  }

  .manual-panel {
    display: flex;
    align-items: center;
    gap: 16px;
    margin: 0 20px 18px;
    padding: 12px 14px;
    border-radius: var(--r-md);
    background-color: var(--bg2);
    box-shadow: var(--pane-shadow);
    animation: fade-in 140ms ease-out;
  }

  .manual-copy {
    flex: 1;
    min-width: 160px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .manual-copy strong {
    font-size: 12px;
    font-weight: 600;
  }

  .manual-copy span {
    color: var(--fg3);
    font-size: 10.5px;
    line-height: 1.45;
  }

  .release-link {
    flex: 1.1;
    min-width: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    grid-template-rows: auto auto;
    column-gap: 10px;
    align-items: center;
    padding: 8px 10px;
    border-radius: var(--r-sm);
    background-color: var(--glass-control);
    box-shadow: var(--control-shadow);
    color: var(--fg2);
    text-decoration: none;
    transition:
      background-color 140ms ease-out,
      color 140ms ease-out;
  }

  .release-link:hover {
    background-color: var(--glass-state);
    color: var(--fg);
  }

  .release-link:focus-visible {
    outline: 2px solid var(--focus-line);
    outline-offset: 2px;
  }

  .release-link-label {
    font-size: 10.5px;
    font-weight: 600;
  }

  .release-url {
    grid-column: 1;
    overflow: hidden;
    color: var(--fg3);
    font-family: var(--font-mono);
    font-size: 9.5px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .release-open {
    grid-column: 2;
    grid-row: 1 / 3;
    display: grid;
    place-items: center;
    color: var(--fg3);
  }

  @media (max-width: 620px) {
    .update-head {
      padding: 18px 16px 12px;
    }

    .update-body {
      padding-inline: 16px;
    }

    .update-actions {
      padding: 12px 16px 16px;
    }

    .manual-panel {
      flex-direction: column;
      align-items: stretch;
      margin-inline: 16px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .spin {
      animation: none;
    }
  }
</style>
