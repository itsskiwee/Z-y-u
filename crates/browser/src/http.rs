extern crate alloc;
use crate::{crypto::{self, Provider}, net::Network, page::Page};
use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use embedded_tls::blocking::{Aes128GcmSha256, TlsConfig, TlsConnection, TlsContext, TlsError};

type Result<T> = core::result::Result<T, &'static [u8]>;

struct Url<'a> {
    authority: &'a str,
    host: &'a str,
    port: u16,
    path: &'a str,
}
fn parse(input: &str) -> Result<Url<'_>> {
    let s = input
        .strip_prefix("https://")
        .ok_or(&b"Only HTTPS addresses are supported"[..])?;
    if s.len() > 512 || !s.bytes().all(|b| (33..=126).contains(&b)) {
        return Err(b"Invalid address");
    }
    let s = s.split('#').next().unwrap_or("");
    let end = s.find(['/', '?']).unwrap_or(s.len());
    let authority = &s[..end];
    let (host, port) = if let Some((h, p)) = authority.rsplit_once(':') {
        (
            h,
            p.parse::<u16>()
                .ok()
                .filter(|&p| p != 0)
                .ok_or(&b"Invalid port"[..])?,
        )
    } else {
        (authority, 443)
    };
    if host.is_empty()
        || host.len() > 253
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err(b"Invalid host name");
    }
    let path = if end == s.len() { "/" } else { &s[end..] };
    Ok(Url {
        authority,
        host,
        port,
        path,
    })
}

fn redirect(base: &str, location: &str) -> Result<String> {
    if location.starts_with("https://") {
        return Ok(location.to_string());
    }
    if location.is_empty() {
        return Err(b"Unsafe or invalid redirect");
    }
    if let Some(rest) = location.strip_prefix("//") {
        return Ok(format!("https://{rest}"));
    }
    if location
        .split(['/', '?', '#'])
        .next()
        .is_some_and(|s| s.contains(':'))
    {
        return Err(b"Unsafe or invalid redirect");
    }
    let url = parse(base)?;
    if location.starts_with('#') {
        return Ok(base.split('#').next().unwrap_or(base).to_string());
    }
    if location.starts_with('?') {
        let path = url.path.split('?').next().unwrap_or("/");
        return Ok(format!("https://{}{}{}", url.authority, path, location));
    }
    if location.starts_with('/') {
        return Ok(format!("https://{}{}", url.authority, location));
    }
    let path = url.path.split('?').next().unwrap_or("/");
    let end = path.rfind('/').map_or(0, |i| i + 1);
    Ok(format!(
        "https://{}{}{}",
        url.authority,
        &path[..end],
        location
    ))
}

fn header_end(bytes: &[u8]) -> Option<usize> {
    bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
}
enum Response {
    Redirect(String),
    Body(Vec<u8>, bool, bool),
}
fn request(address: &str) -> Result<Response> {
    let url = parse(address)?;
    let mut network = Network::new()?;
    network.connect(url.host, url.port)?;
    let mut read_buf = vec![0; 16640];
    let mut write_buf = vec![0; 4096];
    let mut tls =
        TlsConnection::<_, Aes128GcmSha256>::new(network.stream(), &mut read_buf, &mut write_buf);
    let config = TlsConfig::new().with_server_name(url.host);
    tls.open(TlsContext::new(&config, Provider::new(url.host)))
        .map_err(|e| match e {
            TlsError::InvalidCertificate => {
                crypto::certificate_error()
            }
            TlsError::InvalidSignature => &b"TLS signature verification failed"[..],
            TlsError::InvalidSignatureScheme => &b"Unsupported TLS signature"[..],
            _ => &b"TLS handshake failed"[..],
        })?;
    let path = if url.path.starts_with('?') {
        format!("/{}", url.path)
    } else {
        url.path.to_string()
    };
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Ziyou/0.1\r\nAccept: text/html,text/plain\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        path, url.authority
    );
    let mut sent = 0;
    while sent < req.len() {
        let n = tls
            .write(&req.as_bytes()[sent..])
            .map_err(|_| &b"TLS write failed"[..])?;
        if n == 0 {
            return Err(b"TLS write failed");
        }
        sent += n;
    }
    tls.flush().map_err(|_| &b"TLS write failed"[..])?;
    let mut headers = Vec::new();
    let mut scratch = [0; 2048];
    let end = loop {
        let n = tls.read(&mut scratch).map_err(|_| &b"TLS response interrupted"[..])?;
        if n == 0 { return Err(b"Incomplete HTTP response"); }
        headers.extend_from_slice(&scratch[..n]);
        if let Some(end) = header_end(&headers) {
            if end > 16384 { return Err(b"HTTP headers too large"); }
            break end;
        }
        if headers.len() > 16384 { return Err(b"HTTP headers too large"); }
    };
    let text = core::str::from_utf8(&headers[..end])
        .map_err(|_| &b"Invalid HTTP headers"[..])?;
    let mut lines = text.split("\r\n");
    let status = lines.next().and_then(|s| s.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok()).ok_or(&b"Invalid HTTP status"[..])?;
    let mut location = None;
    let mut length = None;
    let mut chunked = false;
    let mut html = true;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            if name.eq_ignore_ascii_case("location") { location = Some(value); }
            if name.eq_ignore_ascii_case("content-length") {
                let n = value.parse::<usize>().map_err(|_| &b"Invalid content length"[..])?;
                if length.is_some_and(|old| old != n) { return Err(b"Ambiguous HTTP response"); }
                length = Some(n);
            }
            if name.eq_ignore_ascii_case("transfer-encoding") {
                if !value.eq_ignore_ascii_case("chunked") { return Err(b"Unsupported transfer encoding"); }
                chunked = true;
            }
            if name.eq_ignore_ascii_case("content-encoding") && !value.eq_ignore_ascii_case("identity") {
                return Err(b"Unsupported content encoding");
            }
            if name.eq_ignore_ascii_case("content-type") {
                html = value.to_ascii_lowercase().starts_with("text/html");
                if !html && !value.to_ascii_lowercase().starts_with("text/plain") {
                    return Err(b"Only HTML and plain text are displayed");
                }
            }
        }
    }
    if (300..400).contains(&status) {
        return Ok(Response::Redirect(redirect(address,
            location.ok_or(&b"Redirect has no location"[..])?)?));
    }
    if !(200..300).contains(&status) { return Err(b"Server returned an HTTP error"); }
    let mut body = zi_browser::body::Body::new(html, length, chunked)?;
    let mut done = body.push(&headers[end..])?;
    drop(headers);
    while !done {
        let n = match tls.read(&mut scratch) {
            Ok(n) => n,
            Err(TlsError::ConnectionClosed) => 0,
            Err(_) => return Err(b"TLS response interrupted"),
        };
        if n == 0 { break; }
        done = body.push(&scratch[..n])?;
    }
    let (bytes, truncated) = body.finish()?;
    Ok(Response::Body(bytes, html, truncated))
}

pub fn load(address: &str) -> Result<(String, Page, bool)> {
    let address = address.trim();
    if address.is_empty() {
        return Err(b"Enter a website address");
    }
    let mut url = if address.starts_with("https://") {
        address.to_string()
    } else if address.contains("://") {
        return Err(b"Only HTTPS addresses are supported");
    } else {
        format!("https://{address}")
    };
    for _ in 0..6 {
        match request(&url)? {
            Response::Redirect(next) => url = next,
            Response::Body(body, html, truncated) => {
                let page = Page::plain(&body, html);
                let truncated = truncated || page.truncated;
                return Ok((url, page, truncated));
            }
        }
    }
    Err(b"Too many redirects")
}

pub fn follow(base: &str, href: &str) -> Result<String> {
    redirect(base, href)
}
