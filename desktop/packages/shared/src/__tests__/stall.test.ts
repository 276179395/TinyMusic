import { describe, expect, it } from 'vitest';
import { continuousBufferEnd, PlaybackClock, prefetchGuardTimes, stalledPlaybackAction } from '../player/stall';

describe('stalledPlaybackAction', () => {
  it('ignores normal progress', () => {
    expect(
      stalledPlaybackAction({ currentTime: 10, duration: 180, bufferedEnd: 12, stalledMs: 0 })
    ).toBe('none');
  });

  it('ends a track that stopped near its duration', () => {
    expect(
      stalledPlaybackAction({
        currentTime: 177,
        duration: 180,
        bufferedEnd: 180,
        stalledMs: 8_000,
      })
    ).toBe('end');
  });

  it('reopens instead of ending a buffered track in the middle', () => {
    const snapshot = { currentTime: 90, duration: 600, bufferedEnd: 130, stalledMs: 8_000 };
    expect(stalledPlaybackAction(snapshot)).toBe('refresh');
    expect(stalledPlaybackAction({ ...snapshot, local: true, stalledMs: 2_999 })).toBe('none');
    expect(stalledPlaybackAction({ ...snapshot, local: true, stalledMs: 3_000 })).toBe('refresh');
    expect(stalledPlaybackAction({ ...snapshot, local: true, bufferedEnd: 90, stalledMs: 3_000 })).toBe('refresh');
  });

  it('does not count a disjoint range as playable data', () => {
    const ranges = { length: 2, start: (i: number) => [0, 150][i], end: (i: number) => [40, 240][i] };
    expect(continuousBufferEnd(ranges, 90)).toBe(90);
    expect(continuousBufferEnd(ranges, 20)).toBe(40);
    expect(continuousBufferEnd(ranges, 150)).toBe(240);
  });

  it('gives seeks a separate deadline even near the end or a failed offset', () => {
    const snapshot = { local: true, seeking: true, currentTime: 238, duration: 240,
      bufferedEnd: 240, prefetchFailedAtSec: 237, stalledMs: 3_000 };
    expect(stalledPlaybackAction(snapshot)).toBe('none');
    expect(stalledPlaybackAction({ ...snapshot, stalledMs: 8_000 })).toBe('refresh');
  });

  it('times out stalled metadata without requiring a play event', () => {
    const loading = { loading: true, local: true, currentTime: 90, duration: 0, bufferedEnd: 90, stalledMs: 8_000 };
    expect(stalledPlaybackAction(loading)).toBe('timeout');
    expect(stalledPlaybackAction({ ...loading, local: false })).toBe('none');
    expect(stalledPlaybackAction({ ...loading, local: false, stalledMs: 20_000 })).toBe('timeout');
  });

  it('starts timing again after seek, progress, pause or source replacement', () => {
    const clock = new PlaybackClock();
    expect(clock.elapsed(500, 'playing', 90)).toBe(0);
    expect(clock.elapsed(3_500, 'playing', 90)).toBe(3000);
    expect(clock.elapsed(4_000, 'seeking', 90)).toBe(0);
    expect(clock.elapsed(5_000, 'playing', 90)).toBe(0);
    expect(clock.elapsed(5_500, 'playing', 90.5)).toBe(0);
    clock.reset();
    expect(clock.elapsed(45_000, 'playing', 90.5)).toBe(0);
  });

  it('does not skip a track that stalled in the middle', () => {
    expect(
      stalledPlaybackAction({
        currentTime: 90,
        duration: 180,
        bufferedEnd: 90,
        stalledMs: 19_999,
      })
    ).toBe('none');
  });

  it('refreshes a source after a long stall anywhere', () => {
    expect(
      stalledPlaybackAction({
        currentTime: 90,
        duration: 180,
        bufferedEnd: 90,
        stalledMs: 20_000,
      })
    ).toBe('refresh');
  });

  it('refreshes when duration is unknown', () => {
    expect(
      stalledPlaybackAction({
        currentTime: 30,
        duration: Number.POSITIVE_INFINITY,
        bufferedEnd: 30,
        stalledMs: 20_000,
      })
    ).toBe('refresh');
    expect(
      stalledPlaybackAction({
        currentTime: 30,
        duration: 0,
        bufferedEnd: 30,
        stalledMs: 20_000,
      })
    ).toBe('refresh');
  });

  it('ends early when the pre-read found a shorter real audio span', () => {
    expect(
      stalledPlaybackAction({
        currentTime: 208,
        duration: 240,
        bufferedEnd: 240,
        stalledMs: 3_000,
        effectiveEndSec: 209,
      })
    ).toBe('end');
  });

  it('ends near a failed pre-read offset after a short stall', () => {
    expect(
      stalledPlaybackAction({
        currentTime: 150,
        duration: 240,
        bufferedEnd: 150,
        stalledMs: 3_000,
        prefetchFailedAtSec: 153,
      })
    ).toBe('end');
  });

  it('does not use a failed offset that is far from the stalled position', () => {
    expect(
      stalledPlaybackAction({
        currentTime: 60,
        duration: 240,
        bufferedEnd: 60,
        stalledMs: 3_000,
        prefetchFailedAtSec: 200,
      })
    ).toBe('none');
  });
});

describe('prefetchGuardTimes', () => {
  it('maps a failed byte offset to an estimated playback position', () => {
    expect(
      prefetchGuardTimes(
        {
          state: 'failed',
          total_bytes: 1_000,
          failed_offset: 500,
          declared_duration_sec: 200,
          effective_duration_sec: null,
        },
        240
      )
    ).toEqual({ effectiveEndSec: null, failedAtSec: 120 });
  });

  it('ignores a partial duration when demux failed', () => {
    expect(prefetchGuardTimes({
      state: 'done', total_bytes: 1000, failed_offset: null, analysis_error: 'bad packet',
      declared_duration_sec: 240, effective_duration_sec: 60,
    }, 240).effectiveEndSec).toBeNull();
  });

  it('only trusts a meaningfully shorter actual duration', () => {
    expect(
      prefetchGuardTimes(
        {
          state: 'done',
          total_bytes: 1_000,
          failed_offset: null,
          declared_duration_sec: 240,
          effective_duration_sec: 210,
        },
        240
      )
    ).toEqual({ effectiveEndSec: 210, failedAtSec: null });
    expect(
      prefetchGuardTimes(
        {
          state: 'done',
          total_bytes: 1_000,
          failed_offset: null,
          declared_duration_sec: 240,
          effective_duration_sec: 239.2,
        },
        240
      ).effectiveEndSec
    ).toBeNull();
  });
});
