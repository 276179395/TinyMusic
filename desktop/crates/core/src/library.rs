//! 网盘歌单、同名封面与歌词，以及「喜欢」目录中的收藏。

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::cloud::CloudLibrary;
use crate::download::build_filename;
use crate::model::{AudioFormat, Availability, Codec, LyricLine, Quality, Track};
use crate::storage::Storage;

/// 根目录散歌在网盘页里的伪歌单名（不是真实目录，保留名不可用来建歌单）
pub const ROOT_PLAYLIST_LABEL: &str = "未分类";

/// 网盘里的「喜欢」歌单目录名
pub const FAVORITES_PLAYLIST: &str = "喜欢";
const COVER_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];
pub const SIDECARS: [(&str, &[&str]); 2] = [("lyrics", &["lrc"]), ("cover", COVER_EXTENSIONS)];

pub fn sidecar_extensions() -> impl Iterator<Item = &'static str> {
    SIDECARS
        .into_iter()
        .flat_map(|(_, extensions)| extensions.iter().copied())
}

const WEBDAV_PLAYLIST_ORDER: &str = "webdav_playlist_order";

pub fn reorder_webdav_playlists(storage: &Storage, names: &[String]) -> Result<(), String> {
    let value = serde_json::to_string(names).map_err(|e| e.to_string())?;
    storage
        .meta_set(WEBDAV_PLAYLIST_ORDER, &value)
        .map_err(|e| e.to_string())
}

fn webdav_playlist_order(storage: &Storage) -> Vec<String> {
    storage
        .meta_get(WEBDAV_PLAYLIST_ORDER)
        .and_then(|value| serde_json::from_str(&value).ok())
        .unwrap_or_default()
}

pub fn rename_webdav_playlist_in_order(
    storage: &Storage,
    old: &str,
    new: &str,
) -> Result<(), String> {
    let mut order = webdav_playlist_order(storage);
    let Some(index) = order.iter().position(|name| name == old) else {
        return Ok(());
    };
    order[index] = new.to_owned();
    reorder_webdav_playlists(storage, &order)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct S3PlaylistInfo {
    pub name: String,
    pub count: u32,
    /// 第一首歌的封面直链（决定卡片长什么样，可以为空）
    #[serde(default)]
    pub cover: Option<String>,
    /// true 表示这是「未分类」伪歌单（前缀根目录下的散歌）
    #[serde(default)]
    pub root: bool,
}

/// 网盘歌单里的一个音频文件（track.id 就是对象 key）
#[derive(Debug, Clone, Serialize)]
pub struct S3TrackRow {
    pub key: String,
    pub track: Track,
    /// 这首歌缺的附属文件：lyrics / cover（音频本身在，才可能出现在列表里）
    #[serde(default)]
    pub missing: Vec<String>,
}

/// 去掉配置的前缀，得到 歌单名/文件名 相对路径；不在前缀下的 key 返回 None
pub fn key_under_prefix<'a>(key: &'a str, prefix: &str) -> Option<&'a str> {
    let p = prefix.trim_matches('/');
    if p.is_empty() {
        return Some(key.trim_start_matches('/'));
    }
    key.strip_prefix(p)?.strip_prefix('/')
}

/// 前缀根目录下的散歌（下载时选了「未分类」）
pub fn is_root_key(key: &str, prefix: &str) -> bool {
    key_under_prefix(key, prefix)
        .map(|rest| !rest.is_empty() && !rest.contains('/'))
        .unwrap_or(false)
}

/// 从桶里的对象清单反推歌单（prefix 下的一级目录）。
pub fn playlists_from_keys(keys: &[String], prefix: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for key in keys {
        let Some(rest) = key_under_prefix(key, prefix) else {
            continue;
        };
        let Some((first, _)) = rest.split_once('/') else {
            continue;
        };
        let name = first.trim();
        if name.is_empty() {
            continue;
        }
        if !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    names.sort();
    names
}

/// 一个目录算不算歌单：里面有音频，或者有我们写的空歌单标记。
pub fn is_playlist_folder(name: &str, entries: &[String]) -> bool {
    if name.starts_with('.') {
        return false;
    }
    entries.iter().any(|key| {
        is_audio_key(key)
            || key
                .rsplit('/')
                .next()
                .map(|f| f == ".keep")
                .unwrap_or(false)
    })
}

/// 只列出网盘实际存在的歌单，本地记录用于排序。读取失败由调用方决定是否展示缓存。
pub async fn list_s3_playlists(
    client: &CloudLibrary,
    storage: &Storage,
) -> Result<Vec<S3PlaylistInfo>, String> {
    let is_s3 = client.provider() == "s3";
    let order = if is_s3 {
        storage.list_s3_playlists().map_err(|e| e.to_string())?
    } else {
        webdav_playlist_order(storage)
    };
    let mut names = Vec::new();

    let mut folders: HashMap<String, Vec<String>> = HashMap::new();
    let mut root_keys: Vec<String> = Vec::new();
    let prefix = client.normalized_prefix();
    let scope = if prefix.is_empty() {
        String::new()
    } else {
        format!("{}/", prefix)
    };
    let keys = client
        .list_playlist_keys(&scope)
        .await
        .map_err(|e| e.to_string())?;
    for key in &keys {
        if is_root_key(key, &prefix) {
            root_keys.push(key.clone());
        }
        let Some(rest) = key_under_prefix(key, &prefix) else {
            continue;
        };
        let Some((folder, _)) = rest.split_once('/') else {
            continue;
        };
        folders
            .entry(folder.to_string())
            .or_default()
            .push(key.clone());
    }
    let mut remote_names = if is_s3 {
        playlists_from_keys(&keys, &prefix)
    } else {
        folders.keys().cloned().collect()
    };
    remote_names.sort();
    for name in remote_names {
        let Some(entries) = folders.get(&name) else {
            continue;
        };
        let directory =
            !is_s3 && !name.starts_with('.') && entries.contains(&format!("{scope}{name}/"));
        if !directory && !is_playlist_folder(&name, entries) {
            continue;
        }
        if is_s3 && !order.contains(&name) {
            let _ = storage.save_s3_playlist(&name);
        }
        names.push(name);
    }
    names.sort_by_key(|name| {
        order
            .iter()
            .position(|saved| saved == name)
            .unwrap_or(usize::MAX)
    });
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let mut count = 0u32;
        let mut cover = None;
        if let Some(keys) = folders.get(&name) {
            count = keys.iter().filter(|k| is_audio_key(k)).count() as u32;
            if let Some(first) = keys.iter().find(|k| is_audio_key(k)) {
                let lower: Vec<(String, String)> =
                    keys.iter().map(|k| (k.to_lowercase(), k.clone())).collect();
                let stem = first
                    .rsplit_once('.')
                    .map(|(a, _)| a)
                    .unwrap_or(first.as_str());
                if let Some(img) = find_sibling(&lower, stem, COVER_EXTENSIONS) {
                    cover = client.cover_url(&img).await;
                }
            }
        }
        out.push(S3PlaylistInfo {
            name,
            count,
            cover,
            root: false,
        });
    }

    // 根目录散歌：有歌才显示「未分类」，空的时候不占位置
    if root_keys.iter().any(|k| is_audio_key(k)) {
        let count = root_keys.iter().filter(|k| is_audio_key(k)).count() as u32;
        let mut cover = None;
        if let Some(first) = root_keys.iter().find(|k| is_audio_key(k)) {
            let lower: Vec<(String, String)> = root_keys
                .iter()
                .map(|k| (k.to_lowercase(), k.clone()))
                .collect();
            let stem = first
                .rsplit_once('.')
                .map(|(a, _)| a)
                .unwrap_or(first.as_str());
            if let Some(img) = find_sibling(&lower, stem, COVER_EXTENSIONS) {
                cover = client.cover_url(&img).await;
            }
        }
        let label = if out.iter().any(|p| p.name == ROOT_PLAYLIST_LABEL) {
            format!("{}（根目录）", ROOT_PLAYLIST_LABEL)
        } else {
            ROOT_PLAYLIST_LABEL.to_string()
        };
        out.push(S3PlaylistInfo {
            name: label,
            count,
            cover,
            root: true,
        });
    }
    Ok(out)
}

pub fn parse_track_filename(stem: &str) -> (String, String) {
    let name = stem.rsplit('/').next().unwrap_or(stem).trim();
    match name.split_once(" - ") {
        Some((artist, title)) => (artist.trim().to_string(), title.trim().to_string()),
        None => (String::new(), name.to_string()),
    }
}

/// 在对象列表里找同名不同后缀的兄弟文件（歌词/封面）
pub fn find_sibling(keys: &[(String, String)], stem: &str, exts: &[&str]) -> Option<String> {
    for ext in exts {
        let target = format!("{}.{}", stem, ext).to_lowercase();
        if let Some((_, key)) = keys
            .iter()
            .find(|(lower, _)| lower.to_lowercase() == target)
        {
            return Some(key.clone());
        }
    }
    None
}

/// 给网盘音频对象签一个封面直链：同目录同名 jpg/jpeg/png/webp。
pub async fn signed_cover_for(client: &CloudLibrary, audio_key: &str) -> Option<String> {
    let folder = parent_prefix(audio_key);
    let keys = client.list_keys(folder).await.ok()?;
    let lower: Vec<(String, String)> = keys.iter().map(|k| (k.to_lowercase(), k.clone())).collect();
    let stem = audio_key
        .rsplit_once('.')
        .map(|(a, _)| a)
        .unwrap_or(audio_key);
    let key = find_sibling(&lower, stem, COVER_EXTENSIONS)?;
    client.cover_url(&key).await
}

fn parent_prefix(key: &str) -> &str {
    key.rfind('/').map_or("", |end| &key[..=end])
}

/// 批量刷新 s3 曲目的封面直链；同一个目录只列一次。
pub async fn refresh_s3_covers(client: &CloudLibrary, tracks: &mut [Track]) {
    let mut cache: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for t in tracks
        .iter_mut()
        .filter(|t| t.provider == client.provider())
    {
        let key = t.id.clone();
        let folder = parent_prefix(&key);
        let entries = match cache.get(folder).cloned() {
            Some(e) => e,
            None => {
                let entries: Vec<(String, String)> = client
                    .list_keys(folder)
                    .await
                    .unwrap_or_default()
                    .iter()
                    .map(|k| (k.to_lowercase(), k.clone()))
                    .collect();
                cache.insert(folder.to_string(), entries.clone());
                entries
            }
        };
        let stem = key.rsplit_once('.').map(|(a, _)| a).unwrap_or(key.as_str());
        t.cover = match find_sibling(&entries, stem, COVER_EXTENSIONS) {
            Some(key) => client.cover_url(&key).await,
            None => None,
        };
    }
}

/// 把一批对象 key 变成曲目行（同一个目录里的音频 + 同名歌词/封面）
async fn build_track_rows(client: &CloudLibrary, keys: &[String]) -> Vec<S3TrackRow> {
    let lower: Vec<(String, String)> = keys.iter().map(|k| (k.to_lowercase(), k.clone())).collect();

    let mut rows = Vec::new();
    for key in keys.iter().filter(|k| is_audio_key(k)) {
        let stem = key.rsplit_once('.').map(|(a, _)| a).unwrap_or(key.as_str());
        let (artist, title) = parse_track_filename(stem);
        let cover_key = find_sibling(&lower, stem, COVER_EXTENSIONS);
        let cover = match &cover_key {
            Some(key) => client.cover_url(key).await,
            None => None,
        };

        let mut missing = Vec::new();
        if cover_key.is_none() {
            missing.push("cover".to_string());
        }
        let lrc_name = format!("{}.lrc", stem).to_lowercase();
        if !lower.iter().any(|(k, _)| *k == lrc_name) {
            missing.push("lyrics".to_string());
        }

        rows.push(S3TrackRow {
            key: key.clone(),
            missing,
            track: Track {
                provider: client.provider().into(),
                id: key.clone(),
                title,
                artist,
                cover,
                availability: Availability::Available,
                available_qualities: if key.to_ascii_lowercase().ends_with(".flac") {
                    vec![Quality::Lossless]
                } else {
                    Vec::new()
                },
                ..Track::default()
            },
        });
    }
    rows.sort_by(|a, b| a.key.cmp(&b.key));
    rows
}

pub async fn list_s3_track_rows(
    client: &CloudLibrary,
    name: &str,
) -> Result<Vec<S3TrackRow>, String> {
    let folder = client.playlist_prefix(name);
    let keys = client
        .list_keys_all(&folder)
        .await
        .map_err(|e| e.to_string())?;
    Ok(build_track_rows(client, &keys).await)
}

/// 前缀根目录的散歌（「未分类」）
pub async fn list_root_track_rows(client: &CloudLibrary) -> Result<Vec<S3TrackRow>, String> {
    let prefix = client.normalized_prefix();
    let scope = if prefix.is_empty() {
        String::new()
    } else {
        format!("{}/", prefix)
    };
    let keys = client
        .list_keys_all(&scope)
        .await
        .map_err(|e| e.to_string())?;
    let root: Vec<String> = keys
        .into_iter()
        .filter(|k| is_root_key(k, &prefix))
        .collect();
    Ok(build_track_rows(client, &root).await)
}

pub async fn s3_playlist_tracks(
    client: &CloudLibrary,
    name: &str,
    root: bool,
) -> Result<Vec<S3TrackRow>, String> {
    if root {
        list_root_track_rows(client).await
    } else {
        list_s3_track_rows(client, name).await
    }
}

/// 网盘文件按后缀推断显示格式；不解码、不探测，只用于 UI 文案。
pub fn s3_audio_format(key: &str) -> (Quality, AudioFormat) {
    let lower = key.to_ascii_lowercase();
    let (codec, lossless, quality) = if lower.ends_with(".flac") {
        (Codec::Flac, true, Quality::Lossless)
    } else if lower.ends_with(".mp3") {
        (Codec::Mp3, false, Quality::Standard)
    } else if lower.ends_with(".m4a") || lower.ends_with(".mp4") || lower.ends_with(".aac") {
        (Codec::Aac, false, Quality::Standard)
    } else if lower.ends_with(".ogg") {
        (Codec::Ogg, false, Quality::Standard)
    } else if lower.ends_with(".wav") {
        (Codec::Wav, true, Quality::Lossless)
    } else {
        return (Quality::Standard, AudioFormat::default());
    };
    (
        quality,
        AudioFormat {
            codec,
            bitrate_kbps: None,
            sample_rate_hz: None,
            bits_per_sample: None,
            channels: None,
            lossless,
            verified: false,
        },
    )
}

pub fn is_audio_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [".mp3", ".flac", ".m4a", ".aac", ".ogg", ".wav"]
        .iter()
        .any(|e| lower.ends_with(e))
}

pub fn audio_content_type(key: &str) -> &'static str {
    let lower = key.to_ascii_lowercase();
    if lower.ends_with(".flac") {
        "audio/flac"
    } else if lower.ends_with(".m4a") || lower.ends_with(".mp4") {
        "audio/mp4"
    } else if lower.ends_with(".aac") {
        "audio/aac"
    } else if lower.ends_with(".wav") {
        "audio/wav"
    } else if lower.ends_with(".ogg") {
        "audio/ogg"
    } else {
        "audio/mpeg"
    }
}

pub fn sniff_image_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.starts_with(b"RIFF") && bytes.len() > 12 && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "image/jpeg"
    }
}

/// 校验用户输入的歌单名：它最终会成为 S3 前缀目录。
pub fn sanitize_playlist_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("歌单名不能为空".into());
    }
    if name == "." || name == ".." {
        return Err("歌单名不能是 . 或 ..".into());
    }
    if name.starts_with('.') {
        return Err("歌单名不能以点开头".into());
    }
    if name.contains('/') || name.contains('\\') {
        return Err("歌单名不能包含 / 或 \\".into());
    }
    if name == FAVORITES_PLAYLIST {
        return Err("「喜欢」是保留名".into());
    }
    if name == ROOT_PLAYLIST_LABEL {
        return Err("「未分类」是根目录专用名".into());
    }
    if name.chars().any(|c| c.is_control()) {
        return Err("歌单名包含不可见字符".into());
    }
    Ok(name.to_string())
}

/// 保持桌面新建和上传时的命名规则。操作已有目录时不能改写源名称。
pub fn new_playlist_name(raw: &str) -> Result<String, String> {
    let name = sanitize_playlist_name(&raw.replace(['/', '\\'], "-"))?;
    if name.chars().count() > 60 {
        return Err("歌单名太长了（最多 60 个字符）".into());
    }
    Ok(name)
}

/// 目标的首个分页可能没有对象，检查完整列表后才能写入。
async fn ensure_empty_playlist(
    client: &CloudLibrary,
    folder: &str,
    name: &str,
) -> Result<(), String> {
    if !client
        .list_keys_all(folder)
        .await
        .map_err(|e| e.to_string())?
        .is_empty()
    {
        return Err(format!("已经有叫「{name}」的歌单了"));
    }
    Ok(())
}

/// 新建歌单：本地记录 + 写一个 .keep 标记，空歌单也能被其他设备发现。
pub async fn create_s3_playlist(
    client: &CloudLibrary,
    storage: &Storage,
    name: &str,
) -> Result<String, String> {
    let name = new_playlist_name(name)?;
    if let CloudLibrary::WebDav(webdav, _) = client {
        webdav
            .create_playlist(&name)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(name);
    }
    let folder = client.playlist_prefix(&name);
    ensure_empty_playlist(client, &folder, &name).await?;
    let key = format!("{folder}.keep");
    client
        .put_object(&key, Vec::new(), "application/octet-stream")
        .await
        .map_err(|error| error.to_string())?;
    storage.save_s3_playlist(&name).map_err(|e| e.to_string())?;
    Ok(name)
}

/// 不能把已有的对象目录自动裁剪成另一个目录，尤其是删除和移动操作。
fn validate_playlist_source(client: &CloudLibrary, name: &str) -> Result<(), String> {
    if matches!(client, CloudLibrary::S3(_)) && sanitize_playlist_name(name)? != name {
        return Err("源歌单名包含首尾空白，无法安全操作".into());
    }
    if matches!(name, FAVORITES_PLAYLIST | ROOT_PLAYLIST_LABEL) {
        return Err("保留歌单不能删除或重命名".into());
    }
    Ok(())
}

/// 删除歌单：连同云端对象一起删。
pub async fn purge_s3_playlist(
    client: &CloudLibrary,
    storage: &Storage,
    name: &str,
) -> Result<(), String> {
    validate_playlist_source(client, name)?;
    if let CloudLibrary::WebDav(webdav, _) = client {
        return webdav
            .delete_playlist(name)
            .await
            .map_err(|e| e.to_string());
    }
    let folder = client.playlist_prefix(name);
    // 先检查所有分页，避免半途中遇到坏页后只删除一部分。
    let keys = client
        .list_keys_all(&folder)
        .await
        .map_err(|e| e.to_string())?;
    for key in keys {
        client
            .delete_object(&key)
            .await
            .map_err(|e| format!("删除 {key} 失败：{e}"))?;
    }
    storage.remove_s3_playlist(name).map_err(|e| e.to_string())
}

/// 重命名歌单：把旧目录里的对象逐个搬到新目录。
pub async fn rename_s3_playlist(
    client: &CloudLibrary,
    storage: &Storage,
    old: &str,
    new: &str,
) -> Result<String, String> {
    rename_playlist(client, storage, old, new, |_, _| Ok(())).await
}

/// WebDAV 一次 MOVE 整个目录，S3 逐个搬动。只在远端操作成功后通知本地更新引用。
pub async fn rename_playlist(
    client: &CloudLibrary,
    storage: &Storage,
    old: &str,
    new: &str,
    mut moved: impl FnMut(&str, &str) -> Result<(), String>,
) -> Result<String, String> {
    validate_playlist_source(client, old)?;
    let new = sanitize_playlist_name(new)?;
    if old == new {
        return Ok(new);
    }
    let old_folder = client.playlist_prefix(old);
    let new_folder = client.playlist_prefix(&new);
    if let CloudLibrary::WebDav(webdav, _) = client {
        webdav
            .rename_playlist(old, &new)
            .await
            .map_err(|e| e.to_string())?;
        moved(&old_folder, &new_folder)?;
        rename_webdav_playlist_in_order(storage, old, &new)?;
        return Ok(new);
    }
    ensure_empty_playlist(client, &new_folder, &new).await?;
    let keys = client
        .list_keys_all(&old_folder)
        .await
        .map_err(|e| e.to_string())?;
    if keys.is_empty() {
        return Err("源歌单已不存在，请刷新网盘".into());
    }
    for key in keys {
        let suffix = key
            .strip_prefix(&old_folder)
            .ok_or("S3 返回了歌单以外的对象")?;
        let target = format!("{new_folder}{suffix}");
        client
            .move_object(&key, &target)
            .await
            .map_err(|e| format!("移动 {key} 失败：{e}"))?;
        if is_audio_key(&key) {
            moved(&key, &target)?;
        }
    }
    storage.remove_s3_playlist(old).map_err(|e| e.to_string())?;
    storage.save_s3_playlist(&new).map_err(|e| e.to_string())?;
    Ok(new)
}

async fn delete_track_files(client: &CloudLibrary, key: &str) -> Result<(), String> {
    if !is_audio_key(key) || key_under_prefix(key, &client.normalized_prefix()).is_none() {
        return Err("曲目路径必须指向当前音乐目录下的音频文件".into());
    }
    client.delete_object(key).await.map_err(|e| e.to_string())?;
    let stem = key.rsplit_once('.').map(|(a, _)| a).unwrap_or(key);
    for ext in sidecar_extensions() {
        let _ = client.delete_object(&format!("{stem}.{ext}")).await;
    }
    Ok(())
}

/// 删除单曲：音频 + 同名歌词/封面，并从「喜欢」里清掉。
pub async fn delete_s3_track(
    client: &CloudLibrary,
    storage: &Storage,
    key: &str,
) -> Result<(), String> {
    delete_track_files(client, key).await?;
    let _ = storage.remove_favorite(client.provider(), key);
    Ok(())
}

/// 把单曲（含歌词/封面）移动到另一个歌单目录。
pub async fn move_s3_track(
    client: &CloudLibrary,
    storage: &Storage,
    key: &str,
    target: &str,
) -> Result<(), String> {
    let target = sanitize_playlist_name(target)?;
    if key.trim().is_empty() {
        return Err("曲目 key 为空".into());
    }
    let prefix = client.normalized_prefix();
    let Some(rest) = key_under_prefix(key, &prefix) else {
        return Err("曲目不在当前 S3 前缀下".into());
    };
    let (current, filename) = match rest.split_once('/') {
        Some((folder, file)) => (folder, file),
        None => ("", rest),
    };
    if current == target {
        return Err("已经在目标歌单里".into());
    }
    let old_folder = playlist_prefix(&prefix, current);
    let new_folder = playlist_prefix(&prefix, &target);
    storage
        .save_s3_playlist(&target)
        .map_err(|e| e.to_string())?;
    let _ = client
        .put_object(
            &format!("{new_folder}.keep"),
            Vec::new(),
            "application/octet-stream",
        )
        .await;
    client
        .move_object(key, &format!("{new_folder}{filename}"))
        .await
        .map_err(|e| format!("移动 {key} 失败：{e}"))?;
    let stem = key.rsplit_once('.').map(|(a, _)| a).unwrap_or(key);
    for ext in sidecar_extensions() {
        let from = format!("{stem}.{ext}");
        if !from.starts_with(&old_folder) {
            continue;
        }
        let sibling = from.strip_prefix(&old_folder).unwrap_or(&from);
        let _ = client
            .move_object(&from, &format!("{new_folder}{sibling}"))
            .await;
    }
    // 收藏就是「喜欢」目录里的副本：移出目录等于取消喜欢，移回来等于重新喜欢。
    let old_key = key.to_string();
    let new_key = format!("{new_folder}{filename}");
    let liked = storage.list_favorites().ok().and_then(|list| {
        list.into_iter()
            .find(|t| t.provider == "s3" && t.id == old_key)
    });
    if let Some(mut liked) = liked {
        let _ = storage.remove_favorite("s3", &old_key);
        if is_favorite_key(&new_key, &prefix) {
            liked.id = new_key;
            let _ = storage.add_favorite(&liked);
        }
    }
    Ok(())
}

/// 歌单在网盘里就是一个前缀目录
pub fn playlist_prefix(prefix: &str, playlist: &str) -> String {
    let p = prefix.trim().trim_matches('/');
    let pl = playlist.trim().trim_matches('/');
    match (p.is_empty(), pl.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!("{}/", p),
        (true, false) => format!("{}/", pl),
        (false, false) => format!("{}/{}/", p, pl),
    }
}

pub fn object_key(prefix: &str, playlist: &str, track: &Track, ext: &str) -> String {
    format!(
        "{}{}",
        playlist_prefix(prefix, playlist),
        build_filename(track, ext)
    )
}

pub fn replace_ext(key: &str, ext: &str) -> String {
    match key.rfind('.') {
        Some(i) if !key[i + 1..].contains('/') => format!("{}.{}", &key[..i], ext),
        _ => format!("{}.{}", key, ext),
    }
}

/// 保留带时间戳的空行，用于清空上一句歌词。
pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    crate::text::parse_lrc_lines(text, true)
}

/// 「喜欢」目录的完整前缀（带上网盘前缀）
pub fn favorites_folder(prefix: &str) -> String {
    playlist_prefix(prefix, FAVORITES_PLAYLIST)
}

/// key 是不是「喜欢」目录里的对象
pub fn is_favorite_key(key: &str, prefix: &str) -> bool {
    key.starts_with(&favorites_folder(prefix))
}

/// 收藏 = 在「喜欢」目录里放一份副本：目录本身是唯一真相，跨设备才看得见。
///
/// 把 key 指向的音频连同同名歌词/封面复制进「喜欢」目录，返回副本的 key；
/// 已经在「喜欢」里就直接返回原 key。源对象不存在时返回 None。
pub async fn copy_into_favorites_opt(
    client: &CloudLibrary,
    key: &str,
) -> Result<Option<String>, String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("曲目 key 为空".into());
    }
    let prefix = client.normalized_prefix();
    if is_favorite_key(key, &prefix) {
        return Ok(Some(key.to_string()));
    }
    let filename = key.rsplit('/').next().unwrap_or(key);
    let target = format!("{}{}", favorites_folder(&prefix), filename);

    // 同目录的同名兄弟文件一次列出来，别按扩展名一个个试
    let src_folder = match key.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/"),
        None => String::new(),
    };
    let entries: Vec<(String, String)> = client
        .list_keys(&src_folder)
        .await
        .unwrap_or_default()
        .iter()
        .map(|k| (k.to_lowercase(), k.clone()))
        .collect();
    let stem = key.rsplit_once('.').map(|(a, _)| a).unwrap_or(key);
    let mut extras = Vec::new();
    for ext in sidecar_extensions() {
        if let Some(k) = find_sibling(&entries, stem, &[ext]) {
            extras.push(k);
        }
    }

    if !client
        .copy_object(key, &target)
        .await
        .map_err(|e| e.to_string())?
    {
        return Ok(None);
    }
    // 歌词/封面是锦上添花，失败不影响收藏本身
    let target_stem = target.rsplit_once('.').map(|(a, _)| a).unwrap_or(&target);
    for extra in extras {
        let Some(ext) = extra.rsplit('.').next() else {
            continue;
        };
        let _ = client
            .copy_object(&extra, &format!("{target_stem}.{ext}"))
            .await;
    }
    Ok(Some(target))
}

pub async fn copy_into_favorites(client: &CloudLibrary, key: &str) -> Result<String, String> {
    match copy_into_favorites_opt(client, key).await? {
        Some(key) => Ok(key),
        None => Err("原文件已经不在了".into()),
    }
}

/// 取消喜欢：只删「喜欢」目录里那份副本，歌单里的原文件一根毫毛都不动。
pub async fn remove_from_favorites(client: &CloudLibrary, key: &str) -> Result<(), String> {
    let key = key.trim();
    let prefix = client.normalized_prefix();
    if !is_favorite_key(key, &prefix) {
        return Ok(());
    }
    delete_track_files(client, key).await
}

/// 「喜欢」目录里的全部歌曲：收藏只认这一份实物。
pub async fn favorites_from_folder(client: &CloudLibrary) -> Result<Vec<Track>, String> {
    let rows = list_s3_track_rows(client, FAVORITES_PLAYLIST).await?;
    Ok(rows.into_iter().map(|r| r.track).collect())
}

/// 本地收藏缓存跟「喜欢」目录对齐：目录里有的补进来，目录里没了的 s3 条目删掉。
fn sync_favorites_cache(storage: &Storage, provider: &str, folder: &[Track]) {
    let ids: HashSet<&str> = folder.iter().map(|t| t.id.as_str()).collect();
    if let Ok(local) = storage.list_favorites() {
        for t in local.iter().filter(|t| t.provider == provider) {
            if !ids.contains(t.id.as_str()) {
                let _ = storage.remove_favorite(provider, &t.id);
            }
        }
    }
    for t in folder {
        let _ = storage.upsert_track(t);
        let _ = storage.add_favorite(t);
    }
}

/// 一次性迁移标记：迁完就不再从旧的 favorites.json / 本地收藏往回补
const FAVORITES_MIGRATED: &str = "s3_favorites_migrated_v1";

/// 一次性迁移：把旧的收藏搬进「喜欢」目录。
///
/// 以前收藏只写 favorites.json，歌单里删掉的歌 JSON 没同步，喜欢里就会留着一首点不开的歌。
/// 这里把文件还在的复制进目录，已经删掉的直接丢掉；保留网盘上的原清单，避免影响其他客户端。
async fn migrate_legacy_favorites(client: &CloudLibrary, storage: &Storage) -> Result<(), String> {
    let prefix = client.normalized_prefix();
    let folder = favorites_folder(&prefix);
    let mut existing: HashSet<String> = client
        .list_keys_all(&folder)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .collect();
    let local = storage.list_favorites().map_err(|e| e.to_string())?;
    for track in local.iter().filter(|t| t.provider == "s3") {
        let filename = track.id.rsplit('/').next().unwrap_or_default();
        if is_favorite_key(&track.id, &prefix) || existing.contains(&format!("{folder}{filename}"))
        {
            continue;
        }
        // 文件没了就丢掉这条收藏；网络/权限出错则整轮不算迁移完成，下次再试
        if let Some(target) = copy_into_favorites_opt(client, &track.id).await? {
            existing.insert(target);
        }
    }
    storage
        .meta_set(FAVORITES_MIGRATED, "1")
        .map_err(|e| e.to_string())
}

/// 同一首歌的判定键：歌名 + 歌手，去掉大小写和标点
pub fn favorite_key(title: &str, artist: &str) -> String {
    fn normalize(value: &str) -> String {
        value
            .chars()
            .flat_map(|c| c.to_lowercase())
            .filter(|c| c.is_alphanumeric())
            .collect()
    }
    format!("{}|{}", normalize(title), normalize(artist))
}

pub fn favorite_dedupe_key(t: &Track) -> String {
    favorite_key(&t.title, &t.artist)
}

/// 从网盘拉取「喜欢」：只认「喜欢」目录里的实际音频，不再读也不写 favorites.json。
///
/// 目录里有歌才算喜欢——歌单里删掉的歌不会因为 JSON 没同步而继续挂在喜欢里。
pub async fn pull_favorites(
    client: &CloudLibrary,
    storage: &Storage,
) -> Result<Vec<Track>, String> {
    if client.provider() == "s3"
        && storage.meta_get(FAVORITES_MIGRATED).is_none()
        && migrate_legacy_favorites(client, storage).await.is_err()
    {
        // 只读网盘仍可浏览，尚未迁移的本地旧记录留给下次重试。
        return favorites_from_folder(client).await;
    }
    let folder = favorites_from_folder(client).await?;
    sync_favorites_cache(storage, client.provider(), &folder);
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_under_prefix_handles_empty_and_nested() {
        assert_eq!(
            key_under_prefix("TinyMusic/A/a.mp3", "TinyMusic"),
            Some("A/a.mp3")
        );
        assert_eq!(key_under_prefix("A/a.mp3", ""), Some("A/a.mp3"));
        assert_eq!(key_under_prefix("Other/A/a.mp3", "TinyMusic"), None);
        assert!(is_root_key("TinyMusic/root.mp3", "TinyMusic"));
        assert!(!is_root_key("TinyMusic/A/a.mp3", "TinyMusic"));
    }

    #[test]
    fn playlists_are_sorted_and_ignore_root_files() {
        let keys = vec![
            "TinyMusic/B/b.mp3".to_string(),
            "TinyMusic/A/a.mp3".to_string(),
            "TinyMusic/root.mp3".to_string(),
            "Other/C/c.mp3".to_string(),
        ];
        assert_eq!(playlists_from_keys(&keys, "TinyMusic"), vec!["A", "B"]);
    }

    #[test]
    fn only_audio_or_keep_marker_counts_as_playlist() {
        assert!(is_playlist_folder("A", &["A/a.mp3".to_string()]));
        assert!(is_playlist_folder("A", &["A/.keep".to_string()]));
        assert!(!is_playlist_folder("A", &["A/cover.jpg".to_string()]));
        assert!(!is_playlist_folder(
            ".hidden",
            &[".hidden/a.mp3".to_string()]
        ));
    }

    #[test]
    fn track_filename_prefers_artist_dash_title() {
        assert_eq!(
            parse_track_filename("TinyMusic/A/周杰伦 - 东风破"),
            ("周杰伦".into(), "东风破".into())
        );
        assert_eq!(
            parse_track_filename("A/纯音乐"),
            ("".into(), "纯音乐".into())
        );
    }

    #[test]
    fn sibling_lookup_is_case_insensitive() {
        let keys = vec![
            ("a/b.JPG".to_string(), "A/B.JPG".to_string()),
            ("a/b.lrc".to_string(), "A/B.lrc".to_string()),
        ];
        assert_eq!(
            find_sibling(&keys, "A/B", &["jpg"]),
            Some("A/B.JPG".to_string())
        );
    }

    #[test]
    fn lrc_parses_multiple_stamps_and_sorts() {
        assert_eq!(parse_lrc("[00:03.00]")[0].text, "");
        let lines = parse_lrc("[00:02.00]two\n[00:01.00][00:03.00]one");
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].time_ms, 1000);
        assert_eq!(lines[1].time_ms, 2000);
        assert_eq!(lines[2].time_ms, 3000);
    }

    #[test]
    fn audio_key_accepts_aac_and_rejects_images() {
        assert!(is_audio_key("a.mp3"));
        assert!(is_audio_key("a.FLAC"));
        assert!(is_audio_key("a.aac"));
        assert!(!is_audio_key("a.jpg"));
    }

    #[test]
    fn s3_format_maps_known_extensions() {
        assert_eq!(s3_audio_format("a.flac").0, Quality::Lossless);
        assert_eq!(s3_audio_format("a.m4a").1.codec, Codec::Aac);
        assert_eq!(s3_audio_format("a.unknown").1.codec, Codec::Unknown);
    }

    #[test]
    fn prefixes_compose() {
        assert_eq!(playlist_prefix("TinyMusic", "A"), "TinyMusic/A/");
        assert_eq!(playlist_prefix("", "A"), "A/");
        assert_eq!(playlist_prefix("TinyMusic", ""), "TinyMusic/");
    }

    #[test]
    fn favorites_live_under_liked_folder() {
        assert_eq!(favorites_folder("TinyMusic"), "TinyMusic/喜欢/");
        assert_eq!(favorites_folder(""), "喜欢/");
        assert!(is_favorite_key("TinyMusic/喜欢/a.mp3", "TinyMusic"));
        assert!(!is_favorite_key("TinyMusic/A/a.mp3", "TinyMusic"));
    }

    #[test]
    fn favorite_key_ignores_case_and_punctuation() {
        assert_eq!(
            favorite_key("5:20AM", "Soldout"),
            favorite_key("5 20am", "SOLDOUT")
        );
        assert_ne!(favorite_key("A", "X"), favorite_key("B", "X"));
    }

    #[test]
    fn favorites_cache_follows_folder_and_keeps_other_providers() {
        let s = Storage::open_in_memory().unwrap();
        let gone = Track {
            provider: "webdav".into(),
            id: "TinyMusic/喜欢/gone.mp3".into(),
            title: "Gone".into(),
            artist: "X".into(),
            ..Track::default()
        };
        let keep = Track {
            provider: "webdav".into(),
            id: "TinyMusic/喜欢/keep.mp3".into(),
            title: "Keep".into(),
            artist: "X".into(),
            ..Track::default()
        };
        let netease = Track {
            provider: "netease".into(),
            id: "42".into(),
            title: "Remote".into(),
            artist: "Y".into(),
            ..Track::default()
        };
        let s3 = Track {
            provider: "s3".into(),
            ..gone.clone()
        };
        s.add_favorite(&gone).unwrap();
        s.add_favorite(&netease).unwrap();
        s.add_favorite(&s3).unwrap();

        // 目录里已经没有 gone.mp3：目录是唯一真相，这条收藏必须清掉
        sync_favorites_cache(&s, "webdav", std::slice::from_ref(&keep));

        let ids: Vec<String> = s
            .list_favorites()
            .unwrap()
            .into_iter()
            .map(|t| format!("{}:{}", t.provider, t.id))
            .collect();
        assert!(ids.iter().any(|k| k == "webdav:TinyMusic/喜欢/keep.mp3"));
        assert!(!ids.iter().any(|k| k == "webdav:TinyMusic/喜欢/gone.mp3"));
        assert!(ids.iter().any(|k| k == "s3:TinyMusic/喜欢/gone.mp3"));
        // 桌面端平台收藏不在「喜欢」目录里，不能被顺手删掉
        assert!(ids.iter().any(|k| k == "netease:42"));
    }

    #[test]
    fn playlist_names_are_validated() {
        assert_eq!(sanitize_playlist_name("  夜航  ").unwrap(), "夜航");
        assert!(sanitize_playlist_name("").is_err());
        assert!(sanitize_playlist_name("a/b").is_err());
        assert!(sanitize_playlist_name("..").is_err());
        assert!(sanitize_playlist_name(FAVORITES_PLAYLIST).is_err());
        assert!(sanitize_playlist_name(ROOT_PLAYLIST_LABEL).is_err());
    }
}
