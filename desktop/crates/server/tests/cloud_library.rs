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
use tinymusic_core::model::Track;

#[derive(Default)]
struct Stub {
    mode: &'static str,
    writes: Vec<String>,
}

async fn serve(
    State(stub): State<Arc<Mutex<Stub>>>,
    uri: Uri,
    method: Method,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let mut stub = stub.lock().unwrap();
    if query.contains_key("list-type") {
        let keys = match stub.mode {
            "denied" => return StatusCode::FORBIDDEN.into_response(),
            "truncated" => return "<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>".into_response(),
            "empty" => "",
            _ if query["prefix"].ends_with("新/") => "",
            _ => "<Contents><Key>库/旧/a.mp3</Key></Contents><Contents><Key>库/旧/b.mp3</Key></Contents>",
        };
        return format!(
            "<ListBucketResult><IsTruncated>false</IsTruncated>{keys}</ListBucketResult>"
        )
        .into_response();
    }
    if method == Method::GET {
        return "audio".into_response();
    }
    stub.writes.push(method.to_string());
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
        local_music::set_favorite(&app, &track("s3", id), true).unwrap();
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
    assert!(report["error"].as_str().unwrap().contains("403"));
    assert_eq!(hearts(&app), ["s3:库/新/a.mp3", "s3:库/旧/b.mp3"]);
    drop(app);
    let app = AppState::new(
        dir.path().to_owned(),
        dir.path().join("music"),
        Arc::new(NoopHost),
    )
    .await
    .unwrap();
    assert_eq!(hearts(&app), ["s3:库/新/a.mp3", "s3:库/旧/b.mp3"]);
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
    for mode in ["denied", "truncated"] {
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
