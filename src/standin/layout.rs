// Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
//
// This program is free software: you can redistribute it and/or modify it under
// the terms of the GNU General Public License as published by the Free Software
// Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License along with
// this program. If not, see <https://www.gnu.org/licenses/>.
//
//! A reference server for the static layout
//! ([`mtrack_core::project::layout`]): a folder `mtrack publish` (or any
//! publisher) wrote, served as a plain web server serves files. That is all
//! a host of the layout has to do, so this is the whole of one: a `GET` of
//! a path under the folder answers its bytes, and anything else is a 404
//! or a 405. Nothing is listed and nothing named with a leading dot is
//! served.
//!
//! It also does what a real host does on a bad day, for the rig's tests:
//! it cuts a connection part-way, asks for credentials, and redirects. It
//! keeps every path asked for.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;

#[derive(Default)]
struct Inner {
    root: PathBuf,
    asked: Vec<String>,
    /// The bytes of bodies to send before one is cut off, once.
    cut_after: Option<u64>,
    /// The credentials every request must carry, as its `Authorization`.
    authorization: Option<String>,
    /// A header every request must carry.
    header: Option<(String, String)>,
    /// Where every request is sent on to, its path after this.
    redirect_to: Option<String>,
}

/// A layout served at [`Self::url`] until it is dropped.
pub struct LayoutServer {
    /// Its address, ending in `/`.
    pub url: String,
    inner: Arc<Mutex<Inner>>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for LayoutServer {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// `user:password` as HTTP basic credentials are sent.
fn basic(user: &str, password: &str) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = format!("{user}:{password}").into_bytes();
    let mut out = String::from("Basic ");
    for group in bytes.chunks(3) {
        let n = group
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, byte)| n | u32::from(*byte) << (16 - 8 * i));
        for i in 0..4 {
            if i <= group.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The file `uri` names under `root`, if it names one a host would serve.
fn file_for(root: &Path, uri: &Uri) -> Option<(String, PathBuf)> {
    let path = crate::deliver::pull::percent_decode(uri.path().trim_start_matches('/'));
    let mut file = root.to_path_buf();
    for part in path.split('/') {
        if part.is_empty() || part.starts_with('.') || part.contains('\\') {
            return None;
        }
        file.push(part);
    }
    Some((path, file))
}

async fn serve(
    State(inner): State<Arc<Mutex<Inner>>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let mut inner = inner.lock();
    inner
        .asked
        .push(uri.path().trim_start_matches('/').to_string());
    if method != Method::GET {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let carried = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    if let Some(expected) = &inner.authorization
        && carried("authorization") != Some(expected.as_str())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if let Some((name, value)) = &inner.header
        && carried(name) != Some(value.as_str())
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(to) = &inner.redirect_to {
        return (
            StatusCode::TEMPORARY_REDIRECT,
            [(
                header::LOCATION,
                format!("{to}{}", uri.path().trim_start_matches('/')),
            )],
        )
            .into_response();
    }
    let Some((_, file)) = file_for(&inner.root, &uri) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let length = bytes.len();
    let Some(left) = inner.cut_after else {
        return bytes.into_response();
    };
    if left >= length as u64 {
        inner.cut_after = Some(left - length as u64);
        return bytes.into_response();
    }
    // Cut here: the length promised is the file's, and the connection ends
    // after `left` bytes of it, as a dropped one does.
    inner.cut_after = None;
    let sent = Bytes::copy_from_slice(&bytes[..left as usize]);
    let body = futures_util::stream::iter([
        Ok(sent),
        Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "cut",
        )),
    ]);
    (
        [(header::CONTENT_LENGTH, length.to_string())],
        Body::from_stream(body),
    )
        .into_response()
}

impl LayoutServer {
    /// Serves the layout in `root` on a free port of 127.0.0.1.
    pub async fn serve(root: &Path) -> std::io::Result<LayoutServer> {
        LayoutServer::serve_on(root, "127.0.0.1:0").await
    }

    /// Serves the layout in `root` at `address` (`host:port`).
    pub async fn serve_on(root: &Path, address: &str) -> std::io::Result<LayoutServer> {
        let listener = tokio::net::TcpListener::bind(address).await?;
        let url = format!("http://{}/", listener.local_addr()?);
        let inner = Arc::new(Mutex::new(Inner {
            root: root.to_path_buf(),
            ..Inner::default()
        }));
        let app = Router::new().fallback(serve).with_state(inner.clone());
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(LayoutServer { url, inner, server })
    }

    /// Every path asked for, from the root, in order.
    pub fn asked(&self) -> Vec<String> {
        self.inner.lock().asked.clone()
    }

    /// Cuts the connection once `bytes` more bytes of files have been
    /// sent, part-way through the file it is in; then serves whole again.
    pub fn cut_after(&self, bytes: u64) {
        self.inner.lock().cut_after = Some(bytes);
    }

    /// Answers 401 to a request without these basic credentials.
    pub fn require_basic(&self, user: &str, password: &str) {
        self.inner.lock().authorization = Some(basic(user, password));
    }

    /// Answers 403 to a request without this header.
    pub fn require_header(&self, name: &str, value: &str) {
        self.inner.lock().header = Some((name.to_ascii_lowercase(), value.to_string()));
    }

    /// Sends every request on to `to` (an address ending in `/`) with its
    /// path, or (None) serves it again.
    pub fn redirect_to(&self, to: Option<&str>) {
        self.inner.lock().redirect_to = to.map(str::to_string);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_credentials_are_encoded_as_the_http_client_sends_them() {
        // Made up each run, of every length modulo 3, so each padding is met.
        for length in 1..=6 {
            let user: String = (0..length).map(|_| rand::random_range('a'..='z')).collect();
            let password = format!("{}:é", rand::random::<u32>());
            let sent = reqwest::Client::new()
                .get("http://127.0.0.1/")
                .basic_auth(&user, Some(&password))
                .build()
                .unwrap();
            assert_eq!(
                sent.headers()["authorization"].to_str().unwrap(),
                basic(&user, &password)
            );
        }
    }
}
