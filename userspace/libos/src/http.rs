//! Fetching over plain HTTP/1.1. There is no TLS, so `https://` is refused.
use crate::net::{self, Tcp};

pub const ADDRESS_MAX: usize = 200;
const REDIRECTS: usize = 5;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Error {
    /// Not an address this can use.
    Address,
    Https,
    /// The reply is not HTTP, or ended early.
    Reply,
    /// The reply does not fit the buffer.
    TooBig,
    TooManyRedirects,
    Net(isize),
}

impl Error {
    pub fn describe(self) -> &'static str {
        match self {
            Error::Address => "not a web address",
            Error::Https => "https is not supported yet",
            Error::Reply => "the reply was damaged or cut short",
            Error::TooBig => "the reply is too large",
            Error::TooManyRedirects => "too many redirects",
            Error::Net(e) => net::describe(e),
        }
    }
}

/// A short text such as an address, held without allocation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Address {
    bytes: [u8; ADDRESS_MAX],
    len: usize,
}

impl Default for Address {
    fn default() -> Self {
        Address {
            bytes: [0; ADDRESS_MAX],
            len: 0,
        }
    }
}

impl Address {
    /// `None` if it does not fit or holds a byte that has no place in an address.
    pub fn new(text: &str) -> Option<Address> {
        let mut a = Address::default();
        a.push(text).then_some(a)
    }
    pub fn push(&mut self, text: &str) -> bool {
        if self.len + text.len() > ADDRESS_MAX || !text.bytes().all(|b| b.is_ascii_graphic()) {
            return false;
        }
        self.bytes[self.len..self.len + text.len()].copy_from_slice(text.as_bytes());
        self.len += text.len();
        true
    }
    pub fn pop(&mut self) {
        self.len = self.len.saturating_sub(1);
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Url<'a> {
    pub host: &'a str,
    pub port: u16,
    /// Starts with `/`, or is empty for the top page.
    pub path: &'a str,
}

/// `http://host[:port][/path]`; the scheme may be left out.
pub fn parse_url(text: &str) -> Result<Url<'_>, Error> {
    let lower = |prefix: &str| {
        text.get(..prefix.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
    };
    let rest = if lower("http://") {
        &text[7..]
    } else if lower("https://") {
        return Err(Error::Https);
    } else if text.contains("://") {
        return Err(Error::Address);
    } else {
        text
    };
    let rest = rest.split('#').next().unwrap_or("");
    let cut = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(cut);
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, p.parse().map_err(|_| Error::Address)?),
        None => (authority, 80),
    };
    let fine = |b: u8| b.is_ascii_alphanumeric() || b".-_".contains(&b);
    if host.is_empty() || port == 0 || !host.bytes().all(fine) || path.starts_with('?') {
        return Err(Error::Address);
    }
    // Nothing may end the request line early.
    if !path.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::Address);
    }
    Ok(Url { host, port, path })
}

/// Where `link`, found on the page at `base`, leads.
pub fn join(base: &str, link: &str) -> Option<Address> {
    let link = link.split('#').next().unwrap_or("");
    if link.is_empty() {
        return Address::new(base);
    }
    // A scheme of its own: `http:`, `file:`, `mailto:`.
    let colon = link.find(':');
    if colon.is_some_and(|c| !link[..c].contains(['/', '.', '?'])) {
        return Address::new(link);
    }
    let (scheme, rest) = match base.find("://") {
        Some(at) => base.split_at(at + 3),
        None => match base.strip_prefix("file:") {
            Some(path) => ("file:", path),
            None => ("http://", base),
        },
    };
    let mut out = Address::new(scheme)?;
    if let Some(other) = link.strip_prefix("//") {
        return out.push(other).then_some(out);
    }
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    // For a file the whole of `rest` is the path; for the web it starts after the host.
    let host_end = if scheme == "file:" {
        0
    } else {
        rest.find('/').unwrap_or(rest.len())
    };
    let (host, path) = rest.split_at(host_end);
    if !out.push(host) {
        return None;
    }
    let mut link = link;
    let mut directory = if let Some(absolute) = link.strip_prefix('/') {
        link = absolute;
        ""
    } else {
        &path[..path.rfind('/').map_or(0, |i| i)]
    };
    while let Some(next) = link.strip_prefix("./").or_else(|| link.strip_prefix("../")) {
        if link.starts_with("../") {
            directory = &directory[..directory.rfind('/').unwrap_or(0)];
        }
        link = next;
    }
    let slash = scheme != "file:" || !directory.is_empty();
    let fits = out.push(directory) && (!slash || out.push("/")) && out.push(link);
    fits.then_some(out)
}

/// What the lines before the body say.
#[derive(Debug, PartialEq, Eq)]
pub struct Head<'a> {
    pub status: u16,
    /// Where the body starts.
    pub body: usize,
    pub length: Option<usize>,
    pub chunked: bool,
    pub location: Option<&'a str>,
    pub html: bool,
}

/// `None` until the whole head has arrived.
pub fn parse_head(reply: &[u8]) -> Result<Option<Head<'_>>, Error> {
    let Some(end) = reply.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let text = core::str::from_utf8(&reply[..end]).map_err(|_| Error::Reply)?;
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or("");
    if !first.starts_with("HTTP/1.") {
        return Err(Error::Reply);
    }
    let status = first
        .split_ascii_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or(Error::Reply)?;
    let mut head = Head {
        status,
        body: end + 4,
        length: None,
        chunked: false,
        location: None,
        html: false,
    };
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            head.length = Some(value.parse().map_err(|_| Error::Reply)?);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            head.chunked = value.eq_ignore_ascii_case("chunked");
        } else if name.eq_ignore_ascii_case("location") {
            head.location = Some(value);
        } else if name.eq_ignore_ascii_case("content-type") {
            head.html = value
                .get(..9)
                .is_some_and(|s| s.eq_ignore_ascii_case("text/html"));
        }
    }
    Ok(Some(head))
}

/// The size on a chunk's first line, and where its data starts.
fn chunk(body: &[u8], at: usize) -> Result<Option<(usize, usize)>, Error> {
    let Some(end) = body[at..].windows(2).position(|w| w == b"\r\n") else {
        return Ok(None);
    };
    let line = core::str::from_utf8(&body[at..at + end]).map_err(|_| Error::Reply)?;
    let digits = line.split(';').next().unwrap_or("").trim();
    let size = usize::from_str_radix(digits, 16).map_err(|_| Error::Reply)?;
    Ok(Some((size, at + end + 2)))
}

/// True once every chunk, up to the empty one, is there.
pub fn chunks_complete(body: &[u8]) -> Result<bool, Error> {
    let mut at = 0;
    loop {
        let Some((size, data)) = chunk(body, at)? else {
            return Ok(false);
        };
        if size == 0 {
            return Ok(true);
        }
        at = data
            .checked_add(size)
            .and_then(|n| n.checked_add(2))
            .ok_or(Error::Reply)?;
        if at > body.len() {
            return Ok(false);
        }
    }
}

/// Join complete chunks in place and return the length of the result.
pub fn dechunk(body: &mut [u8]) -> Result<usize, Error> {
    if !chunks_complete(body)? {
        return Err(Error::Reply);
    }
    let (mut at, mut out) = (0, 0);
    loop {
        let Some((size, data)) = chunk(body, at)? else {
            return Err(Error::Reply);
        };
        if size == 0 {
            return Ok(out);
        }
        body.copy_within(data..data + size, out);
        out += size;
        at = data + size + 2;
    }
}

pub struct Response {
    pub status: u16,
    /// The body is the first `len` bytes of the buffer given.
    pub len: usize,
    pub html: bool,
    /// Where it came from, after any redirects.
    pub url: Address,
}

/// One request: the whole reply is read into `buf`.
fn exchange(handle: usize, url: &Url, buf: &mut [u8]) -> Result<usize, Error> {
    let ip = net::resolve(handle, url.host).map_err(Error::Net)?;
    let tcp = Tcp::connect(handle, ip, url.port).map_err(Error::Net)?;
    let path = if url.path.is_empty() { "/" } else { url.path };
    for piece in [
        "GET ",
        path,
        " HTTP/1.1\r\nHost: ",
        url.host,
        "\r\nUser-Agent: VOID\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
    ] {
        tcp.send_all(piece.as_bytes()).map_err(Error::Net)?;
    }
    let mut got = 0;
    loop {
        if got == buf.len() {
            return Err(Error::TooBig);
        }
        let n = tcp.receive(&mut buf[got..]).map_err(Error::Net)?;
        got += n;
        let complete = match parse_head(&buf[..got])? {
            Some(h) if h.chunked => chunks_complete(&buf[h.body..got])?,
            Some(h) => h.length.is_some_and(|length| got - h.body >= length),
            None => false,
        };
        if complete {
            return Ok(got);
        }
        if n == 0 {
            return Ok(got);
        }
    }
}

/// Fetch `address`, following redirects. The body is left at the start of `buf`.
pub fn get(handle: usize, address: &str, buf: &mut [u8]) -> Result<Response, Error> {
    let mut url = Address::new(address).ok_or(Error::Address)?;
    for _ in 0..=REDIRECTS {
        let got = exchange(handle, &parse_url(url.as_str())?, buf)?;
        let head = parse_head(&buf[..got])?.ok_or(Error::Reply)?;
        if matches!(head.status, 301 | 302 | 303 | 307 | 308) {
            let location = head.location.ok_or(Error::Reply)?;
            url = join(url.as_str(), location).ok_or(Error::Address)?;
            continue;
        }
        let (status, start, html, chunked, length) =
            (head.status, head.body, head.html, head.chunked, head.length);
        let len = if chunked {
            dechunk(&mut buf[start..got])?
        } else {
            match length {
                Some(n) if got - start < n => return Err(Error::Reply),
                Some(n) => n,
                None => got - start,
            }
        };
        buf.copy_within(start..start + len, 0);
        return Ok(Response {
            status,
            len,
            html,
            url,
        });
    }
    Err(Error::TooManyRedirects)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_split_and_join() {
        let u = parse_url("HTTP://example.com:8080/a/b?c=1#d").unwrap();
        assert_eq!((u.host, u.port, u.path), ("example.com", 8080, "/a/b?c=1"));
        assert_eq!(parse_url("10.0.2.2").unwrap().port, 80);
        assert_eq!(parse_url("https://x"), Err(Error::Https));
        for bad in [
            "",
            "ftp://x",
            "a b",
            "x:0",
            "x:99999",
            "http:///y",
            "x/\r\nHost:",
        ] {
            assert_eq!(parse_url(bad), Err(Error::Address), "{bad}");
        }
        let at = |base, link| join(base, link).unwrap();
        for (base, link, want) in [
            ("http://h/a/b.html", "c.html", "http://h/a/c.html"),
            ("http://h/a/b.html", "/x", "http://h/x"),
            ("http://h/a/b/c", "../d", "http://h/a/d"),
            ("http://h", "p", "http://h/p"),
            ("h:81/a/", "./z", "http://h:81/a/z"),
            ("http://h/a", "http://i/", "http://i/"),
            ("http://h/a", "//i/j", "http://i/j"),
            ("http://h/a#top", "#end", "http://h/a#top"),
            ("file:home/a.html", "b.html", "file:home/b.html"),
            ("file:a.html", "b.html", "file:b.html"),
        ] {
            assert_eq!(at(base, link).as_str(), want, "{base} + {link}");
        }
        assert!(join("http://h/", &"x".repeat(300)).is_none());
    }

    #[test]
    fn replies_are_read() {
        let reply = b"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\ncontent-length: 2\r\n\r\nhi";
        let h = parse_head(reply).unwrap().unwrap();
        assert_eq!(
            (h.status, h.length, h.html, h.chunked),
            (200, Some(2), true, false)
        );
        assert_eq!(&reply[h.body..], b"hi");
        assert_eq!(parse_head(b"HTTP/1.1 200 OK\r\n"), Ok(None));
        assert_eq!(parse_head(b"SSH-2.0\r\n\r\n"), Err(Error::Reply));

        let mut body = *b"4\r\nWiki\r\n5;x=1\r\npedia\r\n0\r\n\r\n";
        for n in 0..body.len() - 4 {
            assert_eq!(chunks_complete(&body[..n]), Ok(false), "{n}");
        }
        let n = dechunk(&mut body).unwrap();
        assert_eq!(&body[..n], b"Wikipedia");
        assert_eq!(chunks_complete(b"zz\r\n"), Err(Error::Reply));
        assert_eq!(chunks_complete(b"ffffffffffffffff\r\nx"), Err(Error::Reply));
    }
}
