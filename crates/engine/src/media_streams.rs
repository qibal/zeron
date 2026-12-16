//! Serves only media files already opened by the host file policy.
use std::{
    collections::HashMap,
    convert::Infallible,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, StreamBody, combinators::UnsyncBoxBody};
use hyper::{Method, Request, Response, StatusCode, body::Frame, header, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::{
    net::TcpListener,
    sync::{OnceCell, Semaphore},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const MAX_PLAYERS: usize = 64;
const BUFFER_BYTES: usize = 128 * 1024;
const STALE_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

type Body = UnsyncBoxBody<Bytes, io::Error>;
type Entries = Arc<Mutex<HashMap<Uuid, Arc<Media>>>>;

struct Media {
    file: Mutex<File>,
    length: u64,
    mime: &'static str,
    opened: Instant,
    stop: CancellationToken,
}

#[derive(Default)]
pub(crate) struct MediaStreams {
    entries: Entries,
    port: OnceCell<u16>,
    stop: CancellationToken,
}

impl Drop for MediaStreams {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Ok(entries) = self.entries.lock() {
            for entry in entries.values() {
                entry.stop.cancel();
            }
        }
    }
}

impl MediaStreams {
    pub(crate) async fn open(
        &self,
        file: File,
        length: u64,
        mime: &'static str,
    ) -> io::Result<(Uuid, String)> {
        let port = *self
            .port
            .get_or_try_init(|| async {
                let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
                let port = listener.local_addr()?.port();
                tokio::spawn(serve(
                    listener,
                    port,
                    self.entries.clone(),
                    self.stop.clone(),
                ));
                Ok::<_, io::Error>(port)
            })
            .await?;
        let token = Uuid::new_v4();
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| io::Error::other("media lock poisoned"))?;
        entries.retain(|_, media| {
            let active = media.opened.elapsed() < STALE_AFTER;
            if !active {
                media.stop.cancel();
            }
            active
        });
        if entries.len() >= MAX_PLAYERS {
            return Err(io::Error::other(
                "Close a media tab before opening more players.",
            ));
        }
        entries.insert(
            token,
            Arc::new(Media {
                file: Mutex::new(file),
                length,
                mime,
                opened: Instant::now(),
                stop: self.stop.child_token(),
            }),
        );
        Ok((token, format!("http://127.0.0.1:{port}/{token}")))
    }

    pub(crate) fn close(&self, token: Uuid) {
        if let Ok(mut entries) = self.entries.lock()
            && let Some(media) = entries.remove(&token)
        {
            media.stop.cancel();
        }
    }
}

async fn serve(listener: TcpListener, port: u16, entries: Entries, stop: CancellationToken) {
    let slots = Arc::new(Semaphore::new(32));
    let host = format!("127.0.0.1:{port}");
    loop {
        let result = tokio::select! {
            _ = stop.cancelled() => break,
            result = listener.accept() => result,
        };
        let Ok((socket, _)) = result else { break };
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            continue;
        };
        let entries = entries.clone();
        let host = host.clone();
        let stop = stop.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let service = service_fn(|request| {
                std::future::ready(Ok::<_, Infallible>(respond(request, &host, &entries)))
            });
            let mut connection = hyper::server::conn::http1::Builder::new();
            connection
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(5))
                .keep_alive(false);
            tokio::select! {
                _ = stop.cancelled() => {},
                _ = connection.serve_connection(TokioIo::new(socket), service) => {},
            }
        });
    }
}

fn empty() -> Body {
    fixed(Bytes::new())
}

fn fixed(bytes: Bytes) -> Body {
    Full::new(bytes)
        .map_err(|never| match never {})
        .boxed_unsync()
}

fn status(code: StatusCode) -> Response<Body> {
    Response::builder()
        .status(code)
        .body(empty())
        .expect("static response")
}

fn respond<B>(request: Request<B>, host: &str, entries: &Entries) -> Response<Body> {
    if request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        != Some(host)
        || request.uri().query().is_some()
    {
        return status(StatusCode::NOT_FOUND);
    }
    let head = request.method() == Method::HEAD;
    if !head && request.method() != Method::GET {
        return status(StatusCode::METHOD_NOT_ALLOWED);
    }
    let path = request.uri().path().trim_start_matches('/');
    let (token, content) = match path.strip_suffix("/content") {
        Some(id) => (id, true),
        None => (path, false),
    };
    let Some(media) = Uuid::parse_str(token)
        .ok()
        .and_then(|id| entries.lock().ok()?.get(&id).cloned())
    else {
        return status(StatusCode::NOT_FOUND);
    };
    if !content {
        return player_page(media.mime, token, head);
    }

    let range = request.headers().get(header::RANGE);
    let (offset, length) = if let Some(range) = range {
        let Some((from, size)) = range
            .to_str()
            .ok()
            .and_then(|value| byte_range(value, media.length))
        else {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{}", media.length))
                .body(empty())
                .expect("valid range response");
        };
        (from, size)
    } else {
        (0, media.length)
    };

    let mut reply = Response::builder()
        .status(if range.is_some() {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(header::CONTENT_TYPE, media.mime)
        .header(header::CONTENT_LENGTH, length)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .header("Cross-Origin-Resource-Policy", "same-origin")
        .header("Content-Security-Policy", "default-src 'none'; sandbox");
    if range.is_some() {
        reply = reply.header(
            header::CONTENT_RANGE,
            format!("bytes {offset}-{}/{}", offset + length - 1, media.length),
        );
    }

    let body = if head {
        empty()
    } else {
        file_body(media, offset, length)
    };
    reply.body(body).expect("valid media response")
}

fn player_page(mime: &str, token: &str, head: bool) -> Response<Body> {
    // Both the media type and the URL come from the registry, never from a file name.
    let element = if mime.starts_with("audio/") {
        format!(r#"<audio controls preload="metadata" src="/{token}/content"></audio>"#)
    } else if mime.starts_with("video/") {
        format!(r#"<video controls playsinline preload="metadata" src="/{token}/content"></video>"#)
    } else {
        format!(r#"<img alt="Image" src="/{token}/content">"#)
    };
    let page = format!(
        r#"<!doctype html><meta charset="utf-8"><title>Media player</title>
<style>html,body{{margin:0;height:100%;background:#202024;color:#ddd;font:14px system-ui}}
main{{height:100%;display:grid;place-items:center}}
audio{{width:min(92%,640px)}} video,img{{max-width:100%;max-height:100vh;object-fit:contain}}</style>
<main>{element}<span hidden id="failed">This file could not be played or displayed. Try opening it in your default app.</span></main>
<script>const player=document.querySelector("audio,video,img");const failed=document.getElementById("failed");
function showError(){{player.hidden=true;failed.hidden=false;}}
player.addEventListener("error", showError);
if(player.error || (player instanceof HTMLImageElement && player.complete && !player.naturalWidth)) showError();</script>"#
    );
    Response::builder()
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CONTENT_LENGTH, page.len())
        .header(header::CACHE_CONTROL, "no-store")
        .header("Referrer-Policy", "no-referrer")
        .header("Content-Security-Policy", "default-src 'none'; media-src 'self'; img-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; frame-ancestors 'none'")
        .body(if head { empty() } else { fixed(Bytes::from(page)) }).expect("valid player page")
}

fn byte_range(header: &str, length: u64) -> Option<(u64, u64)> {
    if length == 0 {
        return None;
    }
    let (first, last) = header.strip_prefix("bytes=")?.split_once('-')?;
    if first.is_empty() {
        let size = last.parse::<u64>().ok()?.min(length);
        return (size > 0).then_some((length - size, size));
    }
    let from: u64 = first.parse().ok()?;
    let to = if last.is_empty() {
        length - 1
    } else {
        last.parse::<u64>().ok()?.min(length - 1)
    };
    if from > to {
        return None;
    }
    Some((from, to - from + 1))
}

fn file_body(media: Arc<Media>, offset: u64, length: u64) -> Body {
    let chunks = futures::stream::try_unfold(
        (media, offset, length),
        |(media, offset, remaining)| async move {
            if remaining == 0 {
                return Ok(None);
            }
            let size = remaining.min(BUFFER_BYTES as u64) as usize;
            let source = media.clone();
            let read = tokio::task::spawn_blocking(move || {
                let mut file = source
                    .file
                    .lock()
                    .map_err(|_| io::Error::other("media lock poisoned"))?;
                file.seek(SeekFrom::Start(offset))?;
                let mut bytes = vec![0; size];
                file.read_exact(&mut bytes)?;
                Ok::<_, io::Error>(Bytes::from(bytes))
            });
            let data = tokio::select! {
                _ = media.stop.cancelled() => return Err(io::Error::new(io::ErrorKind::Interrupted, "player closed")),
                result = read => result.map_err(io::Error::other)??,
            };
            Ok(Some((
                Frame::data(data),
                (media, offset + size as u64, remaining - size as u64),
            )))
        },
    );
    StreamBody::new(chunks).boxed_unsync()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn accepts_seek_ranges_and_refuses_invalid_ones() {
        assert_eq!(byte_range("bytes=2-4", 10), Some((2, 3)));
        assert_eq!(byte_range("bytes=8-", 10), Some((8, 2)));
        assert_eq!(byte_range("bytes=-4", 10), Some((6, 4)));
        assert_eq!(byte_range("bytes=8-99", 10), Some((8, 2)));
        for bad in ["bytes=9-8", "bytes=10-", "bytes=-0", "bytes=1-2,4-5"] {
            assert_eq!(byte_range(bad, 10), None, "{bad}");
        }
    }

    #[tokio::test]
    async fn streams_beyond_the_old_limit_and_revokes_the_url() {
        let mut file = tempfile::tempfile().unwrap();
        let size = 12 * 1024 * 1024;
        file.set_len(size).unwrap();
        file.seek(SeekFrom::End(-3)).unwrap();
        file.write_all(b"end").unwrap();
        let streams = MediaStreams::default();
        let (token, url) = streams.open(file, size, "audio/mpeg").await.unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let page = client.get(&url).send().await.unwrap().text().await.unwrap();
        assert!(page.contains("<audio controls"));
        let content = format!("{url}/content");
        let whole = client.head(&content).send().await.unwrap();
        assert_eq!(whole.headers()[header::CONTENT_LENGTH], size.to_string());
        let tail = client
            .get(&content)
            .header(header::RANGE, "bytes=-3")
            .send()
            .await
            .unwrap();
        assert_eq!(tail.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(&tail.bytes().await.unwrap()[..], b"end");
        let entire = client
            .get(&content)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(entire.len() as u64, size);
        assert!(entire.ends_with(b"end"));
        let bad = client
            .get(&content)
            .header(header::RANGE, "bytes=999999999-")
            .send()
            .await
            .unwrap();
        assert_eq!(bad.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        streams.close(token);
        assert_eq!(
            client.get(&url).send().await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
    }
}
