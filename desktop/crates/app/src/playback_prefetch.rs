use std::collections::HashMap;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use serde::Serialize;
use symphonia::core::{
    errors::Error as SymphoniaError,
    formats::{probe::Hint, FormatOptions, TrackType},
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
};
use tokio::sync::watch;

use super::*;

const READ_BUF: usize = 256 * 1024;
const MAX_STATUSES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PrefetchState {
    Reading,
    Done,
    Failed,
    Cancelled,
    Queued,
    Unavailable,
}

#[derive(Clone, Debug, Serialize)]
pub struct PrefetchStatus {
    pub state: PrefetchState,
    pub total_bytes: u64,
    pub read_bytes: u64,
    pub failed_offset: Option<u64>,
    pub error: Option<String>,
    /// 音频容器声明的时长。
    pub declared_duration_sec: Option<f64>,
    /// 按实际 demux 到的音频包计算出的有效时长。
    pub effective_duration_sec: Option<f64>,
    /// 格式解析失败原因；文件仍可能播放全部或一部分。
    pub analysis_error: Option<String>,
}

impl PrefetchStatus {
    fn new(state: PrefetchState, total_bytes: u64) -> Self {
        Self {
            state,
            total_bytes,
            read_bytes: 0,
            failed_offset: None,
            error: None,
            declared_duration_sec: None,
            effective_duration_sec: None,
            analysis_error: None,
        }
    }

    fn failed(error: impl Into<String>, total_bytes: u64, read_bytes: u64) -> Self {
        Self {
            state: PrefetchState::Failed,
            total_bytes,
            read_bytes,
            failed_offset: Some(read_bytes),
            error: Some(error.into()),
            declared_duration_sec: None,
            effective_duration_sec: None,
            analysis_error: None,
        }
    }
}

#[derive(Clone)]
struct Entry {
    status: PrefetchStatus,
    identity: Option<(u64, u64)>,
    updated: Instant,
}

pub(crate) struct PlaybackPrefetch {
    entries: Mutex<HashMap<String, Entry>>,
    generation: watch::Sender<u64>,
}

impl Default for PlaybackPrefetch {
    fn default() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            generation: watch::channel(0).0,
        }
    }
}

fn key(track: &Track) -> String {
    format!("{}:{}", track.provider, track.id)
}

fn identity(meta: &std::fs::Metadata) -> (u64, u64) {
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or((0, 0), |time| {
            (time.as_secs(), u64::from(time.subsec_nanos()))
        });
    (meta.len(), modified.0 ^ modified.1)
}

fn local_path(state: &AppState, track: &Track) -> Result<Option<PathBuf>, String> {
    if track.provider == local_music::PROVIDER {
        return local_music::path(state, &track.id).map(Some);
    }
    Ok(local_audio_path(state, &track.provider, &track.id))
}

fn update(
    state: &AppState,
    key: &str,
    identity: Option<(u64, u64)>,
    change: impl FnOnce(&mut PrefetchStatus),
) {
    let mut entries = state.playback_prefetch.entries.lock().unwrap();
    if let Some(entry) = entries.get_mut(key) {
        if entry.identity == identity {
            change(&mut entry.status);
            entry.updated = Instant::now();
        }
    }
}

fn prune(entries: &mut HashMap<String, Entry>) {
    if entries.len() <= MAX_STATUSES {
        return;
    }
    let mut old: Vec<_> = entries
        .iter()
        .filter(|(_, entry)| entry.status.state != PrefetchState::Reading)
        .map(|(key, entry)| (key.clone(), entry.updated))
        .collect();
    old.sort_by_key(|(_, updated)| *updated);
    for (key, _) in old {
        if entries.len() <= MAX_STATUSES {
            break;
        }
        entries.remove(&key);
    }
}

pub(crate) async fn start(state: &AppState, track: Track) -> Result<PrefetchStatus, String> {
    let key = key(&track);
    let Some(path) = local_path(state, &track)? else {
        if is_cloud_provider(&track.provider) {
            playback_cache::queue(state, track);
            return Ok(PrefetchStatus::new(PrefetchState::Queued, 0));
        }
        return Ok(PrefetchStatus::new(PrefetchState::Unavailable, 0));
    };
    let Some(meta) = tokio::fs::metadata(&path).await.ok() else {
        let status = PrefetchStatus::failed(format!("找不到预读文件：{}", path.display()), 0, 0);
        let mut entries = state.playback_prefetch.entries.lock().unwrap();
        entries.insert(
            key,
            Entry {
                status: status.clone(),
                identity: None,
                updated: Instant::now(),
            },
        );
        return Ok(status);
    };
    let identity = identity(&meta);
    {
        let entries = state.playback_prefetch.entries.lock().unwrap();
        if let Some(entry) = entries.get(&key) {
            if entry.identity == Some(identity)
                && matches!(
                    entry.status.state,
                    PrefetchState::Reading | PrefetchState::Done
                )
            {
                return Ok(entry.status.clone());
            }
        }
    }

    state
        .playback_prefetch
        .generation
        .send_modify(|generation| *generation = generation.wrapping_add(1));
    let cancelled = state.playback_prefetch.generation.subscribe();
    let status = PrefetchStatus::new(PrefetchState::Reading, meta.len());
    {
        let mut entries = state.playback_prefetch.entries.lock().unwrap();
        entries.insert(
            key.clone(),
            Entry {
                status: status.clone(),
                identity: Some(identity),
                updated: Instant::now(),
            },
        );
        prune(&mut entries);
    }

    let state = state.strong();
    tokio::spawn(async move {
        let owner = state.clone();
        let track_key = key.clone();
        let result = tokio::task::spawn_blocking(move || {
            scan(&path, meta.len(), cancelled, move |bytes| {
                update(&owner, &track_key, Some(identity), |s| s.read_bytes = bytes);
            })
        })
        .await
        .unwrap_or_else(|_| PrefetchStatus::failed("预读任务中断", identity.0, 0));
        update(&state, &key, Some(identity), |status| *status = result);
    });
    Ok(status)
}

pub(crate) fn status(state: &AppState, track: &Track) -> Option<PrefetchStatus> {
    state
        .playback_prefetch
        .entries
        .lock()
        .unwrap()
        .get(&key(track))
        .map(|entry| entry.status.clone())
}

// 解复用器读取的连续前缀也是预读结果。跳到文件尾部探测不能算作中间已读。
struct ScanFile {
    file: std::fs::File,
    position: u64,
    prefix: u64,
    total: u64,
    last_update: Instant,
    progress: Box<dyn Fn(u64) + Send>,
    cancelled: watch::Receiver<u64>,
    failure: Option<PrefetchStatus>,
}

#[derive(Clone)]
struct ScanSource(Arc<Mutex<ScanFile>>);

impl Read for ScanSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut s = self.0.lock().unwrap();
        if s.cancelled.has_changed().unwrap_or(true) {
            return Err(io::Error::other("预读取消"));
        }
        let count = match s.file.read(buf) {
            Ok(n) => n,
            Err(e) => {
                s.failure = Some(PrefetchStatus::failed(e.to_string(), s.total, s.position));
                return Err(e);
            }
        };
        let end = s.position + count as u64;
        if s.position <= s.prefix {
            s.prefix = s.prefix.max(end);
            if s.last_update.elapsed() >= Duration::from_millis(120) {
                (s.progress)(s.prefix);
                s.last_update = Instant::now();
            }
        }
        s.position = end;
        Ok(count)
    }
}

impl Seek for ScanSource {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let mut s = self.0.lock().unwrap();
        s.position = s.file.seek(from)?;
        Ok(s.position)
    }
}

impl MediaSource for ScanSource {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.0.lock().unwrap().total)
    }
}

fn scan(
    path: &Path,
    total: u64,
    cancelled: watch::Receiver<u64>,
    progress: impl Fn(u64) + Send + 'static,
) -> PrefetchStatus {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) => return PrefetchStatus::failed(e.to_string(), total, 0),
    };
    let mut source = ScanSource(Arc::new(Mutex::new(ScanFile {
        file,
        position: 0,
        prefix: 0,
        total,
        last_update: Instant::now(),
        progress: Box::new(progress),
        cancelled: cancelled.clone(),
        failure: None,
    })));
    let probe = inspect_audio(path, Box::new(source.clone()), &cancelled);
    // 不支持的格式或解复用器跳过的内容仍要检查；顺序解析完整的文件无需再扫一遍。
    let prefix = source.0.lock().unwrap().prefix;
    if prefix < total && !cancelled.has_changed().unwrap_or(true) {
        if let Err(e) = source.seek(SeekFrom::Start(prefix)) {
            return PrefetchStatus::failed(e.to_string(), total, prefix);
        }
        let mut buf = vec![0; READ_BUF];
        while let Ok(n) = source.read(&mut buf) {
            if n == 0 {
                break;
            }
        }
    }
    let mut s = source.0.lock().unwrap();
    let mut result = PrefetchStatus::new(PrefetchState::Done, total);
    result.read_bytes = s.prefix;
    if cancelled.has_changed().unwrap_or(true) {
        result.state = PrefetchState::Cancelled;
    } else if let Some(failure) = s.failure.take() {
        return failure;
    } else if s.prefix < total {
        return PrefetchStatus::failed("文件在预读过程中提前结束", total, s.prefix);
    } else {
        result.declared_duration_sec = probe.declared_duration_sec;
        result.effective_duration_sec = probe.effective_duration_sec;
        result.analysis_error = probe.analysis_error;
    }
    result
}

#[derive(Debug, Default)]
struct AudioProbe {
    declared_duration_sec: Option<f64>,
    effective_duration_sec: Option<f64>,
    analysis_error: Option<String>,
}

fn inspect_audio(
    path: &Path,
    source: Box<dyn MediaSource>,
    cancelled: &watch::Receiver<u64>,
) -> AudioProbe {
    let mut probe = AudioProbe::default();
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
        hint.with_extension(extension);
    }
    let stream = MediaSourceStream::new(source, Default::default());
    let mut format = match symphonia::default::get_probe().probe(
        &hint,
        stream,
        FormatOptions::default(),
        MetadataOptions::default(),
    ) {
        Ok(format) => format,
        Err(error) => {
            probe.analysis_error = Some(error.to_string());
            return probe;
        }
    };
    let Some(track) = format.first_track(TrackType::Audio) else {
        probe.analysis_error = Some("没有找到音频轨道".into());
        return probe;
    };
    let track_id = track.id;
    let time_base = track.time_base.or(format.media_info().time_base);
    probe.declared_duration_sec = time_base
        .zip(track.duration)
        .and_then(|(base, duration)| base.calc_duration(duration))
        .map(|time| time.as_secs_f64().max(0.0));
    let mut first = None::<i64>;
    let mut last = None::<i64>;
    let mut packets = 0u64;
    while !cancelled.has_changed().unwrap_or(true) {
        match format.next_packet() {
            Ok(Some(packet)) => {
                if packet.track_id != track_id {
                    continue;
                }
                let begin = packet.pts.get();
                let end = packet.pts.saturating_add(packet.dur).get();
                first = Some(first.map_or(begin, |value: i64| value.min(begin)));
                last = Some(last.map_or(end, |value: i64| value.max(end)));
                packets = packets.saturating_add(1);
            }
            Ok(None) => break,
            Err(SymphoniaError::IoError(error)) if error.kind() == ErrorKind::UnexpectedEof => {
                break;
            }
            Err(error) => {
                probe.analysis_error = Some(error.to_string());
                break;
            }
        }
    }

    if packets > 0 && probe.analysis_error.is_none() {
        if let (Some(first), Some(last), Some(base)) = (first, last, time_base) {
            let span = last.saturating_sub(first);
            probe.effective_duration_sec = Some(
                base.calc_time(symphonia::core::units::Timestamp::new(span.max(0)))
                    .map_or(0.0, |time| time.as_secs_f64()),
            );
        }
    } else if probe.analysis_error.is_none() {
        probe.analysis_error = Some("没有读取到音频包".into());
    }
    probe
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inspect_audio(path: &Path) -> PrefetchStatus {
        let (_generation, cancel) = watch::channel(0);
        scan(path, path.metadata().unwrap().len(), cancel, |_| {})
    }

    #[test]
    fn scan_checks_unparsed_bytes_and_honors_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("unsupported.bin");
        std::fs::write(&path, vec![1; READ_BUF * 2]).unwrap();
        let (generation, cancel) = watch::channel(0);
        let total = path.metadata().unwrap().len();
        assert_eq!(inspect_audio(&path).read_bytes, total);
        let short = scan(&path, total + 1, cancel.clone(), |_| {});
        assert_eq!(short.failed_offset, Some(total));
        generation.send_replace(1);
        assert_eq!(
            scan(&path, total, cancel, |_| {}).state,
            PrefetchState::Cancelled
        );
    }

    fn wav(seconds: f64) -> Vec<u8> {
        wav_with_data(seconds, seconds)
    }

    fn wav_with_data(declared_seconds: f64, actual_seconds: f64) -> Vec<u8> {
        let sample_rate = 8_000u32;
        let samples = (declared_seconds * f64::from(sample_rate)) as u32;
        let actual = (actual_seconds * f64::from(sample_rate)) as usize;
        let data_len = samples;
        let mut bytes = Vec::with_capacity(44 + data_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&8u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        bytes.resize(44 + actual, 0x80);
        bytes
    }

    #[test]
    fn unsupported_audio_does_not_panic() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.mp3");
        std::fs::write(&path, b"not audio").unwrap();
        let probe = inspect_audio(&path);
        assert!(probe.analysis_error.is_some());
    }

    #[test]
    fn scans_real_audio_duration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.wav");
        std::fs::write(&path, wav(0.5)).unwrap();
        let probe = inspect_audio(&path);
        assert!(probe.analysis_error.is_none(), "{:?}", probe.analysis_error);
        let declared = probe.declared_duration_sec.unwrap();
        let effective = probe.effective_duration_sec.unwrap();
        assert!((declared - 0.5).abs() < 0.05, "{declared}");
        assert!((effective - 0.5).abs() < 0.05, "{effective}");
    }

    #[test]
    fn detects_declared_duration_longer_than_actual_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("truncated.wav");
        std::fs::write(&path, wav_with_data(4.0, 0.5)).unwrap();
        let probe = inspect_audio(&path);
        let declared = probe.declared_duration_sec.unwrap();
        assert!(declared > 3.5, "{declared}");
        assert!(
            probe
                .effective_duration_sec
                .is_some_and(|effective| effective < 1.0)
                || probe.analysis_error.is_some(),
            "{probe:?}"
        );
    }

    #[tokio::test]
    async fn prefetch_reads_the_whole_local_file_once() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppState::new(
            dir.path().join("config"),
            dir.path().join("Music"),
            std::sync::Arc::new(crate::NoopHost),
        )
        .await
        .unwrap();
        let source = dir.path().join("fixture.wav");
        std::fs::write(&source, wav(0.5)).unwrap();
        let track = local_music::add(&app, vec![source.to_string_lossy().into_owned()])
            .unwrap()
            .remove(0);

        let first = start(&app, track.clone()).await.unwrap();
        assert_eq!(first.state, PrefetchState::Reading);
        let mut status = first;
        for _ in 0..100 {
            status = super::status(&app, &track).unwrap();
            if status.state != PrefetchState::Reading {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(status.state, PrefetchState::Done);
        assert_eq!(status.read_bytes, status.total_bytes);
        assert_eq!(status.failed_offset, None);

        let again = start(&app, track).await.unwrap();
        assert_eq!(again.state, PrefetchState::Done);
        assert_eq!(again.read_bytes, again.total_bytes);
    }
}
