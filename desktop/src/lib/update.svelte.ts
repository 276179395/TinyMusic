import { invoke } from '@tauri-apps/api/core';
import { relaunch } from '@tauri-apps/plugin-process';
import { check, type Update } from '@tauri-apps/plugin-updater';

export const RELEASE_PAGE_URL = 'https://github.com/276179395/TinyMusic/releases/latest';

export type UpdatePhase =
  | 'idle'
  | 'checking'
  | 'available'
  | 'downloading'
  | 'installing'
  | 'ready'
  | 'error';

/**
 * 更新弹窗的共享状态。
 *
 * 启动检查只负责发现新版本并打开弹窗；真正的下载、签名校验和安装交给
 * Tauri Updater。手动更新则保留 GitHub Release 作为兜底入口。
 */
export const updateState = $state({
  open: false,
  manualOpen: false,
  phase: 'idle' as UpdatePhase,
  currentVersion: '',
  version: '',
  notes: '',
  date: '',
  error: '',
  downloaded: 0,
  total: 0,
  progress: null as number | null,
});

let pendingUpdate: Update | null = null;
let checking: Promise<string | null> | null = null;

function updatesSupported(): boolean {
  return typeof navigator === 'undefined' || !/Android/i.test(navigator.userAgent);
}

function errorText(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (typeof error === 'string') return error;
  try {
    return JSON.stringify(error);
  } catch {
    return String(error);
  }
}

export function updateIsBusy(): boolean {
  return (
    updateState.phase === 'downloading' ||
    updateState.phase === 'installing' ||
    updateState.phase === 'ready'
  );
}

export function openUpdateDialog() {
  if (!updateState.version) return;
  updateState.open = true;
}

export function closeUpdateDialog() {
  if (updateIsBusy()) return;
  updateState.open = false;
  updateState.manualOpen = false;
}

export function showManualUpdate() {
  if (updateIsBusy()) return;
  updateState.manualOpen = true;
}

async function runCheck(silent: boolean): Promise<string | null> {
  updateState.phase = 'checking';
  updateState.error = '';

  try {
    const found = await check({ timeout: 15_000 });
    if (!found) {
      if (pendingUpdate) {
        await pendingUpdate.close().catch(() => {});
        pendingUpdate = null;
      }
      updateState.open = false;
      updateState.phase = 'idle';
      updateState.currentVersion = '';
      updateState.version = '';
      updateState.notes = '';
      updateState.date = '';
      return null;
    }

    if (pendingUpdate && pendingUpdate.rid !== found.rid) {
      await pendingUpdate.close().catch(() => {});
    }
    pendingUpdate = found;
    updateState.currentVersion = found.currentVersion;
    updateState.version = found.version;
    updateState.notes = (found.body ?? '').trim();
    updateState.date = found.date ?? '';
    updateState.phase = 'available';
    updateState.manualOpen = false;
    updateState.open = true;
    return found.version;
  } catch (error) {
    if (silent) {
      updateState.phase = pendingUpdate ? 'available' : 'idle';
      updateState.error = '';
    } else {
      updateState.phase = 'error';
      updateState.error = errorText(error);
    }
    throw error;
  }
}

function checkForUpdatesInternal(silent: boolean): Promise<string | null> {
  if (!updatesSupported()) {
    updateState.phase = 'idle';
    updateState.error = '';
    return Promise.resolve(null);
  }
  if (pendingUpdate && updateState.phase === 'available') {
    updateState.open = true;
    return Promise.resolve(updateState.version);
  }
  if (!checking) {
    checking = runCheck(silent).finally(() => {
      checking = null;
    });
  }
  return checking;
}

/** 手动检查与后台检查共用一次请求，避免启动时重复访问更新源。 */
export function checkForUpdates(): Promise<string | null> {
  return checkForUpdatesInternal(false);
}

/** 启动后安静检查；发现新版会打开弹窗，网络错误不影响启动。 */
export async function checkUpdatesSilently() {
  if (!updatesSupported()) return;
  try {
    await checkForUpdatesInternal(true);
  } catch {
    /* 离线或更新源暂不可用时保持安静，下次启动再试 */
  }
}

/** 下载并安装更新。Windows 安装阶段会退出应用，macOS 安装后主动重启。 */
export async function installUpdate() {
  if (!pendingUpdate || updateIsBusy()) return;

  updateState.phase = 'downloading';
  updateState.error = '';
  updateState.manualOpen = false;
  updateState.downloaded = 0;
  updateState.total = 0;
  updateState.progress = null;

  try {
    await pendingUpdate.downloadAndInstall(
      (event) => {
        if (event.event === 'Started') {
          updateState.total = event.data.contentLength ?? 0;
          updateState.downloaded = 0;
          updateState.progress = updateState.total > 0 ? 0 : null;
        } else if (event.event === 'Progress') {
          updateState.downloaded += event.data.chunkLength;
          updateState.progress =
            updateState.total > 0
              ? Math.min(1, updateState.downloaded / updateState.total)
              : null;
        } else {
          updateState.phase = 'installing';
          updateState.progress = 1;
        }
      },
      { timeout: 10 * 60 * 1000 }
    );

    updateState.phase = 'ready';
    updateState.progress = 1;
    await relaunch();
  } catch (error) {
    updateState.phase = 'error';
    updateState.error = errorText(error);
  }
}

/** 在系统浏览器里打开最新 Release。 */
export async function openReleasePage() {
  await invoke('open_release_page');
}
