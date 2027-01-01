//! Turns a page into lines of plain text for a small screen. Headings, paragraphs, lists
//! and links are kept; styles, scripts, images, tables' columns and forms are not.

/// One line on the screen.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Line {
    /// Where its characters are in the text buffer.
    pub start: u32,
    pub len: u16,
    /// One more than the number of the link it belongs to, or 0.
    pub link: u16,
}

/// Where a link's address is in the page.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Link {
    pub start: u32,
    pub len: u16,
}

/// Room for a laid-out page. What does not fit is left out, and `cut` says so.
pub struct Layout<'a> {
    text: &'a mut [u8],
    lines: &'a mut [Line],
    links: &'a mut [Link],
    used: usize,
    pub line_count: usize,
    pub link_count: usize,
    pub cut: bool,
    columns: usize,
    link: u16,
    word: [u8; 64],
    word_len: usize,
    line: [u8; 64],
    line_len: usize,
    /// A blank line is owed before the next text.
    gap: bool,
}

impl<'a> Layout<'a> {
    pub fn new(
        text: &'a mut [u8],
        lines: &'a mut [Line],
        links: &'a mut [Link],
        columns: usize,
    ) -> Layout<'a> {
        Layout {
            text,
            lines,
            links,
            used: 0,
            line_count: 0,
            link_count: 0,
            cut: false,
            columns: columns.clamp(8, 64),
            link: 0,
            word: [0; 64],
            word_len: 0,
            line: [0; 64],
            line_len: 0,
            gap: false,
        }
    }

    /// Forget the page, ready for another of `columns` characters across.
    pub fn clear(&mut self, columns: usize) {
        self.used = 0;
        self.line_count = 0;
        self.link_count = 0;
        self.cut = false;
        self.columns = columns.clamp(8, 64);
        self.link = 0;
        self.word_len = 0;
        self.line_len = 0;
        self.gap = false;
    }

    pub fn line(&self, i: usize) -> (&[u8], Option<usize>) {
        let l = self.lines[i];
        let start = l.start as usize;
        let link = (l.link as usize).checked_sub(1);
        (&self.text[start..start + usize::from(l.len)], link)
    }

    pub fn link(&self, i: usize) -> Link {
        self.links[i]
    }

    fn push_line(&mut self, len: usize) {
        if self.line_count == self.lines.len() || self.used + len > self.text.len() {
            self.cut = true;
            return;
        }
        self.text[self.used..self.used + len].copy_from_slice(&self.line[..len]);
        self.lines[self.line_count] = Line {
            start: self.used as u32,
            len: len as u16,
            link: self.link,
        };
        self.line_count += 1;
        self.used += len;
    }

    fn end_word(&mut self) {
        let n = self.word_len;
        if n == 0 {
            return;
        }
        if self.line_len != 0 && self.line_len + 1 + n > self.columns {
            self.push_line(self.line_len);
            self.line_len = 0;
        }
        if self.line_len != 0 {
            self.line[self.line_len] = b' ';
            self.line_len += 1;
        } else if self.gap {
            self.gap = false;
            if self.line_count != 0 {
                let link = self.link;
                self.link = 0;
                self.push_line(0);
                self.link = link;
            }
        }
        self.line[self.line_len..self.line_len + n].copy_from_slice(&self.word[..n]);
        self.line_len += n;
        self.word_len = 0;
    }

    fn end_line(&mut self) {
        self.end_word();
        if self.line_len != 0 {
            self.push_line(self.line_len);
            self.line_len = 0;
        }
    }

    fn put(&mut self, c: u8) {
        self.word[self.word_len] = c;
        self.word_len += 1;
        // A word longer than a line is broken where the line ends.
        if self.word_len == self.columns {
            self.end_word();
        }
    }

    /// Lay out plain text, keeping its line breaks.
    pub fn plain(&mut self, text: &[u8]) {
        for &b in text {
            match b {
                b'\n' => {
                    self.end_word();
                    self.push_line(self.line_len);
                    self.line_len = 0;
                }
                b' ' | b'\t' => self.end_word(),
                b'\r' => {}
                0x21..=0x7e => self.put(b),
                0x80..0xc0 => {}
                _ => self.put(b'?'),
            }
        }
        self.end_line();
    }

    /// Lay out an HTML page.
    pub fn html(&mut self, page: &[u8]) {
        let mut at = 0;
        // Inside an element whose text is not shown.
        let mut hidden: Option<&[u8]> = None;
        while at < page.len() {
            let b = page[at];
            if b == b'<' {
                if page[at..].starts_with(b"<!--") {
                    at += find(&page[at + 4..], b"-->").map_or(page.len(), |n| n + 7);
                    continue;
                }
                let end = tag_end(page, at);
                let tag = &page[at + 1..end.min(page.len())];
                at = end + 1;
                let closing = tag.first() == Some(&b'/');
                let body = &tag[usize::from(closing)..];
                let n = body
                    .iter()
                    .position(|c| !c.is_ascii_alphanumeric())
                    .unwrap_or(body.len());
                let name = &body[..n];
                let is = |other: &str| name.eq_ignore_ascii_case(other.as_bytes());
                if let Some(until) = hidden {
                    if closing && name.eq_ignore_ascii_case(until) {
                        hidden = None;
                    }
                    continue;
                }
                if !closing && (is("script") || is("style") || is("title") || is("svg")) {
                    hidden = Some(name);
                } else if is("a") {
                    self.end_line();
                    self.link = 0;
                    if !closing && let Some((from, len)) = attribute(body, b"href") {
                        // Where the value lies in the whole page.
                        let base = body.as_ptr() as usize - page.as_ptr() as usize;
                        if self.link_count < self.links.len() && len <= usize::from(u16::MAX) {
                            self.links[self.link_count] = Link {
                                start: (base + from) as u32,
                                len: len as u16,
                            };
                            self.link_count += 1;
                            self.link = self.link_count as u16;
                        } else {
                            self.cut = true;
                        }
                    }
                } else if is("br") || is("tr") || is("div") {
                    self.end_line();
                } else if is("li") {
                    self.end_line();
                    if !closing {
                        self.put(b'-');
                        self.end_word();
                    }
                } else if [
                    "p", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "table", "hr",
                ]
                .iter()
                .any(|t| is(t))
                {
                    self.end_line();
                    self.gap = true;
                } else if is("td") || is("th") {
                    self.end_word();
                }
                continue;
            }
            if hidden.is_some() {
                at += 1;
                continue;
            }
            let (c, used) = if b == b'&' {
                entity(&page[at..])
            } else {
                (b, 1)
            };
            at += used;
            match c {
                b' ' | b'\n' | b'\r' | b'\t' => self.end_word(),
                0x21..=0x7e => self.put(c),
                // The rest of a character already shown as `?`.
                0x80..0xc0 => {}
                _ => self.put(b'?'),
            }
        }
        self.end_line();
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The `>` that ends the tag starting at `at`, skipping over quoted values.
fn tag_end(page: &[u8], at: usize) -> usize {
    let mut quote = 0;
    for (i, &c) in page.iter().enumerate().skip(at + 1) {
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'>' {
            return i;
        }
    }
    page.len()
}

/// Where the value of the attribute `name` is inside a tag, and how long it is.
fn attribute(tag: &[u8], name: &[u8]) -> Option<(usize, usize)> {
    let mut i = 0;
    while i + name.len() < tag.len() {
        let here = &tag[i..i + name.len()];
        if here.eq_ignore_ascii_case(name)
            && i > 0
            && tag[i - 1].is_ascii_whitespace()
            && let Some(rest) = tag[i + name.len()..].trim_ascii_start().strip_prefix(b"=")
        {
            let rest = rest.trim_ascii_start();
            let (value, stop): (&[u8], fn(u8) -> bool) = match rest.first() {
                Some(b'"') => (&rest[1..], |c| c == b'"'),
                Some(b'\'') => (&rest[1..], |c| c == b'\''),
                _ => (rest, |c| c.is_ascii_whitespace()),
            };
            let len = value.iter().position(|&c| stop(c)).unwrap_or(value.len());
            return Some((value.as_ptr() as usize - tag.as_ptr() as usize, len));
        }
        i += 1;
    }
    None
}

/// The character an `&...;` stands for, and how many bytes it took.
fn entity(text: &[u8]) -> (u8, usize) {
    let Some(end) = text.iter().take(10).position(|&c| c == b';') else {
        return (b'&', 1);
    };
    let c = match &text[1..end] {
        b"amp" => b'&',
        b"lt" => b'<',
        b"gt" => b'>',
        b"quot" => b'"',
        b"apos" => b'\'',
        b"nbsp" => b' ',
        [b'#', digits @ ..] => core::str::from_utf8(digits)
            .ok()
            .and_then(|d| match d.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => d.parse().ok(),
            })
            .map_or(b'?', |n| {
                u8::try_from(n).ok().filter(u8::is_ascii).unwrap_or(b'?')
            }),
        _ => b'?',
    };
    (c, end + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lay(page: &[u8], columns: usize) -> (Vec<(String, Option<String>)>, bool) {
        let mut text = [0; 512];
        let mut lines = [Line::default(); 32];
        let mut links = [Link::default(); 4];
        let mut l = Layout::new(&mut text, &mut lines, &mut links, columns);
        l.html(page);
        let out = (0..l.line_count)
            .map(|i| {
                let (t, link) = l.line(i);
                let href = link.map(|n| {
                    let at = l.link(n);
                    let s = at.start as usize;
                    String::from_utf8_lossy(&page[s..s + usize::from(at.len)]).into_owned()
                });
                (String::from_utf8_lossy(t).into_owned(), href)
            })
            .collect();
        (out, l.cut)
    }

    #[test]
    fn pages_become_lines() {
        let (lines, cut) = lay(
            b"<html><head><title>no</title><style>p{}</style></head><body>\
              <h1>Hello</h1><p>one two   three &amp; four</p><!-- <p>not this</p> -->\
              <ul><li>a</li><li>b</li></ul>\
              <a class='x' href=\"/next?q=1>0\">Go <b>on</b></a>after<script>1<2</script></body>",
            12,
        );
        let text: Vec<&str> = lines.iter().map(|l| l.0.as_str()).collect();
        assert_eq!(
            text,
            [
                "Hello",
                "",
                "one two",
                "three & four",
                "",
                "- a",
                "- b",
                "",
                "Go on",
                "after"
            ]
        );
        assert_eq!(lines[8].1.as_deref(), Some("/next?q=1>0"));
        assert_eq!(lines[9].1, None);
        assert!(!cut);
    }

    #[test]
    fn long_words_full_buffers_and_broken_tags() {
        let (lines, _) = lay(b"abcdefghijklmnop", 8);
        assert_eq!(lines.len(), 2);
        assert!(lay("x<p>".repeat(40).as_bytes(), 8).1);
        for bad in [
            "<",
            "<a href=",
            "<a href='",
            "&",
            "&#x;",
            "<!--",
            "<p",
            "</",
        ] {
            let _ = lay(bad.as_bytes(), 8);
        }
        assert_eq!(lay("caf\u{e9}".as_bytes(), 8).0[0].0, "caf?");
    }
}
