/** 音频元素长时间没有前进时，决定结束当前曲目还是重新取流。 */

export type StallAction = 'none' | 'end' | 'refresh' | 'timeout';

/** 只计算包含当前位置的连续缓冲。拖动后，远处的缓冲段不能用于判断解码是否停住。 */
export function continuousBufferEnd(ranges: TimeRanges, position: number): number {
  for (let i = 0; i < ranges.length; i++) {
    if (ranges.start(i) <= position && ranges.end(i) >= position) return ranges.end(i);
  }
  return position;
}

/** 换源、暂停和拖动都打断之前的计时。加载时忽略旧音频元素的时间。 */
export class PlaybackClock {
  private phase = '';
  private position = -1;
  private since = 0;

  reset() {
    this.phase = '';
  }

  elapsed(now: number, phase: 'loading' | 'seeking' | 'playing', position: number) {
    if (this.phase !== phase || Math.abs(position - this.position) >= 0.05) {
      this.phase = phase;
      this.position = position;
      this.since = now;
    }
    return now - this.since;
  }
}

export interface StallSnapshot {
  currentTime: number;
  duration: number;
  bufferedEnd: number;
  stalledMs: number;
  local?: boolean;
  seeking?: boolean;
  loading?: boolean;
  /** 预读扫描得到的实际音频结束位置。 */
  effectiveEndSec?: number | null;
  /** 预读失败位置按文件比例折算出的播放时间。 */
  prefetchFailedAtSec?: number | null;
}

const LOCAL_STALL_MS = 3_000;
const LOCAL_LOAD_MS = 8_000;
const END_STALL_MS = 8_000;
const REFRESH_STALL_MS = 20_000;
const PREFETCH_STALL_MS = 3_000;

function tailSeconds(duration: number): number {
  return Math.min(10, Math.max(2, duration * 0.02));
}

export interface PrefetchTimingSource {
  state: string;
  analysis_error?: string | null;
  total_bytes: number;
  failed_offset: number | null;
  declared_duration_sec: number | null;
  effective_duration_sec: number | null;
}

export interface PrefetchGuardTimes {
  effectiveEndSec: number | null;
  failedAtSec: number | null;
}

/**
 * 把预读结果折算成播放时间。
 *
 * 失败位置只能按字节比例估算；只有声明时长比实际音频多 2 秒以上时才采用
 * 实际结尾，避免正常编码器补齐被误判成坏文件。
 */
export function prefetchGuardTimes(
  prefetch: PrefetchTimingSource | null,
  duration: number
): PrefetchGuardTimes {
  if (!prefetch) return { effectiveEndSec: null, failedAtSec: null };
  const declared = Number.isFinite(duration) && duration > 0
    ? duration
    : prefetch.declared_duration_sec;
  const effective = prefetch.effective_duration_sec;
  const effectiveEndSec =
    prefetch.state === 'done' &&
    !prefetch.analysis_error &&
    Number.isFinite(effective) &&
    effective !== null &&
    effective >= 5 &&
    Number.isFinite(declared) &&
    declared !== null &&
    declared > effective + 2
      ? effective
      : null;
  const failedAtSec =
    prefetch.state === 'failed' &&
    prefetch.failed_offset !== null &&
    prefetch.failed_offset > 0 &&
    prefetch.total_bytes > 0 &&
    Number.isFinite(declared) &&
    declared !== null &&
    declared > 0
      ? Math.min(declared, (prefetch.failed_offset / prefetch.total_bytes) * declared)
      : null;
  return { effectiveEndSec, failedAtSec };
}

export function stalledPlaybackAction({
  currentTime,
  duration,
  bufferedEnd,
  stalledMs,
  local = false,
  seeking = false,
  loading = false,
  effectiveEndSec,
  prefetchFailedAtSec,
}: StallSnapshot): StallAction {
  if (
    !Number.isFinite(currentTime) ||
    !Number.isFinite(bufferedEnd) ||
    !Number.isFinite(stalledMs) ||
    stalledMs <= 0
  ) {
    return 'none';
  }
  // 尚未拿到地址或元数据时，媒体元素可能一直处于 paused，不能靠播放进度恢复。
  if (loading) {
    return stalledMs >= (local ? LOCAL_LOAD_MS : REFRESH_STALL_MS) ? 'timeout' : 'none';
  }
  if (seeking) {
    return stalledMs >= (local ? LOCAL_LOAD_MS : REFRESH_STALL_MS) ? 'refresh' : 'none';
  }
  if (
    Number.isFinite(effectiveEndSec) &&
    effectiveEndSec != null &&
    effectiveEndSec > 0 &&
    currentTime >=
      effectiveEndSec -
        (Number.isFinite(duration) && duration > 0
          ? Math.min(5, Math.max(1, duration * 0.01))
          : 1) &&
    stalledMs >= PREFETCH_STALL_MS
  ) {
    return 'end';
  }
  if (
    Number.isFinite(prefetchFailedAtSec) &&
    prefetchFailedAtSec != null &&
    prefetchFailedAtSec > 0 &&
    stalledMs >= PREFETCH_STALL_MS
  ) {
    const span = Number.isFinite(duration) && duration > 0 ? duration : 60;
    const margin = Math.min(30, Math.max(5, span * 0.1));
    if (Math.abs(currentTime - prefetchFailedAtSec) <= margin) {
      return 'end';
    }
  }
  if (Number.isFinite(duration) && duration > 0 && currentTime > 0 &&
      currentTime >= duration - tailSeconds(duration)) {
    return stalledMs >= END_STALL_MS ? 'end' : 'none';
  }
  // 歌曲中段，即便已有缓冲也不能推断曲终。慢速网盘仍给足缓冲时间。
  const wait = local ? LOCAL_STALL_MS : bufferedEnd > currentTime + 2 ? 8_000 : REFRESH_STALL_MS;
  return stalledMs >= wait ? 'refresh' : 'none';
}
