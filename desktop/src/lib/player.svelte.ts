import { isCloudProvider } from './config.svelte';
import { prefetchGuardTimes } from '@tinymusic/shared/player/stall';
import { ask } from '@tauri-apps/plugin-dialog';
import {
  nextIndexManual,
  nextIndexOnEnded,
  prevIndexManual,
  queueAfterRemove,
  queueInsertAfterCurrent,
  trackForStorage,
} from '@tinymusic/shared/player/queue';

import { api, formatLabel, qualityLabel, type AudioFormat, type LyricLine, type PlaybackPrefetchStatus, type PlayerSource, type Quality, type QualityCapability, type Track, type TrackQualities } from './api';
import { QUALITY_ORDER, qualityChoices } from './quality';
import { t } from './i18n.svelte';
import { showToast } from './toast.svelte';

export const LOCAL_MUSIC_CHANGED_EVENT = 'tinymusic:local-music-changed';
const MISSING_LOCAL_FILE_ERROR = 'LOCAL_TRACK_FILE_MISSING:';

/** 播放状态：播放按钮据此显示「播放 / 暂停 / 继续播放 / 加载中」 */
export type PlayStatus = 'idle' | 'loading' | 'buffering' | 'playing' | 'paused' | 'ended' | 'error';

/** 循环方式：不循环 / 列表循环 / 单曲循环 */
export type RepeatMode = 'off' | 'all' | 'one';

/** 旧配置迁移：high 实际是 128k，映射到 standard。 */
function normalizeQuality(raw: string): Quality {
  if (raw === 'high') return 'standard';
  if ((QUALITY_ORDER as string[]).includes(raw)) return raw as Quality;
  return 'super';
}

function readLS(key: string): string {
  try {
    return localStorage.getItem(key) ?? '';
  } catch {
    return '';
  }
}

function writeLS(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    /* 隐私模式忽略 */
  }
}

function readShuffle(): boolean {
  const v = readLS('shuffle');
  if (v === '1' || v === '0') return v === '1';
  return readLS('play_mode') === 'shuffle';
}

function readRepeat(): RepeatMode {
  const v = readLS('repeat');
  if (v === 'off' || v === 'all' || v === 'one') return v;
  const old = readLS('play_mode');
  if (old === 'repeat_all') return 'all';
  if (old === 'repeat_one') return 'one';
  return 'off';
}

/** 播放器全局状态（Svelte 5 runes） */
export const player = $state({
  current: null as Track | null,
  queue: [] as Track[],
  index: -1,
  playing: false,
  loading: false,
  status: 'idle' as PlayStatus,
  src: '',
  progress: 0, // 秒
  duration: 0, // 秒
  volume: 1,
  quality: normalizeQuality(readLS('quality')),
  /** 当前实际档位（可能因服务端降级而不同于 player.quality） */
  actualQuality: 'standard' as Quality | 'original',
  actualFormat: null as AudioFormat | null,
  /** 服务端是否校验过这条直链（决定音质标签要不要带「未校验」） */
  actualVerified: false,
  /** 实际音源：local（本地文件）/ s3（网盘）/ kuwo / netease / kuwo-bridge */
  via: '',
  degraded: false,
  /** 全局六档能力（后三档当前不可用） */
  capabilities: [] as QualityCapability[],
  /** 当前曲目的可播档位探测结果 */
  qualities: null as TrackQualities | null,
  qualitiesLoading: false,
  error: '' as string,
  prefetch: null as PlaybackPrefetchStatus | null,
  /** 随机播放（和循环相互独立，和 Apple Music 一致） */
  shuffle: readShuffle(),
  /** 循环方式 */
  repeat: readRepeat() as RepeatMode,
  /** 播放列表弹窗是否展开 */
  queueOpen: false,
  /** 音量面板是否展开 */
  volumeOpen: false,
  /** 静音前的音量，用于恢复 */
  lastVolume: 1,
  /** 歌词页是否展开 */
  lyricsOpen: false,
  lyrics: [] as LyricLine[],
  lyricsLoading: false,
  lyricsError: '',
});

type Listener = (action: 'load' | 'play' | 'pause' | 'seek', value?: number) => void;
let listener: Listener | null = null;

/** 防止「点了 A，A 的请求还没回来又点 B，结果 A 的响应把 B 顶掉」 */
let playToken = 0;
let lyricToken = 0;
const lyricCache = new Map<string, LyricLine[]>();

/** App.svelte 注册音频元素的桥接 */
export function bindAudio(fn: Listener) {
  listener = fn;
}

export function setPreferredQuality(raw: string) {
  player.quality = normalizeQuality(raw);
}

export async function loadQualityCapabilities() {
  try {
    player.capabilities = await api.qualityCapabilities();
  } catch {
    /* 取不到能力时按默认三档处理 */
  }
}

function applySource(src: PlayerSource) {
  player.src = src.url;
  player.via = src.via;
  player.actualQuality = src.quality === 'original' ? 'original' : (src.quality as Quality);
  player.actualFormat = src.format;
  player.actualVerified = !!src.verified;
  player.degraded = src.degraded;
}

let requestedCacheSource = '';
let prefetchRun = 0;
let reportedPrefetch = '';

function queuePlaybackCache(track: Track) {
  requestedCacheSource = player.src;
  void api.playbackCacheQueue(track).catch(() => {});
}

export function maybeCachePlayback(audio: HTMLAudioElement) {
  const track = player.current;
  if (!track || !isCloudProvider(player.via) || audio.currentSrc !== player.src
    || !Number.isFinite(audio.duration) || audio.duration <= 0
    || audio.seeking || audio.paused || requestedCacheSource === player.src) return;
  let playedSeconds = 0;
  for (let i = 0; i < audio.played.length; i++) {
    playedSeconds += audio.played.end(i) - audio.played.start(i);
  }
  if (playedSeconds < audio.duration / 3) return;
  queuePlaybackCache(track);
}

async function watchPrefetch(track: Track, token: number, run: number) {
  let status: PlaybackPrefetchStatus;
  try {
    status = await api.playerPrefetch(track);
  } catch {
    return;
  }
  for (let attempt = 0; attempt < 180; attempt++) {
    if (token !== playToken || run !== prefetchRun || !sameTrack(player.current, track)) return;
    player.prefetch = status;
    if (status.state === 'done') {
      const effective = prefetchGuardTimes(status, player.duration).effectiveEndSec;
      if (effective !== null) {
        const key = `${track.provider}:${track.id}`;
        if (reportedPrefetch !== key) {
          reportedPrefetch = key;
          showToast(
            t('预读发现文件实际音频只有约 {seconds} 秒，播放到实际结尾后会切歌。', {
              seconds: Math.round(effective),
            }),
            5000
          );
        }
        if (player.duration > effective) player.duration = effective;
      }
      return;
    }
    if (status.state === 'failed') {
      const percent =
        status.total_bytes > 0
          ? Math.min(100, Math.round((status.read_bytes / status.total_bytes) * 100))
          : 0;
      showToast(
        t('文件预读在 {percent}% 处失败；播放到该位置若卡住会自动切歌，源文件不会删除。', {
          percent,
        }),
        5000
      );
      return;
    }
    if (status.state !== 'reading') return;
    await new Promise((resolve) => setTimeout(resolve, 600));
    if (token !== playToken || run !== prefetchRun || !sameTrack(player.current, track)) return;
    try {
      const next = await api.playerPrefetchStatus(track);
      if (!next) return;
      status = next;
    } catch {
      return;
    }
  }
}

function schedulePrefetch(track: Track, token: number, via: string, run: number) {
  if (via !== 'local' && via !== 'cache') return;
  setTimeout(() => {
    if (token !== playToken || run !== prefetchRun || !sameTrack(player.current, track)) return;
    void watchPrefetch(track, token, run);
  }, 2000);
}

/**
 * 当前实际档位的展示文案。
 *
 * 存的是「格式 + 是否校验」这几个事实，文案在模板里现算，语言切换后跟着变。
 */
export function actualLabelText(): string {
  // 还没取到直链时没有标签可标（恢复上次播放、刚开播的瞬间）
  if (!player.src) return '';
  const base = formatLabel(player.actualFormat) || t(qualityLabel(player.actualQuality));
  if (player.actualQuality === 'original' || player.actualFormat?.codec === 'unknown') return t('原文件');
  if (player.actualVerified || isCloudProvider(player.via)) return base;
  return t('{label}（未校验）', { label: base });
}

let qualityToken = 0;

/** 探测当前曲目可播档位；列表已带 MINFO 时直接用。 */
export async function refreshTrackQualities(track: Track | null) {
  if (!track) {
    player.qualities = null;
    return;
  }
  if (isCloudProvider(track.provider)) {
    player.qualities = {
      available: track.available_qualities ?? [],
      has_advanced: false,
      known: true,
    };
    return;
  }
  if ((track.available_qualities?.length ?? 0) > 0) {
    player.qualities = {
      available: track.available_qualities ?? [],
      has_advanced: !!track.has_advanced,
      known: true,
    };
    return;
  }

  const token = ++qualityToken;
  player.qualitiesLoading = true;
  try {
    const q = await api.trackQualities(track);
    if (token === qualityToken) player.qualities = q;
  } catch {
    if (token === qualityToken) {
      player.qualities = {
        available: [],
        has_advanced: !!track.has_advanced,
        known: false,
      };
    }
  } finally {
    if (token === qualityToken) player.qualitiesLoading = false;
  }
}

/** 当前曲目的 6 项音质选择（含禁用原因）。 */
export function currentQualityChoices() {
  return qualityChoices(player.current, player.capabilities, player.qualities, player.quality);
}

/**
 * 某些 WebView 不支持 FLAC（或直链被拒）时，退回 320k，避免直接黑屏报错。
 * 返回 false 表示当前曲目没有可用的 320k 备选。
 */
export async function fallbackFromLossless(): Promise<boolean> {
  if (player.quality !== 'lossless') return false;
  const choice = currentQualityChoices().find((c) => c.value === 'super');
  if (!choice || choice.disabled) return false;
  return setQuality('super');
}

function setStatus(s: PlayStatus) {
  player.status = s;
  player.playing = s === 'playing';
  player.loading = s === 'loading' || s === 'buffering';
}

function sameTrack(a: Track | null, b: Track | null): boolean {
  return !!a && !!b && a.provider === b.provider && a.id === b.id;
}

function isMissingLocalFileError(error: unknown): boolean {
  return String(error).includes(MISSING_LOCAL_FILE_ERROR);
}

const pendingMissingPrompts = new Set<string>();

async function confirmRemoveMissingTrack(track: Track): Promise<boolean> {
  const message = t('找不到「{title}」的音频文件，可能已被移动或删除。是否删除歌曲条目？', {
    title: track.title,
  });
  const title = t('歌曲文件不存在');
  try {
    return await ask(message, { title, kind: 'warning' });
  } catch {
    return window.confirm(`${title}\n\n${message}`);
  }
}

async function offerRemoveMissingTrack(track: Track) {
  const key = `${track.provider}:${track.id}`;
  if (pendingMissingPrompts.has(key)) return;
  pendingMissingPrompts.add(key);
  try {
    if (!(await confirmRemoveMissingTrack(track))) return;
    await api.localMusicRemove(track.id);
    const index = player.queue.findIndex(
      (item) => item.provider === track.provider && item.id === track.id
    );
    if (index >= 0) removeAt(index);
    window.dispatchEvent(new Event(LOCAL_MUSIC_CHANGED_EVENT));
  } catch (error) {
    player.error = t('删除本地歌曲条目失败：{err}', { err: String(error) });
  } finally {
    pendingMissingPrompts.delete(key);
  }
}

/** 上次播放位置：本地缓存，只用于「下次打开时恢复」，不会自动播放 */
interface PlaybackRecordV1 {
  v: 1;
  current: Track;
  queue: Track[];
  index: number;
  progress: number;
  duration: number;
  at: number;
}

const PLAYBACK_KEY = 'playback';
const POSITION_KEY = 'playback.position';
const PLAYBACK_QUEUE_MAX = 500;
let lastPersistAt = 0;
/** 流加载完成后需要跳到的位置；由 App 在 loadedmetadata 里取走 */
let pendingSeek: { seconds: number; autoplay: boolean } | null = null;

function isTrack(x: unknown): x is Track {
  const t = x as Track;
  return !!t && typeof t.provider === 'string' && typeof t.id === 'string' && typeof t.title === 'string';
}

function restorePlayback() {
  try {
    const raw = readLS(PLAYBACK_KEY);
    if (!raw) return;
    const rec = JSON.parse(raw) as Partial<PlaybackRecordV1>;
    if (!rec || !isTrack(rec.current) || !Array.isArray(rec.queue)) return;

    const current = trackForStorage(rec.current);
    const cleaned = rec.queue.map((track) => isTrack(track) ? trackForStorage(track) : track);
    if (current !== rec.current || cleaned.some((track, i) => track !== rec.queue![i])) {
      writeLS(PLAYBACK_KEY, JSON.stringify({ ...rec, current, queue: cleaned }));
    }
    const queue = cleaned.filter(isTrack);
    if (!queue.some((t) => sameTrack(t, current))) queue.unshift(current);
    let index = typeof rec.index === 'number' ? rec.index : -1;
    if (index < 0 || index >= queue.length || !sameTrack(queue[index], current)) {
      index = queue.findIndex((t) => sameTrack(t, current));
    }
    if (index < 0) return;

    const duration = Number(rec.duration) || queue[index].duration_sec || 0;
    let progress = Math.max(0, Number(rec.progress) || 0);
    const position = readLS(POSITION_KEY);
    if (position) {
      try {
        const saved = JSON.parse(position);
        if (saved.provider === current.provider && saved.id === current.id && saved.at > (rec.at ?? 0)
          && Number.isFinite(saved.progress)) progress = Math.max(0, saved.progress);
      } catch { /* 独立进度损坏时仍恢复队列 */ }
    }
    // 上次关在结尾附近时，从 0 开始，避免一按播放就结束
    if (duration > 0 && progress > duration - 2) progress = 0;
    if (duration > 0) progress = Math.min(progress, duration);

    player.queue = queue;
    player.index = index;
    player.current = queue[index];
    player.duration = duration;
    player.progress = progress;
    player.src = '';
    setStatus('paused');
    // 上次播放的网盘曲目，封面直链可能已经过期
    void refreshTrackCover(queue[index]);
  } catch {
    /* 记录损坏就当没有 */
  }
}

/**
 * 保存播放记录。平时只写进度，节流 2 秒；pause / 切歌 / 页面隐藏时传 force。
 * 只存当前曲目、队列、进度和时长，音量/音质/随机/循环各自已有持久化。
 */
export function persistPlayback(force = false) {
  if (!player.current) return;
  const now = Date.now();
  if (!force && now - lastPersistAt < 2000) return;
  lastPersistAt = now;

  if (!force) {
    const { provider, id } = player.current;
    writeLS(POSITION_KEY, JSON.stringify({ provider, id, progress: player.progress, at: now }));
    return;
  }

  let queue = player.queue.length ? player.queue : [player.current];
  let index = player.index;
  if (index < 0 || index >= queue.length) {
    index = queue.findIndex((t) => sameTrack(t, player.current));
  }
  if (index < 0) {
    queue = [player.current];
    index = 0;
  }
  if (queue.length > PLAYBACK_QUEUE_MAX) {
    const start = Math.max(
      0,
      Math.min(index - Math.floor(PLAYBACK_QUEUE_MAX / 2), queue.length - PLAYBACK_QUEUE_MAX)
    );
    queue = queue.slice(start, start + PLAYBACK_QUEUE_MAX);
    index -= start;
  }

  const rec: PlaybackRecordV1 = {
    v: 1,
    current: trackForStorage(player.current),
    queue: queue.map(trackForStorage),
    index,
    progress: player.progress,
    duration: player.duration || player.current.duration_sec || 0,
    at: now,
  };
  writeLS(PLAYBACK_KEY, JSON.stringify(rec));
}

export function clearPersistedPlayback() {
  try {
    localStorage.removeItem(PLAYBACK_KEY);
    localStorage.removeItem(POSITION_KEY);
    lastPersistAt = 0;
  } catch {
    /* ignore */
  }
}

/** App 在 audio.loadedmetadata 里取走待恢复的进度，执行 seek + play */
export function consumePendingSeek() {
  const s = pendingSeek;
  pendingSeek = null;
  return s;
}

/** 让超时后才返回的请求、媒体事件和待执行的 seek 一起失效。 */
export function failPlayback(message: string) {
  playToken++;
  pendingSeek = null;
  player.src = '';
  player.error = message;
  setStatus('error');
  listener?.('pause');
  persistPlayback(true);
}

restorePlayback();

/** 由真实 <audio> 事件回写状态：不要在别处硬写 playing */
export function syncPlayback(state: 'playing' | 'buffering' | 'paused' | 'error') {
  if (state !== 'paused') {
    if (player.status !== state) setStatus(state);
  } else if (player.status === 'playing' || player.loading) {
    setStatus('paused');
  }
}

/** 当前曲目是否处于「加载中」 */
export function isLoadingTrack(track: Track): boolean {
  return (
    !!player.current &&
    sameTrack(player.current, track) &&
    (player.status === 'loading' || player.loading)
  );
}

export function isCurrent(track: Track): boolean {
  return sameTrack(player.current, track);
}

/** 主按钮的语义标签 */
export function playButtonLabel(): string {
  if (!player.current) return t('播放');
  switch (player.status) {
    case 'loading':
      return t('加载中');
    case 'playing':
    case 'buffering':
      return t('暂停');
    case 'paused':
      return t('继续播放');
    case 'ended':
      return t('重新播放');
    case 'error':
      return t('重试');
    default:
      return t('播放');
  }
}

export function setShuffle(on: boolean) {
  player.shuffle = on;
  writeLS('shuffle', on ? '1' : '0');
}

export function toggleShuffle() {
  setShuffle(!player.shuffle);
}

export function setRepeat(r: RepeatMode) {
  player.repeat = r;
  writeLS('repeat', r);
}

/** 循环按钮：不循环 → 列表循环 → 单曲循环 → 不循环 */
export function cycleRepeat() {
  setRepeat(player.repeat === 'off' ? 'all' : player.repeat === 'all' ? 'one' : 'off');
}

/** 切换音质：持久化 + 若正在播放则按新音质重新取流（保持进度）。 */
export async function setQuality(q: Quality): Promise<boolean> {
  const choice = currentQualityChoices().find((c) => c.value === q);
  if (!choice || choice.disabled) return false;

  const token = playToken;
  try {
    await api.qualitySet(q);
  } catch (e) {
    if (token === playToken) player.error = String(e);
    return false;
  }
  player.quality = q;
  if (token !== playToken || !player.current) return false;
  const autoplay = player.playing || player.loading;
  await startAt(player.index, { fromSec: player.progress, autoplay });
  return token + 1 === playToken && !player.error;
}

function markUnavailable(track: Track) {
  const t = player.queue.find((x) => x.provider === track.provider && x.id === track.id);
  if (t) t.availability = 'unavailable';
}

/**
 * 签名直链还剩多少秒过期；不是签名直链（普通 CDN 图片）返回 Infinity。
 * 用来判断队列里这份封面还能不能直接用。
 */
function coverTtlSec(url: string | null | undefined): number {
  if (!url) return -1;
  if (!url.includes('X-Amz-Signature')) return Infinity;
  const date = url.match(/X-Amz-Date=(\d{8}T\d{6}Z)/)?.[1];
  const ttl = url.match(/X-Amz-Expires=(\d+)/)?.[1];
  if (!date || !ttl) return Infinity;
  const at = Date.UTC(
    Number(date.slice(0, 4)),
    Number(date.slice(4, 6)) - 1,
    Number(date.slice(6, 8)),
    Number(date.slice(9, 11)),
    Number(date.slice(11, 13)),
    Number(date.slice(13, 15))
  );
  return at / 1000 + Number(ttl) - Date.now() / 1000;
}

/**
 * 网盘曲目的封面是后端签的临时直链（6 小时过期），队列里的对象可能来自
 * 几小时前的列表；快过期/已过期就重签一次，避免播放条/歌词页显示裂图。
 * 直链还有富余时不打扰网盘。
 */
export async function refreshTrackCover(track: Track, local = false) {
  const localTrack = track.provider === 'local';
  if (!localTrack && !isCloudProvider(track.provider)) return;
  if (!localTrack && !local && coverTtlSec(track.cover) > 300) return;
  try {
    const { id, provider } = track;
    const fresh = await api.s3Cover(id, provider);
    if (player.current?.id !== id || player.current.provider !== provider) return;
    if (fresh) {
      player.current.cover = fresh;
    } else if (localTrack || coverTtlSec(player.current.cover) <= 300) {
      // 网盘里没有封面，留空让界面走占位图，别挂一张过期直链
      player.current.cover = null;
    }
  } catch {
    /* 网盘暂时不可用就沿用旧直链 */
  }
}

/** 直链失效后重试时记住是哪首，同一首只自动重试一次 */
let recoveredKey = '';

/**
 * 从队列第 i 首开始；fromSec > 0 用于恢复上次进度（等 metadata 后再 seek + play）。
 * `force` 跳过 resolve 缓存，`retry` 表示这是「直链过期后的一次自动重试」。
 */
async function startAt(i: number, {
  fromSec = 0, force = false, retry = false, autoplay = true, allowLocal = !retry,
}: { fromSec?: number; force?: boolean; retry?: boolean; autoplay?: boolean; allowLocal?: boolean } = {}) {
  const track = player.queue[i];
  if (!track) return;
  if (!retry) recoveredKey = '';
  const token = ++playToken;
  pendingSeek = null;
  listener?.('pause');
  const resume = fromSec > 0;
  player.index = i;
  player.current = track;
  player.error = '';
  player.progress = resume ? fromSec : 0;
  player.duration = track.duration_sec || 0;
  player.src = '';
  player.actualVerified = false;
  player.via = '';
  player.actualFormat = null;
  player.degraded = false;
  player.qualities = null;
  player.prefetch = null;
  const prefetchRunAtStart = ++prefetchRun;
  setStatus('loading');
  persistPlayback(true);
  void loadLyrics(track);
  void refreshTrackQualities(track);

  try {
    let src: PlayerSource;
    try {
      src = await api.playerOpen(track, player.quality, force, allowLocal);
    } catch (error) {
      if (token !== playToken || isMissingLocalFileError(error) || track.provider === 'local' || force) throw error;
      // 直链可能是缓存里的过期地址，强制刷新一次
      src = await api.playerOpen(track, player.quality, true, allowLocal);
    }
    if (token !== playToken) return; // 已经被更新的点击顶替
    applySource(src);
    schedulePrefetch(track, token, src.via, prefetchRunAtStart);
    void refreshTrackCover(track, src.via === 'local' || src.via === 'cache');
    pendingSeek = resume || !autoplay ? { seconds: fromSec, autoplay } : null;
    listener?.('load');
    if (pendingSeek) {
      // App 的 loadedmetadata 会取走 pendingSeek：先 seek 到上次位置，再播放
      return;
    }
    // load 后再 play，避免 WebView 上偶发的播放被忽略
    setTimeout(() => {
      if (token !== playToken) return;
      listener?.('play');
    }, 30);
  } catch (e) {
    if (token !== playToken) return;
    pendingSeek = null;
    const msg = String(e);
    const missingLocal = track.provider === 'local' && isMissingLocalFileError(msg);
    player.error = missingLocal
      ? t('本地歌曲文件不存在：{title}', { title: track.title })
      : msg.includes('unavailable')
        ? t('这首曲目在各音质档位都没取到完整音频')
        : msg;
    setStatus('error');
    if (missingLocal) {
      void offerRemoveMissingTrack(track);
    } else {
      markUnavailable(track);
    }
  }
}

/**
 * 音频元素报错时的兜底：丢掉旧直链，换一条新的，从当前进度继续。
 * 同一首只自动重试一次，第二次失败就把错误如实显示出来。
 */
export function recoverSource(reason: 'error' | 'stall' = 'error') {
  const track = player.current;
  if (!track) return false;
  const key = `${track.provider}:${track.id}`;
  if (recoveredKey === key) return false;
  recoveredKey = key;
  // 只有本地副本本身报错才跳过它。网盘流中断时可能已经下载或缓存完成。
  void startAt(Math.max(0, player.index), {
    fromSec: player.progress, force: true, retry: true,
    allowLocal: reason === 'stall' || isCloudProvider(player.via),
  });
  return true;
}

export async function playTrack(track: Track, queue?: Track[]) {
  if (queue && queue.length) {
    player.queue = [...queue];
    const i = player.queue.findIndex(
      (t) => t.id === track.id && t.provider === track.provider
    );
    player.index = i >= 0 ? i : 0;
  } else {
    const i = player.queue.findIndex(
      (t) => t.id === track.id && t.provider === track.provider
    );
    if (i >= 0) {
      player.index = i;
    } else if (player.index >= 0 && player.queue.length) {
      // 不在队列里就插到当前曲目后面，保持「从列表点播」的直觉
      const at = Math.min(player.index + 1, player.queue.length);
      player.queue.splice(at, 0, track);
      player.index = at;
    } else {
      player.queue = [track];
      player.index = 0;
    }
  }
  await startAt(player.index);
}

function replayCurrent() {
  // 播放期间可能已生成下载或完整缓存，交给 player_open 按现有优先级重新选源。
  if (isCloudProvider(player.via) || player.via === 'cache') {
    void startAt(player.index);
    return;
  }
  listener?.('seek', 0);
  player.progress = 0;
  listener?.('play');
}

/** 播放/暂停/继续 —— 单一入口，按当前状态决定动作 */
export function toggle() {
  if (!player.current) return;
  if (player.status === 'loading') return;
  if (player.status === 'playing' || player.status === 'buffering') {
    listener?.('pause');
    setStatus('paused');
    return;
  }
  if (!player.src) {
    // 出错后重试、或恢复了上次记录还没取流：从当前进度继续。
    // 强制刷新旧直链，仍优先使用本地下载或完整缓存。
    void startAt(Math.max(0, player.index), { fromSec: player.progress, force: true });
    return;
  }
  if (player.status === 'ended') return replayCurrent();
  listener?.('play');
}

export function seek(sec: number) {
  listener?.('seek', sec);
  player.progress = sec;
  persistPlayback();
}

export function setVolume(v: number) {
  player.volume = Math.max(0, Math.min(1, v));
  writeLS('volume', String(player.volume));
}

/** 音量面板开关（与播放列表互斥，避免两个浮层叠在一起） */
export function toggleVolume() {
  player.volumeOpen = !player.volumeOpen;
  if (player.volumeOpen) player.queueOpen = false;
}

export function closeVolume() {
  player.volumeOpen = false;
}

/** 点喇叭：有声音就静音，静音就在原音量恢复 */
export function toggleMute() {
  if (player.volume > 0) {
    player.lastVolume = player.volume;
    setVolume(0);
  } else {
    setVolume(player.lastVolume > 0 ? player.lastVolume : 0.8);
  }
}

/** 队列导航规则来自 packages/shared（与 mobile 共用，别在这里改语义） */
function navState() {
  return {
    length: player.queue.length,
    index: player.index,
    shuffle: player.shuffle,
    repeat: player.repeat,
  };
}

/** 自然结束时的下一首（shuffle 随机、repeat=all 回开头、off 到底停） */
function nextIndex(): number | null {
  return nextIndexOnEnded(navState());
}

/** 手动下一首：总是有下一步（到头回到第一首） */
export function next() {
  const i = nextIndexManual(navState());
  if (i === null) return;
  void startAt(i);
}

export function prev() {
  const i = prevIndexManual(navState());
  if (i === null) return;
  void startAt(i);
}

/** 音频自然播放结束：单曲循环自己重开，其余按循环方式决定下一步 */
export function onEnded() {
  if (player.repeat === 'one') return replayCurrent();
  const i = nextIndex();
  if (i === null) {
    player.progress = player.duration;
    setStatus('ended');
    return;
  }
  void startAt(i);
}

/** 跳到播放列表第 i 首 */
export function jumpTo(i: number) {
  if (i < 0 || i >= player.queue.length) return;
  void startAt(i);
}

export function removeAt(i: number) {
  const result = queueAfterRemove(player.queue, player.index, i);
  if (!result) return;
  player.queue = result.queue;
  player.index = result.index;

  if (result.queue.length === 0) {
    clearQueue();
    return;
  }
  if (result.playTarget !== null) {
    void startAt(result.playTarget);
  } else {
    persistPlayback(true);
  }
}

export function clearQueue() {
  playToken++;
  prefetchRun++;
  pendingSeek = null;
  listener?.('pause');
  player.queue = [];
  player.index = -1;
  player.current = null;
  player.src = '';
  player.progress = 0;
  player.duration = 0;
  player.error = '';
  player.prefetch = null;
  player.lyrics = [];
  player.queueOpen = false;
  player.volumeOpen = false;
  clearPersistedPlayback();
  setStatus('idle');
}

/** 曲目是否已在播放列表里 */
export function inQueue(track: Track): boolean {
  return player.queue.some((t) => t.provider === track.provider && t.id === track.id);
}

/** 追加到播放列表末尾；没有正在播放的曲目时直接开播 */
export function addToQueue(track: Track): boolean {
  if (inQueue(track)) return false;
  if (!player.current || player.queue.length === 0) {
    void playTrack(track);
    return true;
  }
  player.queue.push(track);
  persistPlayback(true);
  return true;
}

/** 插到当前曲目后面；如果它已经在别的位置，先挪过来 */
export function playNext(track: Track) {
  if (!player.current || player.queue.length === 0) {
    void playTrack(track);
    return;
  }
  if (sameTrack(player.current, track)) return;
  const result = queueInsertAfterCurrent(
    player.queue,
    player.index,
    track,
    (a, b) => a.provider === b.provider && a.id === b.id
  );
  player.queue = result.queue;
  player.index = result.index;
  persistPlayback(true);
}

/** 刚关掉播放列表的时间点：连点两下时，第二次不应该马上又把它打开 */
let lastQueueCloseAt = 0;
const QUEUE_REOPEN_GUARD = 220;

export function openQueue() {
  player.queueOpen = true;
  player.volumeOpen = false;
}

export function toggleQueue() {
  if (!player.queueOpen) {
    // 关闭动画还在走的时候（~180ms）忽略重新打开，避免「开了又关、关了又开」
    if (Date.now() - lastQueueCloseAt < QUEUE_REOPEN_GUARD) return;
    player.queueOpen = true;
    player.volumeOpen = false;
    return;
  }
  closeQueue();
}

export function closeQueue() {
  if (player.queueOpen) lastQueueCloseAt = Date.now();
  player.queueOpen = false;
}

export function restoreVolume() {
  const v = Number(readLS('volume'));
  if (!Number.isNaN(v) && v >= 0 && v <= 1 && readLS('volume') !== '') player.volume = v;
}

// ---------- 歌词 ----------

/** 拉取歌词（带内存缓存），播放时自动预取 */
export async function loadLyrics(track: Track) {
  const key = `${track.provider}:${track.id}`;
  const token = ++lyricToken;
  const cached = lyricCache.get(key);
  if (cached) {
    player.lyrics = cached;
    player.lyricsError = '';
    player.lyricsLoading = false;
    return;
  }
  player.lyrics = [];
  player.lyricsError = '';
  player.lyricsLoading = true;
  try {
    const d = await api.detail(track.provider, track);
    if (token !== lyricToken) return;
    lyricCache.set(key, d.lyrics);
    player.lyrics = d.lyrics;
  } catch (e) {
    if (token !== lyricToken) return;
    player.lyrics = [];
    player.lyricsError = String(e);
  } finally {
    if (token === lyricToken) player.lyricsLoading = false;
  }
}

export function openLyrics() {
  if (!player.current) return;
  player.queueOpen = false;
  player.volumeOpen = false;
  player.lyricsOpen = true;
  void loadLyrics(player.current);
}

export function closeLyrics() {
  player.lyricsOpen = false;
}
