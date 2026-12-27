//! 用限制请求体大小的本地代理验证 PUT 降档、字节顺序和失败清理。
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Query, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    Router,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tinymusic_core::{
    http::HttpClient,
    s3::{S3Config, S3},
};

const MIB: usize = 1024 * 1024;

#[derive(Default)]
struct Proxy {
    limit: usize,
    puts: Vec<usize>,
    aborts: usize,
    deny: bool,
    reject_tail: bool,
    fail_merge: bool,
    active: bool,
    bytes: Vec<u8>,
}

async fn handle(
    State(proxy): State<Arc<Mutex<Proxy>>>,
    method: Method,
    Query(query): Query<HashMap<String, String>>,
    body: Bytes,
) -> Response {
    let mut p = proxy.lock().unwrap();
    match method {
        Method::POST if query.contains_key("uploads") => {
            assert!(!p.active);
            p.active = true;
            "<UploadId>test</UploadId>".into_response()
        }
        Method::PUT => {
            p.puts.push(body.len());
            if p.deny {
                return StatusCode::FORBIDDEN.into_response();
            }
            if body.len() > p.limit || (p.reject_tail && body.len() == MIB) {
                return StatusCode::PAYLOAD_TOO_LARGE.into_response();
            }
            assert_eq!(p.active, query.contains_key("partNumber"));
            p.bytes.extend_from_slice(&body);
            ([("etag", "test")], "").into_response()
        }
        Method::DELETE => {
            assert!(p.active);
            p.aborts += 1;
            p.bytes.clear();
            p.active = false;
            StatusCode::NO_CONTENT.into_response()
        }
        Method::POST if p.fail_merge => "<Error><Code>InvalidPart</Code></Error>".into_response(),
        Method::POST => {
            assert!(p.active);
            p.active = false;
            "<CompleteMultipartUploadResult/>".into_response()
        }
        _ => StatusCode::BAD_REQUEST.into_response(),
    }
}

async fn setup(limit: usize) -> (S3, Arc<Mutex<Proxy>>) {
    let proxy = Arc::new(Mutex::new(Proxy {
        limit: limit * MIB,
        ..Default::default()
    }));
    let app = Router::new()
        .fallback(handle)
        .layer(DefaultBodyLimit::disable())
        .with_state(proxy.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cfg = S3Config {
        endpoint: format!("http://{}", listener.local_addr().unwrap()),
        bucket: "demo".into(),
        path_style: true,
        access_key: "id".into(),
        secret_key: "key".into(),
        ..Default::default()
    };
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (S3::new(cfg, HttpClient::new(0, 4).client().clone()), proxy)
}

#[tokio::test]
async fn shrinks_parts_and_preserves_audio() {
    let (s3, proxy) = setup(6).await;
    let mut audio = vec![0; 25 * MIB + 17];
    for (i, chunk) in audio.chunks_mut(MIB).enumerate() {
        chunk.fill(i as u8);
    }
    s3.put_object("歌.flac", audio.clone(), "audio/flac")
        .await
        .unwrap();
    let p = proxy.lock().unwrap();
    assert_eq!(
        p.puts,
        [
            16 * MIB,
            8 * MIB,
            5 * MIB,
            5 * MIB,
            5 * MIB,
            5 * MIB,
            5 * MIB,
            17
        ]
    );
    assert_eq!(p.aborts, 2);
    assert!(!p.active);
    assert!(p.bytes == audio);
}

#[tokio::test]
async fn rejected_single_put_falls_back_and_merge_failure_aborts() {
    let (s3, proxy) = setup(8).await;
    proxy.lock().unwrap().fail_merge = true;
    let error = s3
        .put_object("a", vec![1; 10 * MIB], "audio/mpeg")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("InvalidPart"));
    let p = proxy.lock().unwrap();
    assert_eq!(p.puts, [10 * MIB, 8 * MIB, 2 * MIB]);
    assert_eq!(p.aborts, 1);
    assert!(!p.active);
}

#[tokio::test]
async fn stops_at_minimum_and_does_not_retry_forbidden() {
    let (s3, proxy) = setup(4).await;
    let error = s3
        .put_object("a", vec![1; 6 * MIB], "audio/mpeg")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("413"));
    assert!(error.to_string().contains("client_max_body_size"));
    proxy.lock().unwrap().deny = true;
    let error = s3
        .put_object("b", vec![1; 7 * MIB], "audio/mpeg")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("403"));
    let p = proxy.lock().unwrap();
    assert_eq!(p.puts, [6 * MIB, 5 * MIB, 7 * MIB]);
    assert_eq!(p.aborts, 1);
}

#[tokio::test]
async fn small_single_put_falls_back_directly_to_five_mib() {
    let (s3, proxy) = setup(5).await;
    let audio = vec![77; 7 * MIB];
    s3.put_object("small.mp3", audio.clone(), "audio/mpeg")
        .await
        .unwrap();
    let p = proxy.lock().unwrap();
    assert_eq!(p.puts, [7 * MIB, 5 * MIB, 2 * MIB]);
    assert!(p.bytes == audio);
    assert_eq!(p.aborts, 0);
}

#[tokio::test]
async fn rejected_tail_never_restarts_with_larger_parts() {
    let (s3, proxy) = setup(16).await;
    proxy.lock().unwrap().reject_tail = true;
    let err = s3
        .put_object("tail.mp3", vec![0; 17 * MIB], "audio/mpeg")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("413"));
    let p = proxy.lock().unwrap();
    assert_eq!(p.puts, [17 * MIB, 16 * MIB, MIB]);
    assert_eq!(p.aborts, 1);
    assert!(!p.active);
}
