use std::time::Duration;
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener},
};

use pulse_http::body::{Body, MultipartField, PartValue};
use pulse_http::download::DownloadTarget;
use pulse_http::http::{Auth, Client, Error, Options, Request, Response, Row, Verb};
use tokio::sync::oneshot;
use wiremock::matchers::{body_string, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client() -> Client {
    Client::new(Duration::from_secs(1)).unwrap()
}

fn row(name: &str, value: &str) -> Row {
    Row {
        enabled: true,
        name: name.into(),
        value: value.into(),
        sensitive: false,
    }
}

async fn execute(client: &Client, input: Request, options: Options) -> Result<Response, Error> {
    let (_cancel, receive) = oneshot::channel();
    client.execute(input, options, receive).await
}

#[tokio::test]
async fn sends_every_method_and_keeps_http_error_responses() {
    let server = MockServer::start().await;
    let client = client();
    for verb in Verb::ALL {
        Mock::given(method(verb.label()))
            .and(path("/method"))
            .respond_with(ResponseTemplate::new(418).set_body_string("blocked"))
            .expect(1)
            .mount(&server)
            .await;
        let response = execute(
            &client,
            Request {
                url: format!("{}/method", server.uri()),
                verb,
                ..Request::default()
            },
            Options::default(),
        )
        .await
        .unwrap();
        assert_eq!(response.status, 418);
        assert!(response.interruption.is_none());
        if verb == Verb::Head {
            assert!(response.body.is_empty());
        } else {
            assert_eq!(response.body, b"blocked");
        }
    }
}

#[tokio::test]
async fn sends_duplicate_unicode_queries_and_headers_with_auth() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/items"))
        .and(query_param("name", "hà nội"))
        .and(header("authorization", "Bearer fixture-token"))
        .and(body_string("hello"))
        .respond_with(ResponseTemplate::new(202))
        .expect(1)
        .mount(&server)
        .await;
    let response = execute(
        &client(),
        Request {
            verb: Verb::Post,
            url: format!("{}/items?name=first", server.uri()),
            params: vec![
                row("name", "hà nội"),
                Row {
                    enabled: false,
                    ..row("skip", "skip")
                },
            ],
            headers: vec![row("x-test", "a"), row("x-test", "b")],
            body: Body::Text("hello".into()),
            auth: Auth::Bearer("fixture-token".into()),
        },
        Options::default(),
    )
    .await
    .unwrap();
    let requests = server.received_requests().await.unwrap();
    let request = requests.first().unwrap();
    assert_eq!(
        request.url.query_pairs().collect::<Vec<_>>(),
        [
            ("name".into(), "first".into()),
            ("name".into(), "hà nội".into())
        ]
    );
    assert_eq!(
        request.headers.get_all("x-test").iter().collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(response.status, 202);
}

#[tokio::test]
async fn supports_basic_and_api_key_auth() {
    let server = MockServer::start().await;
    Mock::given(path("/basic"))
        .and(header("authorization", "Basic ZGV2OnBhc3M="))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/header"))
        .and(header("x-demo-key", "fixture-key"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/query"))
        .and(query_param("key", "fixture-key"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let client = client();
    for (path, auth) in [
        (
            "basic",
            Auth::Basic {
                username: "dev".into(),
                password: "pass".into(),
            },
        ),
        (
            "header",
            Auth::ApiHeader {
                name: "x-demo-key".into(),
                value: "fixture-key".into(),
            },
        ),
        (
            "query",
            Auth::ApiQuery {
                name: "key".into(),
                value: "fixture-key".into(),
            },
        ),
    ] {
        let response = execute(
            &client,
            Request {
                url: format!("{}/{path}", server.uri()),
                auth,
                ..Request::default()
            },
            Options::default(),
        )
        .await
        .unwrap();
        assert_eq!(response.status, 204);
    }
}

#[tokio::test]
async fn redirects_only_read_requests_within_the_origin_and_when_enabled() {
    let server = MockServer::start().await;
    let outside = MockServer::start().await;
    Mock::given(path("/cross"))
        .respond_with(ResponseTemplate::new(307).insert_header("location", outside.uri()))
        .mount(&server)
        .await;
    Mock::given(path("/inside"))
        .respond_with(ResponseTemplate::new(307).insert_header("location", "/done"))
        .mount(&server)
        .await;
    Mock::given(path("/done"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let client = client();
    for (verb, path, follow, status) in [
        (Verb::Get, "inside", false, 307),
        (Verb::Get, "inside", true, 204),
        (Verb::Post, "inside", true, 307),
        (Verb::Get, "cross", true, 307),
    ] {
        let response = execute(
            &client,
            Request {
                verb,
                url: format!("{}/{path}", server.uri()),
                auth: Auth::Bearer("fixture-token".into()),
                ..Request::default()
            },
            Options {
                same_origin_redirects: follow,
                ..Options::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(response.status, status);
    }
    assert!(outside.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn timeout_cancel_and_resend_do_not_share_lifecycle() {
    let server = MockServer::start().await;
    Mock::given(path("/slow"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(2)))
        .mount(&server)
        .await;
    Mock::given(path("/fast"))
        .respond_with(ResponseTemplate::new(200).set_body_string("new response"))
        .expect(1)
        .mount(&server)
        .await;
    let client = client();
    let slow = Request {
        url: format!("{}/slow", server.uri()),
        ..Request::default()
    };

    let result = execute(
        &client,
        slow.clone(),
        Options {
            timeout: Duration::from_millis(30),
            ..Options::default()
        },
    )
    .await;
    assert!(matches!(result, Err(Error::Timeout)));
    let (send, receive) = oneshot::channel();
    let cancel = async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        send.send(()).unwrap();
    };
    let (result, ()) = tokio::join!(client.execute(slow, Options::default(), receive), cancel);
    assert!(matches!(result, Err(Error::Cancelled)));
    let response = execute(
        &client,
        Request {
            url: format!("{}/fast", server.uri()),
            ..Request::default()
        },
        Options::default(),
    )
    .await
    .unwrap();
    assert_eq!(response.body, b"new response");
}

#[tokio::test]
async fn rejects_credentials_in_url_and_invalid_header_values() {
    let client = client();
    for (request, expected) in [
        (
            Request {
                url: "ftp://localhost".into(),
                ..Request::default()
            },
            Error::InvalidUrl,
        ),
        (
            Request {
                url: "https://fixture:password@localhost".into(),
                ..Request::default()
            },
            Error::UrlCredentials,
        ),
        (
            Request {
                url: "https://localhost".into(),
                headers: vec![row("x-test", "line\nbreak")],
                ..Request::default()
            },
            Error::InvalidHeader(1),
        ),
    ] {
        let result = execute(&client, request, Options::default()).await;
        assert!(matches!(result, Err(error) if error == expected));
    }
}

fn one_response(wire: &'static [u8]) -> (SocketAddr, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request_start = [0; 512];
        assert!(stream.read(&mut request_start).unwrap() > 0);
        stream.write_all(wire).unwrap();
    });
    (address, worker)
}

#[tokio::test]
async fn tls_failure_is_distinct_from_a_transport_error() {
    let (address, worker) = one_response(b"\x15\x03\x03\x00\x02\x02\x28");
    let result = execute(
        &client(),
        Request {
            url: format!("https://{address}"),
            ..Request::default()
        },
        Options::default(),
    )
    .await;
    worker.join().unwrap();
    assert!(matches!(result, Err(Error::Tls)));
}

#[tokio::test]
async fn preserves_status_and_available_bytes_when_a_body_is_interrupted() {
    let (address, worker) = one_response(b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\npartial");
    let response = execute(
        &client(),
        Request {
            url: format!("http://{address}"),
            ..Request::default()
        },
        Options::default(),
    )
    .await
    .unwrap();
    worker.join().unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"partial");
    assert_eq!(response.interruption, Some(Error::ResponseRead));
}

#[tokio::test]
async fn limits_the_preview_without_confusing_it_with_bytes_read() {
    let server = MockServer::start().await;
    let preview = 1024 * 1024;
    let encoded = vec![b'a'; preview + 4096];
    Mock::given(path("/body"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(encoded))
        .mount(&server)
        .await;
    let response = execute(
        &client(),
        Request {
            url: format!("{}/body", server.uri()),
            ..Request::default()
        },
        Options {
            retained_bytes: preview,
            ..Options::default()
        },
    )
    .await
    .unwrap();
    assert!(response.interruption.is_none());
    assert!(response.truncated());
    assert_eq!(response.body.len(), preview);
    assert_eq!(response.received_bytes as usize, preview + 4096);
}

#[tokio::test]
async fn prepares_json_form_multipart_and_binary_bodies() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(201))
        .expect(4)
        .mount(&server)
        .await;
    let file = tempfile::NamedTempFile::new().unwrap();
    let bytes = [0_u8, 11, 255, 80, 15];
    std::fs::write(file.path(), bytes).unwrap();
    let client = client();
    let payload = [
        Body::Json("{\"enabled\":true}".into()),
        Body::Form(vec![row("item", "a b"), row("item", "é")]),
        Body::Multipart(vec![
            MultipartField {
                enabled: true,
                name: "label".into(),
                value: PartValue::Text("fixture".into()),
            },
            MultipartField {
                enabled: true,
                name: "attachment".into(),
                value: PartValue::File(file.path().into()),
            },
        ]),
        Body::Binary(file.path().into()),
    ];
    for body in payload {
        let response = execute(
            &client,
            Request {
                verb: Verb::Post,
                url: server.uri(),
                body,
                ..Request::default()
            },
            Options::default(),
        )
        .await
        .unwrap();
        assert_eq!(response.status, 201);
    }
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests[0].body, b"{\"enabled\":true}");
    assert_eq!(requests[0].headers["content-type"], "application/json");
    assert_eq!(requests[1].body, b"item=a+b&item=%C3%A9");
    assert_eq!(
        requests[1].headers["content-type"],
        "application/x-www-form-urlencoded"
    );
    assert!(
        requests[2].headers["content-type"]
            .to_str()
            .unwrap()
            .starts_with("multipart/form-data; boundary=")
    );
    assert!(
        requests[2]
            .body
            .windows(bytes.len())
            .any(|item| item == bytes)
    );
    assert_eq!(requests[3].body, bytes);
    assert_eq!(
        requests[3].headers["content-type"],
        "application/octet-stream"
    );
}

#[tokio::test]
async fn streams_full_download_beyond_capture_and_cleans_up_over_limit() {
    let server = MockServer::start().await;
    let payload = vec![0xfc; 16_384];
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.clone()))
        .expect(2)
        .mount(&server)
        .await;
    let client = client();
    let dir = tempfile::tempdir().unwrap();
    let request = Request {
        verb: Verb::Post,
        url: server.uri(),
        ..Request::default()
    };
    let options = Options {
        retained_bytes: 1024,
        ..Options::default()
    };
    let destination = dir.path().join("complete.bin");
    let (_sender, receiver) = oneshot::channel();
    let response = client
        .execute_with_download(
            request.clone(),
            options,
            receiver,
            Some(DownloadTarget {
                path: destination.clone(),
                max_bytes: 65_536,
            }),
        )
        .await
        .unwrap();
    assert_eq!(response.downloaded, Some(destination.clone()));
    assert!(response.truncated());
    assert_eq!(std::fs::read(destination).unwrap(), payload);

    let (_sender, receiver) = oneshot::channel();
    let response = client
        .execute_with_download(
            request,
            options,
            receiver,
            Some(DownloadTarget {
                path: dir.path().join("partial.bin"),
                max_bytes: 1024,
            }),
        )
        .await
        .unwrap();
    assert!(response.downloaded.is_none());
    assert_eq!(response.interruption, Some(Error::DownloadLimit));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn decodes_gzip_from_chunked_response_without_content_length() {
    let (address, worker) = one_response(
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Encoding: gzip\r\n\r\n\
          23\r\n\x1f\x8b\x08\x00\x00\x00\x00\x00\x02\x03\x4b\xce\x28\xcd\xcb\x4e\x4d\x51\x48\xcb\xac\x28\x29\x2d\x4a\x05\x00\xc5\x3e\xe7\x79\x0f\x00\x00\x00\r\n0\r\n\r\n",
    );
    let response = execute(
        &client(),
        Request {
            url: format!("http://{address}"),
            ..Request::default()
        },
        Options::default(),
    )
    .await
    .unwrap();
    worker.join().unwrap();
    assert_eq!(response.body, b"chunked fixture");
    assert_eq!(response.received_bytes, 15);
    assert!(response.interruption.is_none());
}

#[tokio::test]
async fn cancels_a_download_without_leaving_a_partial_file() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(2)))
        .mount(&server)
        .await;
    let client = client();
    let dir = tempfile::tempdir().unwrap();
    let (send, receive) = oneshot::channel();
    let cancel = async {
        tokio::time::sleep(Duration::from_millis(40)).await;
        send.send(()).unwrap();
    };
    let request = client.execute_with_download(
        Request {
            url: server.uri(),
            ..Request::default()
        },
        Options::default(),
        receive,
        Some(DownloadTarget {
            path: dir.path().join("partial.bin"),
            max_bytes: 1024,
        }),
    );
    let (result, ()) = tokio::join!(request, cancel);
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
