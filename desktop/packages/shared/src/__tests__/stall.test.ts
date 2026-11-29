import { describe, expect, it } from 'vitest';
import { prefetchGuardTimes, stalledPlaybackAction } from '../player/stall';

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

  it('ends when data is buffered ahead but decoding stopped', () => {
    expect(
      stalledPlaybackAction({
        currentTime: 90,
        duration: 600,
        bufferedEnd: 130,
        stalledMs: 8_000,
      })
    ).toBe('end');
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
