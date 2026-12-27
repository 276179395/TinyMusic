use axum::{
    extract::{Query, State},
    http::{Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    Router,
};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tinymusic_app::{dispatch::dispatch, local_music, s3_playlist_rename, AppState, NoopHost};
use tinymusic_core::model::{Quality, Track};

#[derive(Default)]
struct Stub {
    mode: &'static str,
    writes: Vec<String>,
    deleted: Vec<String>,
}

async fn serve(
    State(stub): State<Arc<Mutex<Stub>>>,
    uri: Uri,
    method: Method,
    Query(query): Query<HashMap<String, String>>,
    // 等 PUT/MOVE 的请求体读完再应答，避免 Windows 上连接重置吞掉预期的 403。
    body: axum::body::Bytes,
) -> Response {
    let mut stub = stub.lock().unwrap();
    if query.contains_key("list-type") {
        let keys = match stub.mode {
            "occupied-later" if query["prefix"].ends_with("新/") && !query.contains_key("continuation-token") => return "<ListBucketResult><IsTruncated>true</IsTruncated><NextContinuationToken>next</NextContinuationToken></ListBucketResult>".into_response(),
            "occupied-later" if query["prefix"].ends_with("新/") => "<Contents><Key>库/新/a.mp3</Key></Contents>",
            "bad-path" => "<Contents><Key>库/旧/a.mp3</Key></Contents><Contents><Key>库/旧/../b.mp3</Key></Contents>",
            "denied" => return StatusCode::FORBIDDEN.into_response(),
            "truncated" => return "<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>".into_response(),
            "empty" => "",
            "missing-flag" => return "<ListBucketResult><KeyCount>2</KeyCount><NextContinuationToken>p2</NextContinuationToken></ListBucketResult>".into_response(),
            "bad-count" => return "<ListBucketResult><IsTruncated>false</IsTruncated><KeyCount>1</KeyCount></ListBucketResult>".into_response(),
            "paged" | "broken-page" if !query.contains_key("continuation-token") => return "<ListBucketResult><IsTruncated>true</IsTruncated><NextContinuationToken>p2</NextContinuationToken><Contents><Key>库/旧/a.mp3</Key></Contents></ListBucketResult>".into_response(),
            "broken-page" => return StatusCode::BAD_GATEWAY.into_response(),
            "paged" => "<Contents><Key>库/旧/b.mp3</Key></Contents>",
            "other-folder" => "<Contents><Key>库/其他/a.mp3</Key></Contents>",
            _ if query["prefix"].ends_with("新/") => "",
            _ => "<Contents><Key>库/旧/a.mp3</Key></Contents><Contents><Key>库/旧/b.mp3</Key></Contents>",
        };
        return format!(
            "<ListBucketResult><IsTruncated>false</IsTruncated>{keys}</ListBucketResult>"
        )
        .into_response();
    }
    if method.as_str() == "PROPFIND" {
        return (StatusCode::MULTI_STATUS, r#"<D:multistatus xmlns:D="DAV:"><D:response><D:href>a.mp3</D:href><D:propstat><D:prop><D:resourcetype/></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"#).into_response();
    }
    if method == Method::GET {
        if stub.mode == "login" {
            return axum::response::Html("login").into_response();
        }
        if matches!(stub.mode, "range" | "range-200") {
            let status = if stub.mode == "range" {
                StatusCode::PARTIAL_CONTENT
            } else {
                StatusCode::OK
            };
            return (status, [("content-range", "bytes 0-1/5")], "au").into_response();
        }
        if stub.mode == "no-data" {
            return StatusCode::NO_CONTENT.into_response();
        }
        return "audio".into_response();
    }
    if method == Method::DELETE {
        stub.deleted.push(uri.path().to_owned());
        if stub.mode == "delete-login" {
            return axum::response::Html("login").into_response();
        }
    }
    if method == Method::PUT {
        assert_eq!(&body[..], b"audio");
    }
    stub.writes.push(method.to_string());
    if method == Method::PUT {
        match stub.mode {
            "put-login" => return axum::response::Html("login").into_response(),
            "put-accepted" => return StatusCode::ACCEPTED.into_response(),
            _ => {}
        }
    }
    if stub.mode == "denied"
        || (stub.mode == "partial" && method == Method::PUT && uri.path().ends_with("b.mp3"))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn setup() -> (tempfile::TempDir, Arc<AppState>, Arc<Mutex<Stub>>) {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::new(
        dir.path().to_owned(),
        dir.path().join("music"),
        Arc::new(NoopHost),
    )
    .await
    .unwrap();
    let stub = Arc::new(Mutex::new(Stub::default()));
    let router = Router::new().fallback(serve).with_state(stub.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    {
        let mut s = state.settings.lock().unwrap();
        s.s3_enabled = true;
        s.s3_endpoint = endpoint.clone();
        s.s3_bucket = "music".into();
        s.s3_path_style = true;
        s.s3_access_key = "id".into();
        s.s3_secret_key = "secret".into();
        s.s3_prefix = "库".into();
        s.webdav_endpoint = endpoint;
        s.webdav_root = "库".into();
    }
    (dir, state, stub)
}

fn track(provider: &str, id: &str) -> Track {
    Track {
        provider: provider.into(),
        id: id.into(),
        title: "测试".into(),
        ..Default::default()
    }
}

fn hearts(state: &AppState) -> Vec<String> {
    let mut ids = local_music::folders(state).unwrap()[0]
        .cloud_tracks
        .iter()
        .map(Track::key)
        .collect::<Vec<_>>();
    ids.sort();
    ids
}

#[tokio::test]
async fn partial_s3_rename_only_updates_moved_favorites() {
    let (dir, app, stub) = setup().await;
    for id in ["库/旧/a.mp3", "库/旧/b.mp3"] {
        let song = track("s3", id);
        local_music::set_favorite(&app, &song, true).unwrap();
        let path = dir.path().join(id.rsplit('/').next().unwrap());
        std::fs::write(&path, b"audio").unwrap();
        app.storage
            .insert_download(
                id,
                &song,
                Quality::Standard,
                path.to_str().unwrap(),
                5,
                "done",
            )
            .unwrap();
    }
    stub.lock().unwrap().mode = "partial";
    let report = dispatch(
        &app,
        "s3_playlist_rename_report",
        json!({"old":"旧","new":"新"}),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(report["moves"], json!([["库/旧/a.mp3", "库/新/a.mp3"]]));
    assert!(
        report["error"].as_str().unwrap().contains("403"),
        "{report}"
    );
    assert_eq!(hearts(&app), ["s3:库/新/a.mp3", "s3:库/旧/b.mp3"]);
    assert!(app
        .storage
        .find_local_download("s3", "库/旧/a.mp3")
        .unwrap()
        .is_none());
    assert!(app
        .storage
        .find_local_download("s3", "库/旧/b.mp3")
        .unwrap()
        .is_some());
    drop(app);
    let app = AppState::new(
        dir.path().to_owned(),
        dir.path().join("music"),
        Arc::new(NoopHost),
    )
    .await
    .unwrap();
    assert_eq!(hearts(&app), ["s3:库/新/a.mp3", "s3:库/旧/b.mp3"]);
    let source = tinymusic_app::player_open(
        &app,
        track("s3", "库/新/a.mp3"),
        "standard".into(),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(source.via, "local");
    local_music::set_favorite(&app, &track("s3", "库/新/a.mp3"), false).unwrap();
    assert_eq!(hearts(&app), ["s3:库/旧/b.mp3"]);
    assert_eq!(stub.lock().unwrap().writes, ["PUT", "DELETE", "PUT"]);
}

#[tokio::test]
async fn webdav_move_respects_provider_and_directory_boundaries() {
    let (_dir, app, stub) = setup().await;
    app.settings.lock().unwrap().webdav_enabled = true;
    for (p, id) in [
        ("s3", "库/旧/a.mp3"),
        ("webdav", "库/旧/a.mp3"),
        ("webdav", "库/旧版/a.mp3"),
    ] {
        local_music::set_favorite(&app, &track(p, id), true).unwrap();
    }
    assert!(stub.lock().unwrap().writes.is_empty());
    let before = hearts(&app);
    stub.lock().unwrap().mode = "denied";
    assert!(s3_playlist_rename(&app, "旧".into(), "新".into())
        .await
        .is_err());
    assert_eq!(hearts(&app), before);
    stub.lock().unwrap().mode = "";
    s3_playlist_rename(&app, "旧".into(), "新".into())
        .await
        .unwrap();
    assert_eq!(
        hearts(&app),
        [
            "s3:库/旧/a.mp3",
            "webdav:库/新/a.mp3",
            "webdav:库/旧版/a.mp3"
        ]
    );
    assert_eq!(stub.lock().unwrap().writes, ["MOVE", "MOVE"]);
}

#[tokio::test]
async fn listing_preserves_counts_on_error_but_accepts_empty_success() {
    let (_dir, app, stub) = setup().await;
    let list = || dispatch(&app, "s3_playlist_listing", json!({}), None, None);
    let live = list().await.unwrap();
    assert_eq!(live["playlists"][0]["count"], 2);
    assert!(live["error"].is_null());
    for mode in [
        "denied",
        "truncated",
        "missing-flag",
        "bad-count",
        "broken-page",
    ] {
        stub.lock().unwrap().mode = mode;
        let cached = list().await.unwrap();
        assert!(cached["error"].is_string());
        assert_eq!(cached["playlists"], live["playlists"]);
        assert!(dispatch(&app, "s3_playlists", json!({}), None, None)
            .await
            .is_err());
    }
    app.settings.lock().unwrap().s3_bucket = "other".into();
    assert_eq!(list().await.unwrap()["playlists"], json!([]));
    app.settings.lock().unwrap().s3_bucket = "music".into();
    stub.lock().unwrap().mode = "empty";
    assert_eq!(list().await.unwrap(), json!({"playlists":[],"error":null}));
    stub.lock().unwrap().mode = "denied";
    assert_eq!(list().await.unwrap()["playlists"], json!([]));
}

#[tokio::test]
async fn incomplete_get_never_publishes_or_deletes_source() {
    let (_dir, app, stub) = setup().await;
    for mode in ["range", "range-200", "no-data", "login"] {
        stub.lock().unwrap().mode = mode;
        assert!(s3_playlist_rename(&app, "旧".into(), "新".into())
            .await
            .is_err());
        assert!(stub.lock().unwrap().writes.is_empty());
    }
}

#[tokio::test]
async fn unconfirmed_put_never_deletes_source() {
    for mode in ["put-login", "put-accepted"] {
        let (_dir, app, stub) = setup().await;
        stub.lock().unwrap().mode = mode;
        assert!(s3_playlist_rename(&app, "旧".into(), "新".into())
            .await
            .is_err());
        assert_eq!(stub.lock().unwrap().writes, ["PUT"]);
    }
}

#[tokio::test]
async fn deleting_a_track_never_leaves_the_music_root() {
    let (_dir, app, stub) = setup().await;
    for key in ["库副本/a.mp3", "库/../a.mp3", "库/旧/a.lrc"] {
        assert!(
            dispatch(&app, "s3_track_delete", json!({"key":key}), None, None)
                .await
                .is_err()
        );
    }
    assert!(stub.lock().unwrap().deleted.is_empty());
}

#[tokio::test]
async fn rename_requires_empty_destination_and_confirmed_deletion() {
    let (_dir, app, stub) = setup().await;
    stub.lock().unwrap().mode = "occupied-later";
    assert!(s3_playlist_rename(&app, "旧".into(), "新".into())
        .await
        .is_err());
    assert!(stub.lock().unwrap().writes.is_empty());

    stub.lock().unwrap().mode = "delete-login";
    local_music::set_favorite(&app, &track("s3", "库/旧/a.mp3"), true).unwrap();
    assert!(s3_playlist_rename(&app, "旧".into(), "新".into())
        .await
        .is_err());
    assert_eq!(hearts(&app), ["s3:库/旧/a.mp3"]);
}

#[tokio::test]
async fn purge_validates_all_pages_before_deleting() {
    let (_dir, app, stub) = setup().await;
    assert!(tinymusic_app::s3_playlist_purge(&app, " 旧 ".into())
        .await
        .is_err());
    let purge = || dispatch(&app, "s3_playlist_purge", json!({"name":"旧"}), None, None);
    for mode in ["broken-page", "other-folder", "bad-path"] {
        stub.lock().unwrap().mode = mode;
        assert!(purge().await.is_err());
        assert!(stub.lock().unwrap().writes.is_empty());
    }
    stub.lock().unwrap().mode = "paged";
    purge().await.unwrap();
    let stub = stub.lock().unwrap();
    assert_eq!(stub.deleted.len(), 2);
    assert!(stub.deleted[0].ends_with("a.mp3") && stub.deleted[1].ends_with("b.mp3"));
}

#[tokio::test]
async fn disabled_cloud_downloads_can_retry_after_reconnect() {
    let (_dir, app, _stub) = setup().await;
    app.settings.lock().unwrap().s3_enabled = false;
    let tracks = ["a", "b", "c"].map(|name| track("s3", &format!("库/旧/{name}.mp3")));
    assert!(
        tinymusic_app::download_start(&app, tracks[0].clone(), None, Arc::new(|_| {}))
            .await
            .is_err()
    );
    assert!(
        tinymusic_app::download_batch(&app, tracks[1..].to_vec(), None, Arc::new(|_| {}))
            .await
            .is_err()
    );
    let failures = app.storage.list_download_failures().unwrap();
    assert_eq!(failures.len(), 3);
    assert!(failures.iter().all(|f| f.parts[0].part == "audio"));
    app.settings.lock().unwrap().s3_enabled = true;
    let left =
        tinymusic_app::download_retry_failed(&app, failures.into_iter().map(|f| f.id).collect())
            .await
            .unwrap();
    assert!(left.is_empty());
    let rows = app.storage.list_downloads().unwrap();
    assert_eq!(rows.len(), 3);
    for row in rows {
        assert_eq!(std::fs::read(row.path).unwrap(), b"audio");
    }
}

#[tokio::test]
async fn signed_cover_is_removed_only_from_managed_favorites() {
    let (dir, app, _stub) = setup().await;
    let mut song = track("s3", "库/旧/a.mp3");
    song.cover = Some("https://example.test/c?X-Amz-Credential=demo&X-Amz-Signature=test".into());
    local_music::set_favorite(&app, &song, true).unwrap();
    let folder = dir.path().join("music/喜欢");
    let path = std::fs::read_dir(&folder)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(!std::fs::read_to_string(&path).unwrap().contains("X-Amz"));
    let mut old = json!(song);
    old["extra"] = json!("kept");
    let other = folder.join("other.json");
    for target in [&path, &other] {
        std::fs::write(target, old.to_string()).unwrap();
    }
    local_music::migrate(&app, vec![], false).unwrap();
    let clean: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(clean["extra"], "kept");
    assert!(clean["cover"].is_null());
    assert_eq!(std::fs::read_to_string(other).unwrap(), old.to_string());
    assert!(song.cover.is_some());
}

#[tokio::test]
async fn rename_preserves_offline_cache_for_both_protocols() {
    for provider in ["webdav", "s3"] {
        let (_dir, app, stub) = setup().await;
        app.settings.lock().unwrap().webdav_enabled = provider == "webdav";
        let old = track(provider, "库/旧/a.mp3");
        dispatch(
            &app,
            "playback_cache_queue",
            json!({"track":old}),
            None,
            None,
        )
        .await
        .unwrap();
        let cache = std::path::PathBuf::from(app.settings_snapshot().cache_dir)
            .join("TinyMusic-playback-cache");
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if std::fs::read_dir(&cache).is_ok_and(|mut entries| {
                    entries.any(|e| {
                        e.unwrap()
                            .path()
                            .extension()
                            .is_some_and(|ext| ext == "mp3")
                    })
                }) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(15)).await;
            }
        })
        .await
        .unwrap();
        let audio = std::fs::read_dir(&cache)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|ext| ext == "mp3"))
            .unwrap();
        std::fs::write(audio.with_extension("lrc"), "lyrics").unwrap();
        if provider == "s3" {
            stub.lock().unwrap().mode = "partial";
        }
        let result = tinymusic_app::playlist_rename_report(&app, "旧".into(), "新".into())
            .await
            .unwrap();
        assert_eq!(
            result.error.is_some(),
            provider == "s3",
            "{:?}",
            result.error
        );
        {
            let mut settings = app.settings.lock().unwrap();
            settings.webdav_enabled = false;
            settings.s3_enabled = false;
        }
        let source = tinymusic_app::player_open(
            &app,
            track(provider, "库/新/a.mp3"),
            "standard".into(),
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(source.via, "cache");
        assert!(!audio.exists());
        let moved = std::fs::read_dir(cache)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|ext| ext == "mp3"))
            .unwrap();
        assert_eq!(std::fs::read(&moved).unwrap(), b"audio");
        assert_eq!(
            std::fs::read(moved.with_extension("lrc")).unwrap(),
            b"lyrics"
        );
        assert!(app.storage.list_downloads().unwrap().is_empty());
    }
}
