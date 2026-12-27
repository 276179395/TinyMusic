//! 命令分发：`dispatch(cmd, args)` 是桌面（tm_invoke）与 mobile（HTTP）的共同入口。
//!
//! 参数名与前端一致（camelCase）；返回值沿用各类型自身的 serde 字段名。
//! 只在桌面壳里实现的命令（登录窗口、托盘、更新）不在这里。

use serde_json::Value;

use crate::*;

pub async fn dispatch(
    state: &AppState,
    cmd: &str,
    args: Value,
    sink: Option<ProgressFn>,
    s3_sink: Option<S3FixFn>,
) -> Result<Value, String> {
    match cmd {
        "local_music_list" => {
            let state = state.strong();
            tokio::task::spawn_blocking(move || {
                serde_json::to_value(local_music::library(&state)?).map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| e.to_string())?
        }
        "local_music_folders" => {
            serde_json::to_value(local_music::folders(state)?).map_err(|e| e.to_string())
        }
        "local_music_create_folder" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct A {
                name: String,
            }
            let args: A = serde_json::from_value(args).map_err(|e| format!("参数错误: {e}"))?;
            serde_json::to_value(local_music::create_folder(state, &args.name)?)
                .map_err(|e| e.to_string())
        }
        "local_music_set_folder_track" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct A {
                folder: String,
                id: String,
                included: bool,
            }
            let args: A = serde_json::from_value(args).map_err(|e| format!("参数错误: {e}"))?;
            serde_json::to_value(local_music::set_folder_track(
                state,
                &args.folder,
                &args.id,
                args.included,
            )?)
            .map_err(|e| e.to_string())
        }
        "local_music_set_favorite" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct A {
                track: Track,
                included: bool,
            }
            let args: A = serde_json::from_value(args).map_err(|e| format!("参数错误: {e}"))?;
            serde_json::to_value(local_music::set_favorite(
                state,
                &args.track,
                args.included,
            )?)
            .map_err(|e| e.to_string())
        }
        "local_music_change_folder" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct A {
                id: String,
                name: String,
            }
            let args: A = serde_json::from_value(args).map_err(|e| format!("参数错误: {e}"))?;
            serde_json::to_value(local_music::change_folder(
                state,
                &args.id,
                Some(&args.name),
            )?)
            .map_err(|e| e.to_string())
        }
        "local_music_delete_folder" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct A {
                id: String,
            }
            let args: A = serde_json::from_value(args).map_err(|e| format!("参数错误: {e}"))?;
            serde_json::to_value(local_music::change_folder(state, &args.id, None)?)
                .map_err(|e| e.to_string())
        }
        "local_music_remove" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct A {
                id: String,
            }
            let args: A = serde_json::from_value(args).map_err(|e| format!("参数错误: {e}"))?;
            local_music::remove(state, &args.id)?;
            Ok(Value::Null)
        }
        "playback_cache_queue" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct A {
                track: Track,
            }
            let args: A = serde_json::from_value(args).map_err(|e| format!("参数错误: {e}"))?;
            playback_cache::queue(state, args.track);
            Ok(Value::Null)
        }
        "playback_cache_clear" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                cache_dir: Option<String>,
            }
            let args: A = serde_json::from_value(args).map_err(|e| format!("参数错误: {e}"))?;
            playback_cache::clear(state, args.cache_dir.as_deref()).await?;
            Ok(Value::Null)
        }
        "player_prefetch" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct A {
                track: Track,
            }
            let args: A = serde_json::from_value(args).map_err(|e| format!("参数错误: {e}"))?;
            serde_json::to_value(playback_prefetch::start(state, args.track).await?)
                .map_err(|e| e.to_string())
        }
        "player_prefetch_status" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct A {
                track: Track,
            }
            let args: A = serde_json::from_value(args).map_err(|e| format!("参数错误: {e}"))?;
            serde_json::to_value(playback_prefetch::status(state, &args.track))
                .map_err(|e| e.to_string())
        }
        "resolve" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                track: Track,
                quality: String,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = resolve(state, a.track, a.quality).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "track_qualities" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                track: Track,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = track_qualities(state, a.track).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "track_detail" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                provider: String,
                track: Track,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = track_detail(state, a.provider, a.track).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "player_open" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                track: Track,
                quality: String,
                force_refresh: Option<bool>,
                allow_local: Option<bool>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out =
                player_open(state, a.track, a.quality, a.force_refresh, a.allow_local).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "download_start" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                track: Track,
                quality: Option<String>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let cb: ProgressFn = sink.ok_or_else(|| "缺少进度回调".to_string())?;
            let out = download_start(state, a.track, a.quality, cb).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "download_list" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {}
            #[allow(unused_variables)]
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = download_list(state)?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "download_clear" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {}
            #[allow(unused_variables)]
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            download_clear(state)?;
            Ok(Value::Null)
        }
        "download_failures" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {}
            #[allow(unused_variables)]
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = download_failures(state)?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "download_failure_dismiss" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                id: String,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            download_failure_dismiss(state, a.id)?;
            Ok(Value::Null)
        }
        "download_failures_clear" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {}
            #[allow(unused_variables)]
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            download_failures_clear(state)?;
            Ok(Value::Null)
        }
        "download_retry_failed" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                ids: Vec<String>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = download_retry_failed(state, a.ids).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "favorite_add" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                track: Track,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            favorite_add(state, a.track)?;
            Ok(Value::Null)
        }
        "favorite_remove" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                provider: String,
                id: String,
                /// 收藏存在「喜欢」目录里，key 跟歌单里的原始 key 不同：带上标题/歌手才能认出来
                #[serde(default)]
                title: Option<String>,
                #[serde(default)]
                artist: Option<String>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            favorite_remove(state, a.provider, a.id, a.title, a.artist)?;
            Ok(Value::Null)
        }
        "favorite_list" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {}
            #[allow(unused_variables)]
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = favorite_list(state)?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "favorite_check" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                provider: String,
                id: String,
                /// 标题/歌手：收藏存在「喜欢」目录里，key 跟歌单里的原始 key 不一样，
                /// 前端把这两项带上才能认出「同一首歌」
                #[serde(default)]
                title: Option<String>,
                #[serde(default)]
                artist: Option<String>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = favorite_check(state, a.provider, a.id, a.title, a.artist)?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "favorites_pull" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {}
            #[allow(unused_variables)]
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = favorites_pull(state).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "settings_get" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {}
            #[allow(unused_variables)]
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            state.settings_snapshot().public_settings()
        }
        "settings_set" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                settings: Settings,
            }
            let keep = credentials::FIELDS.map(|key| args["settings"].get(key).is_none());
            let a: A = serde_json::from_value(args).map_err(|_| "设置参数错误")?;
            let state = state.strong();
            tokio::task::spawn_blocking(move || update_settings(&state, a.settings, keep))
                .await
                .map_err(|e| e.to_string())??;
            Ok(Value::Null)
        }
        "quality_set" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                quality: String,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = quality_set(state, a.quality)?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "quality_capabilities" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {}
            #[allow(unused_variables)]
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = quality_capabilities();
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "download_batch" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                tracks: Vec<Track>,
                quality: Option<String>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let cb: ProgressFn = sink.ok_or_else(|| "缺少进度回调".to_string())?;
            let out = download_batch(state, a.tracks, a.quality, cb).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "s3_test" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {}
            #[allow(unused_variables)]
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = s3_test(state).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "s3_playlists" | "s3_playlist_listing" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {}
            #[allow(unused_variables)]
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            if cmd == "s3_playlist_listing" {
                return serde_json::to_value(playlist_listing(state).await?)
                    .map_err(|e| e.to_string());
            }
            let out = s3_playlists(state).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "s3_playlist_tracks" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                name: String,
                root: Option<bool>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = s3_playlist_tracks(state, a.name, a.root).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "s3_playlist_purge" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                name: String,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            s3_playlist_purge(state, a.name).await?;
            Ok(Value::Null)
        }
        "s3_playlist_rename" | "s3_playlist_rename_report" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                old: String,
                new: String,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            if cmd == "s3_playlist_rename_report" {
                let out = playlist_rename_report(state, a.old, a.new).await?;
                return serde_json::to_value(out).map_err(|e| e.to_string());
            }
            let out = s3_playlist_rename(state, a.old, a.new).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "s3_cover" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                key: String,
                provider: Option<String>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = s3_cover(state, a.key, a.provider).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "s3_track_delete" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                key: String,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            s3_track_delete(state, a.key).await?;
            Ok(Value::Null)
        }
        "s3_playlists_reorder" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                names: Vec<String>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            s3_playlists_reorder(state, a.names)?;
            Ok(Value::Null)
        }
        "s3_playlist_create" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                name: String,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = s3_playlist_create(state, a.name).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "s3_download" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                track: Track,
                quality: Option<String>,
                playlist: Option<String>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let cb: ProgressFn = sink.ok_or_else(|| "缺少进度回调".to_string())?;
            let out = s3_download(state, a.track, a.quality, a.playlist, cb).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "s3_download_batch" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                tracks: Vec<Track>,
                quality: Option<String>,
                playlist: Option<String>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let cb: ProgressFn = sink.ok_or_else(|| "缺少进度回调".to_string())?;
            let out = s3_download_batch(state, a.tracks, a.quality, a.playlist, cb).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "s3_integrity_check" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                playlist: Option<String>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let out = s3_integrity_check(state, a.playlist).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "s3_integrity_fix" => {
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct A {
                playlist: Option<String>,
                ids: Vec<String>,
            }
            let a: A =
                serde_json::from_value(args.clone()).map_err(|e| format!("参数错误: {e}"))?;
            let cb: S3FixFn = s3_sink.ok_or_else(|| "缺少进度回调".to_string())?;
            let out = s3_integrity_fix(state, a.playlist, a.ids, cb).await?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        other => Err(format!("未知命令: {other}")),
    }
}
