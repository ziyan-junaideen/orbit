// SPDX-License-Identifier: MPL-2.0
//! Seekable media streaming for the webview. A random session URL grants read
//! access only to the selected open file, including videos larger than RAM.
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use anyhow::{Context, Result};
use serde::Serialize;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
use uuid::Uuid;

use super::{VideoDetails, probe};
use crate::stitching::VideoGeometry;

#[derive(Clone, Default)]
pub(crate) struct VideoState(Arc<Mutex<Option<MediaServer>>>);

struct Media {
    file: Mutex<File>,
    length: u64,
    open: AtomicBool,
}

type Sessions = Arc<Mutex<HashMap<String, Arc<Media>>>>;

struct MediaServer {
    address: String,
    sessions: Sessions,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VideoPreview {
    token: String,
    url: String,
    details: VideoDetails,
    geometry: Option<VideoGeometry>,
    projection_error: Option<String>,
}

impl VideoState {
    pub(crate) fn open(&self, path: &Path) -> Result<VideoPreview> {
        let details = probe(path)?;
        let (geometry, projection_error) = match VideoGeometry::read(path, details.dimensions) {
            Ok(geometry) => (Some(geometry), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        let file = File::open(path).context("Could not open video for playback")?;
        let mut guard = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("Video server is unavailable"))?;
        if guard.is_none() {
            *guard = Some(MediaServer::start()?);
        }
        let server = guard.as_ref().context("Video server is unavailable")?;
        let token = server.register(file)?;
        Ok(VideoPreview {
            url: format!("http://{}/{token}/video.mp4", server.address),
            token,
            details,
            geometry,
            projection_error,
        })
    }

    pub(crate) fn close(&self, token: &str) {
        if let Ok(guard) = self.0.lock()
            && let Some(server) = guard.as_ref()
            && let Ok(mut sessions) = server.sessions.lock()
            && let Some(media) = sessions.remove(token)
        {
            media.open.store(false, Ordering::Relaxed);
        }
    }
}

impl MediaServer {
    fn start() -> Result<Self> {
        let server = Arc::new(
            Server::http("127.0.0.1:0")
                .map_err(|error| anyhow::anyhow!("Could not start local video server: {error}"))?,
        );
        let address = server.server_addr().to_string();
        let sessions = Sessions::default();
        // A small worker pool permits concurrent range reads during seeking.
        for _ in 0..4 {
            let server = server.clone();
            let sessions = sessions.clone();
            thread::spawn(move || {
                while let Ok(request) = server.recv() {
                    respond(request, &sessions);
                }
            });
        }
        Ok(Self { address, sessions })
    }

    fn register(&self, mut file: File) -> Result<String> {
        let token = Uuid::new_v4().to_string();
        let length = super::mp4::media_length(&mut file)?;
        let media = Arc::new(Media {
            file: Mutex::new(file),
            length,
            open: AtomicBool::new(true),
        });
        self.sessions
            .lock()
            .map_err(|_| anyhow::anyhow!("Video sessions are unavailable"))?
            .insert(token.clone(), media);
        Ok(token)
    }
}

fn header(name: &str, value: impl AsRef<str>) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_ref().as_bytes()).expect("valid HTTP header")
}

fn common_headers() -> Vec<Header> {
    vec![
        header("Access-Control-Allow-Origin", "*"),
        header("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS"),
        header("Access-Control-Allow-Headers", "Range"),
        header(
            "Access-Control-Expose-Headers",
            "Content-Range, Accept-Ranges, Content-Length",
        ),
        header("Cache-Control", "no-store"),
    ]
}

fn empty_response(request: Request, status: u16, extra: Option<Header>) {
    let mut response = Response::empty(StatusCode(status));
    for value in common_headers().into_iter().chain(extra) {
        response.add_header(value);
    }
    let _ = request.respond(response);
}

/// Parse a single HTTP byte range, returning inclusive endpoints.
fn byte_range(value: &str, length: u64) -> Option<(u64, u64)> {
    if length == 0 {
        return None;
    }
    let (start, end) = value.strip_prefix("bytes=")?.split_once('-')?;
    if start.is_empty() {
        let suffix = end.parse::<u64>().ok()?.min(length);
        return (suffix > 0).then_some((length - suffix, length - 1));
    }
    let start = start.parse::<u64>().ok()?;
    let end = if end.is_empty() {
        length - 1
    } else {
        end.parse::<u64>().ok()?.min(length - 1)
    };
    (start <= end && start < length).then_some((start, end))
}

fn respond(request: Request, sessions: &Sessions) {
    if !matches!(
        request.method(),
        Method::Get | Method::Head | Method::Options
    ) {
        empty_response(request, 405, None);
        return;
    }
    let media = request
        .url()
        .strip_prefix('/')
        .and_then(|url| url.strip_suffix("/video.mp4"))
        .and_then(|token| sessions.lock().ok()?.get(token).cloned());
    let Some(media) = media.filter(|media| media.open.load(Ordering::Relaxed)) else {
        empty_response(request, 404, None);
        return;
    };
    if request.method() == &Method::Options {
        empty_response(request, 204, None);
        return;
    }
    let mut headers = common_headers();
    headers.extend([
        header("Content-Type", "video/mp4"),
        header("Accept-Ranges", "bytes"),
    ]);
    let range = request
        .headers()
        .iter()
        .find(|value| value.field.equiv("Range"))
        .map(|value| value.value.as_str());
    let (status, start, count) = if let Some(range) = range {
        let Some((start, end)) = byte_range(range, media.length) else {
            empty_response(
                request,
                416,
                Some(header("Content-Range", format!("bytes */{}", media.length))),
            );
            return;
        };
        headers.push(header(
            "Content-Range",
            format!("bytes {start}-{end}/{}", media.length),
        ));
        (206, start, end - start + 1)
    } else {
        (200, 0, media.length)
    };
    let Ok(size) = usize::try_from(count) else {
        empty_response(request, 500, None);
        return;
    };
    let response = Response::new(
        StatusCode(status),
        headers,
        MediaReader {
            media,
            position: start,
            remaining: count,
        },
        Some(size),
        None,
    )
    .with_chunked_threshold(usize::MAX);
    let _ = request.respond(response);
}

struct MediaReader {
    media: Arc<Media>,
    position: u64,
    remaining: u64,
}

impl Read for MediaReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if !self.media.open.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "Video preview closed",
            ));
        }
        let count = buffer.len().min(self.remaining as usize);
        if count == 0 {
            return Ok(0);
        }
        // All readers share one open file, so replacing/remounting its path
        // cannot silently redirect an active playback to different media.
        let mut file = self
            .media
            .file
            .lock()
            .map_err(|_| io::Error::other("Video file is unavailable"))?;
        file.seek(SeekFrom::Start(self.position))?;
        let read = file.read(&mut buffer[..count])?;
        self.position += read as u64;
        self.remaining -= read as u64;
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_content_length_for_seekable_large_ranges() {
        use std::io::Write;
        use std::net::TcpStream;

        let server = MediaServer::start().unwrap();
        let mut file = tempfile::tempfile().unwrap();
        let bytes: Vec<_> = (0..100_000)
            .map(|position| (position % 251) as u8)
            .collect();
        file.write_all(&bytes).unwrap();
        let token = server.register(file).unwrap();
        let mut stream = TcpStream::connect(&server.address).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        write!(stream, "GET /{token}/video.mp4 HTTP/1.1\r\nHost: {}\r\nRange: bytes=1000-89999\r\nConnection: close\r\n\r\n", server.address).unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        let separator = response
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")
            .unwrap();
        let headers = String::from_utf8_lossy(&response[..separator]).to_ascii_lowercase();
        assert!(headers.starts_with("http/1.1 206"));
        assert!(headers.contains("content-length: 89000"));
        assert!(headers.contains("content-range: bytes 1000-89999/100000"));
        assert_eq!(&response[separator + 4..], &bytes[1000..90000]);
    }

    #[test]
    fn parses_ranges_for_large_video_files() {
        let length = 8_000_000_000;
        assert_eq!(byte_range("bytes=500-999", length), Some((500, 999)));
        assert_eq!(
            byte_range("bytes=7999999990-", length),
            Some((7999999990, length - 1))
        );
        assert_eq!(
            byte_range("bytes=-10", length),
            Some((length - 10, length - 1))
        );
        assert_eq!(
            byte_range("bytes=0-9999999999", length),
            Some((0, length - 1))
        );
        for invalid in [
            "bytes=1-0",
            "bytes=8000000000-",
            "bytes=-0",
            "bytes=0-1,4-5",
        ] {
            assert_eq!(byte_range(invalid, length), None);
        }
        assert_eq!(byte_range("bytes=0-", 0), None);
    }
}
