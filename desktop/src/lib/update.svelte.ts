import { getVersion } from '@tauri-apps/api/app';
import { invoke } from '@tauri-apps/api/core';

type LatestRelease = { version: string };

/**
 * 后台静默检查的结果。
 *
 * 只记「有没有新版」，不下载、不安装、也不拦启动：侧边栏「设置」挂一颗红点，
 * 用户点进设置后前往 GitHub Release 下载新版安装包覆盖安装。
 */
export const updateState = $state<{ version: string }>({ version: '' });

let inflight: Promise<string | null> | null = null;

function normalizeVersion(raw: string): string {
  return raw.trim().replace(/^v/i, '');
}

function versionParts(raw: string): number[] {
  const core = normalizeVersion(raw).split(/[+-]/, 1)[0] ?? '';
  return core.split('.').map((part) => {
    const value = Number.parseInt(part, 10);
    return Number.isFinite(value) ? value : 0;
  });
}

function isNewerVersion(latest: string, current: string): boolean {
  const a = versionParts(latest);
  const b = versionParts(current);
  const length = Math.max(a.length, b.length);
  for (let i = 0; i < length; i += 1) {
    const left = a[i] ?? 0;
    const right = b[i] ?? 0;
    if (left !== right) return left > right;
  }
  return false;
}

async function fetchLatestRelease(): Promise<string> {
  const release = await invoke<LatestRelease>('latest_release');
  const version = normalizeVersion(release.version);
  if (!version) throw new Error('GitHub Release 缺少版本号');
  return version;
}

async function runCheck(): Promise<string | null> {
  const current = normalizeVersion(await getVersion());
  const latest = await fetchLatestRelease();
  const newer = isNewerVersion(latest, current);
  updateState.version = newer ? latest : '';
  return newer ? latest : null;
}

/** 手动和后台检查共用同一次请求，避免设置页重复访问 GitHub。 */
export function checkForUpdates(): Promise<string | null> {
  if (!inflight) {
    inflight = runCheck().finally(() => {
      inflight = null;
    });
  }
  return inflight;
}

/** 安静地查一次；离线或网络错误都当作没这回事。 */
export async function checkUpdatesSilently() {
  try {
    await checkForUpdates();
  } catch {
    /* 静默：下一次轮询再说 */
  }
}

/** 在系统浏览器里打开最新 Release，不在应用内下载或安装。 */
export async function openReleasePage() {
  await invoke('open_release_page');
}
