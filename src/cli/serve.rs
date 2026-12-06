//! A local web page that draws the notes as a map and a time line.

use std::net::Ipv4Addr;

use anyhow::{Context, Result};
use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

use crate::memory::{Embedder, Memory, NoteStore};

const PAGE: &str = include_str!("visualise.html");
const REQUEST_LIMIT: usize = 16 * 1024;

/// Serves the page on the loopback address until the process stops.
pub async fn run(memory: Memory<impl Embedder, impl NoteStore>, port: u16) -> Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .context("open the local port")?;
    let port = listener.local_addr()?.port();
    println!("http://127.0.0.1:{port}");
    loop {
        let (stream, _) = listener.accept().await?;
        // One request at a time is enough for one local reader.
        if let Err(error) = handle(&memory, stream, port).await {
            eprintln!("request failed: {error:#}");
        }
    }
}

async fn handle(
    memory: &Memory<impl Embedder, impl NoteStore>,
    mut stream: TcpStream,
    port: u16,
) -> Result<()> {
    let Some(request) = read_head(&mut stream).await? else {
        return Ok(());
    };
    let mut lines = request.lines();
    let mut start = lines.next().unwrap_or_default().split(' ');
    let (method, target) = (start.next().unwrap_or(""), start.next().unwrap_or(""));
    // Refuse other host names. This blocks DNS rebinding from a web page.
    let host_ok = lines.any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("host")
                && [format!("127.0.0.1:{port}"), format!("localhost:{port}")]
                    .contains(&value.trim().to_owned())
        })
    });
    let (path, query) = target.split_once('?').unwrap_or((target, ""));

    let (status, kind, body) = if method != "GET" || !host_ok {
        (
            400,
            "application/json",
            json!({"error": "bad request"}).to_string(),
        )
    } else {
        match route(memory, path, query).await {
            Ok(Some((kind, body))) => (200, kind, body),
            Ok(None) => (
                404,
                "application/json",
                json!({"error": "not found"}).to_string(),
            ),
            Err(error) => (
                500,
                "application/json",
                json!({"error": format!("{error:#}")}).to_string(),
            ),
        }
    };
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Internal Server Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.shutdown().await?;
    Ok(())
}

async fn route(
    memory: &Memory<impl Embedder, impl NoteStore>,
    path: &str,
    query: &str,
) -> Result<Option<(&'static str, String)>> {
    Ok(match path {
        "/" => Some(("text/html", PAGE.to_owned())),
        "/api/map" => Some((
            "application/json",
            serde_json::to_string(&memory.map().await?)?,
        )),
        "/api/recall" => {
            let text = query
                .split('&')
                .find_map(|pair| pair.strip_prefix("q="))
                .map(decode)
                .unwrap_or_default();
            let embedding = memory.embed_query(&text)?;
            let matches = memory.nearest(&embedding).await?;
            let map = memory.map().await?;
            let position = map.projection.apply(&embedding.vector);
            let body = json!({ "map": map, "query": position, "matches": matches });
            Some(("application/json", body.to_string()))
        }
        _ => None,
    })
}

/// Reads up to the blank line that ends the request head.
async fn read_head(stream: &mut TcpStream) -> Result<Option<String>> {
    let mut data = Vec::new();
    let mut chunk = [0u8; 1024];
    while !data.windows(4).any(|window| window == b"\r\n\r\n") {
        let count = stream.read(&mut chunk).await?;
        if count == 0 || data.len() > REQUEST_LIMIT {
            return Ok(None);
        }
        data.extend_from_slice(&chunk[..count]);
    }
    Ok(Some(String::from_utf8_lossy(&data).into_owned()))
}

/// Decodes a URL query value.
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => out.push(b' '),
            b'%' if value.is_char_boundary(index + 1)
                && value.get(index + 1..index + 3).is_some() =>
            {
                match u8::from_str_radix(&value[index + 1..index + 3], 16) {
                    Ok(byte) => {
                        out.push(byte);
                        index += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn decode_reads_percent_codes_and_plus() {
        assert_eq!(decode("quiet+coffee%20shop"), "quiet coffee shop");
        assert_eq!(decode("caf%C3%A9"), "café");
    }

    #[test]
    fn decode_keeps_broken_codes() {
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("a%zzb"), "a%zzb");
        assert_eq!(decode("%é"), "%é");
    }
}
