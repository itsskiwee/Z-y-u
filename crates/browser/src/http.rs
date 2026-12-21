extern crate alloc;
use crate::{crypto::{self, Provider}, net::Network, page::Page};
use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use embedded_tls::blocking::{Aes128GcmSha256, TlsConfig, TlsConnection, TlsContext, TlsError};

const LIMIT: usize = 128 * 1024;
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
fn chunks(bytes: &[u8], decode: bool) -> Result<Option<Vec<u8>>> {
    let mut pos = 0;
    let mut out = Vec::new();
    loop {
        let Some(end) = bytes[pos..].windows(2).position(|s| s == b"\r\n") else {
            return Ok(None);
        };
        let size = &bytes[pos..pos + end];
        let size = size.split(|&b| b == b';').next().unwrap_or(&[]);
        let size = core::str::from_utf8(size)
            .ok()
            .and_then(|s| usize::from_str_radix(s.trim(), 16).ok())
            .ok_or(&b"Invalid chunked response"[..])?;
        if size > LIMIT {
            return Err(b"Page exceeds size limit");
        }
        pos += end + 2;
        if size == 0 {
            if bytes.get(pos..pos + 2) == Some(b"\r\n")
                || bytes[pos..].windows(4).any(|w| w == b"\r\n\r\n")
            {
                return Ok(Some(out));
            }
            return Ok(None);
        }
        let Some(end) = pos.checked_add(size) else {
            return Err(b"Invalid chunk size");
        };
        if end + 2 > bytes.len() {
            return Ok(None);
        }
        if &bytes[end..end + 2] != b"\r\n" {
            return Err(b"Invalid chunked response");
        }
        if decode {
            out.extend_from_slice(&bytes[pos..end]);
        }
        pos = end + 2;
    }
}

enum Response {
    Redirect(String),
    Body(Vec<u8>, bool),
}
fn request(address: &str) -> Result<Response> {
    let url = parse(address)?;
    let mut network = Network::new()?;
    network.connect(url.host, url.port)?;
    let mut read_buf = vec![0; 16640];
    let mut write_buf = vec![0; 4096];
    let mut tls =
        TlsConnection::<_, Aes128GcmSha256>::new(network.stream(), &mut read_buf, &mut write_buf);
    let config = TlsConfig::new()
        .with_server_name(url.host)
        .enable_rsa_signatures();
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
    let mut response = Vec::new();
    let mut header = None;
    let mut length = None;
    let mut chunked = false;
    let mut html = true;
    let mut scratch = [0; 2048];
    loop {
        let n = match tls.read(&mut scratch) {
            Ok(n) => n,
            Err(TlsError::ConnectionClosed) if header.is_some() && length.is_none() && !chunked => {
                break;
            }
            Err(_) => return Err(b"TLS response interrupted"),
        };
        if n == 0 {
            if header.is_some() && length.is_none() && !chunked {
                break;
            }
            return Err(b"Incomplete HTTP response");
        }
        if response.len() + n > LIMIT {
            return Err(b"Page exceeds 128 KiB");
        }
        response.extend_from_slice(&scratch[..n]);
        if header.is_none() {
            if let Some(end) = header_end(&response) {
                let headers = core::str::from_utf8(&response[..end])
                    .map_err(|_| &b"Invalid HTTP headers"[..])?;
                let mut lines = headers.split("\r\n");
                let status = lines
                    .next()
                    .and_then(|s| s.split_whitespace().nth(1))
                    .and_then(|s| s.parse::<u16>().ok())
                    .ok_or(&b"Invalid HTTP status"[..])?;
                let mut location = None;
                for line in lines {
                    if let Some((name, value)) = line.split_once(':') {
                        let value = value.trim();
                        if name.eq_ignore_ascii_case("location") {
                            location = Some(value);
                        }
                        if name.eq_ignore_ascii_case("content-length") {
                            length = Some(
                                value
                                    .parse::<usize>()
                                    .map_err(|_| &b"Invalid content length"[..])?,
                            );
                        }
                        if name.eq_ignore_ascii_case("transfer-encoding") {
                            chunked = value.eq_ignore_ascii_case("chunked");
                        }
                        if name.eq_ignore_ascii_case("content-encoding")
                            && !value.eq_ignore_ascii_case("identity")
                        {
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
                    return Ok(Response::Redirect(redirect(
                        address,
                        location.ok_or(&b"Redirect has no location"[..])?,
                    )?));
                }
                if !(200..300).contains(&status) {
                    return Err(b"Server returned an HTTP error");
                }
                if length.is_some_and(|n| n > LIMIT - end) {
                    return Err(b"Page exceeds 128 KiB");
                }
                header = Some(end);
            } else if response.len() > 16384 {
                return Err(b"HTTP headers too large");
            }
        }
        if let Some(end) = header {
            let body = &response[end..];
            if chunked {
                if chunks(body, false)?.is_some() {
                    return Ok(Response::Body(chunks(body, true)?.unwrap(), html));
                }
            } else if let Some(length) = length {
                if body.len() >= length {
                    return Ok(Response::Body(body[..length].to_vec(), html));
                }
            }
        }
    }
    Ok(Response::Body(response[header.unwrap()..].to_vec(), html))
}

pub fn load(address: &str) -> Result<(String, Page)> {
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
            Response::Body(body, html) => return Ok((url, Page::plain(&body, html))),
        }
    }
    Err(b"Too many redirects")
}

pub fn follow(base: &str, href: &str) -> Result<String> {
    redirect(base, href)
}
