//! Las funciones de `urllib.parse` (Python 3.13) que usa Base.

const SCHEME_CHARS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+-.";
const USES_RELATIVE: &[&str] = &[
    "", "ftp", "http", "gopher", "nntp", "imap", "wais", "file", "https", "shttp", "mms",
    "prospero", "rtsp", "rtsps", "rtspu", "sftp", "svn", "svn+ssh", "ws", "wss",
];
const USES_NETLOC: &[&str] = &[
    "",
    "ftp",
    "http",
    "gopher",
    "nntp",
    "telnet",
    "imap",
    "wais",
    "file",
    "mms",
    "https",
    "shttp",
    "snews",
    "prospero",
    "rtsp",
    "rtsps",
    "rtspu",
    "rsync",
    "svn",
    "svn+ssh",
    "sftp",
    "nfs",
    "git",
    "git+ssh",
    "ws",
    "wss",
    "itms-services",
];
const USES_PARAMS: &[&str] = &[
    "", "ftp", "hdl", "prospero", "http", "imap", "https", "shttp", "rtsp", "rtsps", "rtspu",
    "sip", "sips", "mms", "sftp", "tel",
];

/// Componentes de `urlsplit`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Split {
    pub scheme: String,
    pub netloc: String,
    pub path: String,
    pub query: String,
    pub fragment: String,
}

/// `urlsplit(url, scheme)`
pub fn urlsplit(url: &str, scheme: &str) -> Result<Split, String> {
    let url = url.trim_start_matches(|c: char| c <= ' ');
    let clean = |s: &str| {
        s.chars()
            .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
            .collect::<String>()
    };
    let mut url = clean(url);
    let mut scheme = clean(scheme.trim_matches(|c: char| c <= ' '));
    let (mut netloc, mut query, mut fragment) = (String::new(), String::new(), String::new());
    if let Some(i) = url.find(':') {
        let first = url.chars().next().unwrap();
        if i > 0
            && first.is_ascii_alphabetic()
            && url[..i].chars().all(|c| SCHEME_CHARS.contains(c))
        {
            scheme = url[..i].to_ascii_lowercase();
            url = url[i + 1..].to_owned();
        }
    }
    if url.starts_with("//") {
        let rest = &url[2..];
        let delim = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        netloc = rest[..delim].to_owned();
        url = rest[delim..].to_owned();
        if netloc.contains('[') != netloc.contains(']') {
            return Err("Invalid IPv6 URL".into());
        }
        if netloc.contains('[') {
            let host = netloc.rsplit_once('@').map_or(netloc.as_str(), |(_, h)| h);
            let (before, bracketed) = host.split_once('[').unwrap();
            let port = bracketed.split_once(']').map_or("", |(_, p)| p);
            if !before.is_empty() || (!port.is_empty() && !port.starts_with(':')) {
                return Err("Invalid IPv6 URL".into());
            }
        }
    }
    if let Some((u, f)) = url.split_once('#') {
        fragment = f.to_owned();
        url = u.to_owned();
    }
    if let Some((u, q)) = url.split_once('?') {
        query = q.to_owned();
        url = u.to_owned();
    }
    Ok(Split {
        scheme,
        netloc,
        path: url,
        query,
        fragment,
    })
}

/// `urlunsplit(...)`
pub fn urlunsplit(s: &Split) -> String {
    let mut url = s.path.clone();
    if !s.netloc.is_empty() {
        if !url.is_empty() && !url.starts_with('/') {
            url.insert(0, '/');
        }
        url = format!("//{}{url}", s.netloc);
    } else if url.starts_with("//")
        || (!s.scheme.is_empty()
            && USES_NETLOC.contains(&s.scheme.as_str())
            && (url.is_empty() || url.starts_with('/')))
    {
        url = format!("//{url}");
    }
    if !s.scheme.is_empty() {
        url = format!("{}:{url}", s.scheme);
    }
    if !s.query.is_empty() {
        url = format!("{url}?{}", s.query);
    }
    if !s.fragment.is_empty() {
        url = format!("{url}#{}", s.fragment);
    }
    url
}

fn urlparse(url: &str, scheme: &str) -> Result<(Split, String), String> {
    let mut split = urlsplit(url, scheme)?;
    let mut params = String::new();
    if USES_PARAMS.contains(&split.scheme.as_str()) && split.path.contains(';') {
        let path = split.path.clone();
        let i = match path.rfind('/') {
            Some(slash) => path[slash..].find(';').map(|i| i + slash),
            None => path.find(';'),
        };
        if let Some(i) = i {
            params = path[i + 1..].to_owned();
            split.path = path[..i].to_owned();
        }
    }
    Ok((split, params))
}

fn urlunparse(split: &Split, params: &str) -> String {
    let mut split = split.clone();
    if !params.is_empty() {
        split.path = format!("{};{params}", split.path);
    }
    urlunsplit(&split)
}

/// `urljoin(base, url)`
pub fn urljoin(base: &str, url: &str) -> Result<String, String> {
    if base.is_empty() {
        return Ok(url.to_owned());
    }
    if url.is_empty() {
        return Ok(base.to_owned());
    }
    let (b, bparams) = urlparse(base, "")?;
    let (mut u, mut params) = urlparse(url, &b.scheme)?;
    if u.scheme != b.scheme || !USES_RELATIVE.contains(&u.scheme.as_str()) {
        return Ok(url.to_owned());
    }
    if USES_NETLOC.contains(&u.scheme.as_str()) {
        if !u.netloc.is_empty() {
            return Ok(urlunparse(&u, &params));
        }
        u.netloc = b.netloc.clone();
    }
    if u.path.is_empty() && params.is_empty() {
        u.path = b.path.clone();
        params = bparams;
        if u.query.is_empty() {
            u.query = b.query.clone();
        }
        return Ok(urlunparse(&u, &params));
    }
    let mut base_parts: Vec<&str> = b.path.split('/').collect();
    if base_parts.last() != Some(&"") {
        base_parts.pop();
    }
    let segments: Vec<&str> = if u.path.starts_with('/') {
        u.path.split('/').collect()
    } else {
        let mut all: Vec<&str> = base_parts;
        all.extend(u.path.split('/'));
        let n = all.len();
        if n > 2 {
            let middle: Vec<&str> = all[1..n - 1]
                .iter()
                .copied()
                .filter(|s| !s.is_empty())
                .collect();
            let (first, last) = (all[0], all[n - 1]);
            all = std::iter::once(first)
                .chain(middle)
                .chain(std::iter::once(last))
                .collect();
        }
        all
    };
    let mut resolved: Vec<&str> = Vec::new();
    for seg in &segments {
        match *seg {
            ".." => {
                resolved.pop();
            }
            "." => {}
            s => resolved.push(s),
        }
    }
    if matches!(segments.last(), Some(&".") | Some(&"..")) {
        resolved.push("");
    }
    let joined = resolved.join("/");
    u.path = if joined.is_empty() {
        "/".into()
    } else {
        joined
    };
    Ok(urlunparse(&u, &params))
}

/// `quote(s, safe=safe)`
pub fn quote(s: &str, safe: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        let c = b as char;
        if b.is_ascii_alphanumeric() || "_.-~".contains(c) || (b.is_ascii() && safe.contains(c)) {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `quote_plus(s, safe="")`
pub fn quote_plus(s: &str) -> String {
    quote(s, " ").replace(' ', "+")
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// `unquote(s)` (UTF-8 con `errors="replace"`, por tramos ASCII como Python).
pub fn unquote(s: &str) -> String {
    if !s.contains('%') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut bytes: Vec<u8> = Vec::new();
    let flush = |bytes: &mut Vec<u8>, out: &mut String| {
        out.push_str(&String::from_utf8_lossy(bytes));
        bytes.clear();
    };
    let raw = s.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        let b = raw[i];
        if !b.is_ascii() {
            flush(&mut bytes, &mut out);
            let c = s[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
            continue;
        }
        if b == b'%' {
            if let (Some(h), Some(l)) = (
                raw.get(i + 1).and_then(|&x| hex(x)),
                raw.get(i + 2).and_then(|&x| hex(x)),
            ) {
                bytes.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        bytes.push(b);
        i += 1;
    }
    flush(&mut bytes, &mut out);
    out
}

/// `unquote_plus(s)`
pub fn unquote_plus(s: &str) -> String {
    unquote(&s.replace('+', " "))
}

/// `parse_qsl(qs)` sin valores vacíos.
pub fn parse_qsl(qs: &str) -> Vec<(String, String)> {
    qs.split('&')
        .filter(|nv| !nv.is_empty())
        .filter_map(|nv| {
            let (name, value) = nv.split_once('=').unwrap_or((nv, ""));
            (!value.is_empty()).then(|| (unquote_plus(name), unquote_plus(value)))
        })
        .collect()
}

/// `urlencode(pairs)`
pub fn urlencode(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", quote_plus(k), quote_plus(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// `public_url()`: la URL sin parámetros de credenciales de otros servicios.
pub fn public_url(url: &str) -> Result<String, String> {
    let mut parts = urlsplit(url, "")?;
    let secret = ["devid", "devpassword", "ssid", "sspassword"];
    let query: Vec<(String, String)> = parse_qsl(&parts.query)
        .into_iter()
        .filter(|(k, _)| !secret.contains(&romkit_core::pyunicode::casefold(k).as_str()))
        .collect();
    parts.query = urlencode(&query);
    Ok(urlunsplit(&parts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_python() {
        let base = "https://thumbnails.libretro.com/Sony%20-%20PlayStation/Named_Boxarts/";
        assert_eq!(
            urljoin(base, "A%20(USA).png").unwrap(),
            format!("{base}A%20(USA).png")
        );
        assert_eq!(
            urljoin(base, "../x").unwrap(),
            "https://thumbnails.libretro.com/Sony%20-%20PlayStation/x"
        );
        assert_eq!(
            urljoin(base, "/a/./b/..").unwrap(),
            "https://thumbnails.libretro.com/a/"
        );
        assert_eq!(
            quote("Nintendo - Game Boy", ""),
            "Nintendo%20-%20Game%20Boy"
        );
        assert_eq!(unquote("%C3%A9%zz%C3é"), "é%zz\u{FFFD}é");
        assert_eq!(
            public_url("https://x/a?devid=1&b=&c=2+3&SSID=4").unwrap(),
            "https://x/a?c=2+3"
        );
        assert_eq!(public_url(r"C:\img\a.png").unwrap(), r"c:\img\a.png");
    }
}
