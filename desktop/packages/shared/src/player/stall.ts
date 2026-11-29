/** 音频元素长时间没有前进时，决定结束当前曲目还是重新取流。 */

export type StallAction = 'none' | 'end' | 'refresh';

export interface StallSnapshot {
  currentTime: number;
  duration: number;
  bufferedEnd: number;
  stalledMs: number;
  /** 预读扫描得到的实际音频结束位置。 */
  effectiveEndSec?: number | null;
  /** 预读失败位置按文件比例折算出的播放时间。 */
  prefetchFailedAtSec?: number | null;
}

const END_STALL_MS = 8_000;
const REFRESH_STALL_MS = 20_000;
const PREFETCH_STALL_MS = 3_000;

function tailSeconds(duration: number): number {
  return Math.min(10, Math.max(2, duration * 0.02));
}

export interface PrefetchTimingSource {
  state: string;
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
  if (
    Number.isFinite(effectiveEndSec) &&
    effectiveEndSec !== null &&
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
    prefetchFailedAtSec !== null &&
    prefetchFailedAtSec > 0 &&
    stalledMs >= PREFETCH_STALL_MS
  ) {
    const span = Number.isFinite(duration) && duration > 0 ? duration : 60;
    const margin = Math.min(30, Math.max(5, span * 0.1));
    if (Math.abs(currentTime - prefetchFailedAtSec) <= margin) {
      return 'end';
    }
  }
  if (stalledMs >= END_STALL_MS && bufferedEnd > currentTime + 2) {
    return 'end';
  }
  if (!Number.isFinite(duration) || duration <= 0) {
    return stalledMs >= REFRESH_STALL_MS ? 'refresh' : 'none';
  }
  if (stalledMs >= END_STALL_MS && currentTime >= duration - tailSeconds(duration)) {
    return 'end';
  }
  return stalledMs >= REFRESH_STALL_MS ? 'refresh' : 'none';
}
