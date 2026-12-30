//! Reads the request, also a compressed one, without letting it fill the memory.

use std::io::Read;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap};
use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::timeout;

use super::reply::RequestError;
use crate::handlers::injection::MAX_BODY_BYTES;

const EMPTY: &str = "no data in POST or PUT payload, or maximum payload size exceeded";

/// For the content of all requests together, in KiB.
static ROOM: Semaphore = Semaphore::const_new(256 * 1024);
const WAIT_FOR_ROOM: Duration = Duration::from_secs(10);
/// A client that takes longer to send its request is not waited for.
const RECEIVE: Duration = Duration::from_secs(30);

/// Memory that is set aside for a request.
pub type Room = SemaphorePermit<'static>;

fn kib(bytes: usize) -> u32 {
    u32::try_from(bytes / 1024 + 1).unwrap_or(u32::MAX)
}

async fn reserve(room: &'static Semaphore, bytes: usize) -> Result<Room, RequestError> {
    match timeout(WAIT_FOR_ROOM, room.acquire_many(kib(bytes))).await {
        Ok(Ok(permit)) => Ok(permit),
        _ => Err(RequestError::internal(
            "internal error: too many requests at the moment",
        )),
    }
}

pub async fn read(headers: &HeaderMap, body: Body) -> Result<(Bytes, Room), RequestError> {
    read_into(&ROOM, headers, body).await
}

async fn read_into(
    room: &'static Semaphore,
    headers: &HeaderMap,
    body: Body,
) -> Result<(Bytes, Room), RequestError> {
    let announced = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    let size = announced.unwrap_or(MAX_BODY_BYTES);
    if size > MAX_BODY_BYTES {
        return Err(RequestError::new(EMPTY));
    }
    let reserved = reserve(room, size).await?;
    let bytes = timeout(RECEIVE, axum::body::to_bytes(body, size))
        .await
        .map_err(|_| RequestError::new("the request did not arrive in time"))?
        .map_err(|_| RequestError::new(EMPTY))?;
    if bytes.is_empty() {
        return Err(RequestError::new(EMPTY));
    }
    let encoding = headers
        .get(header::CONTENT_ENCODING)
        .map(|v| v.to_str().unwrap_or("?").trim().to_ascii_lowercase());
    let (broken, method): (_, Unpack) = match encoding.as_deref() {
        None | Some("" | "identity") => return Ok((bytes, reserved)),
        Some("gzip" | "x-gzip") => ("unable to un-gzip data", gunzip),
        Some("deflate") => ("unable to inflate data", inflate),
        Some(_) => return Err(RequestError::new("unsupported content-encoding")),
    };
    let mut reserved = reserve(room, MAX_BODY_BYTES).await?;
    let bytes = unpack(bytes, broken, method).await?;
    let unused = kib(MAX_BODY_BYTES).saturating_sub(kib(bytes.len()));
    drop(reserved.split(usize::try_from(unused).unwrap_or(0)));
    Ok((bytes, reserved))
}

type Unpack = fn(&[u8]) -> std::io::Result<Vec<u8>>;

async fn unpack(bytes: Bytes, broken: &str, unpack: Unpack) -> Result<Bytes, RequestError> {
    let done = tokio::task::spawn_blocking(move || unpack(&bytes))
        .await
        .map_err(|_| RequestError::internal("internal error"))?
        .map_err(|_| RequestError::new(broken))?;
    if done.is_empty() || done.len() > MAX_BODY_BYTES {
        return Err(RequestError::new(EMPTY));
    }
    Ok(done.into())
}

/// Stops one byte after the limit.
fn limited(reader: impl Read) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let limit = u64::try_from(MAX_BODY_BYTES).unwrap_or(u64::MAX);
    reader.take(limit + 1).read_to_end(&mut out)?;
    Ok(out)
}

fn gunzip(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    limited(GzDecoder::new(bytes))
}

/// Clients disagree on whether `deflate` has the zlib header, so try both.
fn inflate(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    limited(ZlibDecoder::new(bytes)).or_else(|_| limited(DeflateDecoder::new(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};
    use flate2::Compression;
    use std::io::Write;

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut e = GzEncoder::new(Vec::new(), Compression::fast());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    async fn read_as(encoding: &str, bytes: Vec<u8>) -> Result<Bytes, String> {
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_ENCODING, encoding.parse().unwrap());
        let done = read(&headers, Body::from(bytes)).await;
        done.map(|(bytes, _)| bytes).map_err(|e| e.text)
    }

    #[tokio::test]
    async fn every_encoding_is_read() {
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::fast());
        zlib.write_all(b"{}").unwrap();
        let mut raw = DeflateEncoder::new(Vec::new(), Compression::fast());
        raw.write_all(b"{}").unwrap();
        for (encoding, bytes) in [
            ("identity", b"{}".to_vec()),
            ("gzip", gzip(b"{}")),
            ("GZIP", gzip(b"{}")),
            ("deflate", zlib.finish().unwrap()),
            ("deflate", raw.finish().unwrap()),
        ] {
            assert_eq!(read_as(encoding, bytes).await.unwrap(), "{}", "{encoding}");
        }
        for (encoding, text) in [
            ("gzip", "unable to un-gzip data"),
            ("deflate", "unable to inflate data"),
            ("br", "unsupported content-encoding"),
        ] {
            assert_eq!(
                read_as(encoding, b"{\"a\":1}".to_vec()).await.unwrap_err(),
                text
            );
        }
    }

    #[tokio::test]
    async fn a_small_body_cannot_become_too_large() {
        let bomb = gzip(&vec![b' '; MAX_BODY_BYTES * 2]);
        assert!(bomb.len() < 1 << 20);
        assert_eq!(read_as("gzip", bomb).await.unwrap_err(), EMPTY);
        let plain = vec![b' '; MAX_BODY_BYTES + 1];
        assert_eq!(read_as("identity", plain).await.unwrap_err(), EMPTY);
        assert_eq!(read_as("identity", vec![]).await.unwrap_err(), EMPTY);
    }

    #[tokio::test(start_paused = true)]
    async fn all_requests_together_have_a_limit() {
        static SMALL: Semaphore = Semaphore::const_new(30 * 1024);
        let ask = |encoding: &'static str, body: Vec<u8>| async move {
            let mut headers = HeaderMap::new();
            headers.insert(header::CONTENT_LENGTH, body.len().into());
            headers.insert(header::CONTENT_ENCODING, encoding.parse().unwrap());
            let done = read_into(&SMALL, &headers, Body::from(body)).await;
            done.map_err(|e| e.text)
        };
        let large = vec![b' '; 20 << 20];
        let (_, first) = ask("identity", large.clone()).await.unwrap();
        let refused = ask("identity", large.clone()).await.unwrap_err();
        assert!(refused.contains("too many requests"), "{refused}");
        drop(ask("identity", b"{}".to_vec()).await.unwrap());
        drop(first);
        // After unpacking, only the real size counts.
        let (_, _small) = ask("gzip", gzip(b"{}")).await.unwrap();
        drop(ask("identity", large).await.unwrap());

        let never = Body::from_stream(futures::stream::pending::<Result<Bytes, std::io::Error>>());
        let late = read(&HeaderMap::new(), never).await.unwrap_err();
        assert!(late.text.contains("in time"), "{}", late.text);
    }
}
