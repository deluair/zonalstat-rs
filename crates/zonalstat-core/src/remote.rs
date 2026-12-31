use std::io::{self, Cursor, Read, Seek, SeekFrom};

pub(crate) trait Source: Read + Seek {}
impl<T: Read + Seek> Source for T {}

pub(crate) struct Remote {
    url: String,
    agent: ureq::Agent,
    pos: u64,
    len: u64,
    start: u64,
    buf: Cursor<Vec<u8>>,
    validator: Option<String>,
}
impl Remote {
    pub fn open(url: &str) -> io::Result<Self> {
        let mut s = Self {
            url: url.into(),
            agent: ureq::Agent::new_with_config(
                ureq::Agent::config_builder()
                    .timeout_global(Some(std::time::Duration::from_secs(60)))
                    .build(),
            ),
            pos: 0,
            len: 0,
            start: 0,
            buf: Cursor::default(),
            validator: None,
        };
        s.fetch()?;
        Ok(s)
    }
    fn fetch(&mut self) -> io::Result<()> {
        let end = self.pos.saturating_add(65535).min(self.len.wrapping_sub(1));
        let mut req = self
            .agent
            .get(&self.url)
            .header("Accept-Encoding", "identity")
            .header("Range", format!("bytes={}-{end}", self.pos));
        if let Some(tag) = &self.validator {
            req = req.header("If-Range", tag);
        }
        let mut resp = req.call().map_err(io::Error::other)?;
        let invalid = || io::Error::other("expected consistent HTTP 206 byte range");
        if resp.status() != 206 {
            return Err(invalid());
        }
        let hdr = resp.headers();
        let range = hdr
            .get("content-range")
            .and_then(|x| x.to_str().ok())
            .ok_or_else(invalid)?;
        let (_, n) = range.split_once('/').ok_or_else(invalid)?;
        let len = n.parse::<u64>().map_err(io::Error::other)?;
        if len <= self.pos || (self.len != 0 && self.len != len) {
            return Err(invalid());
        }
        let last = end.min(len - 1);
        if range != format!("bytes {}-{last}/{len}", self.pos) {
            return Err(invalid());
        }
        if hdr.get("content-encoding").is_some_and(|v| v != "identity") {
            return Err(invalid());
        }
        let tag = hdr.get("etag").and_then(|v| v.to_str().ok());
        if self.len == 0 {
            self.validator = tag
                .filter(|v| v.starts_with('"') && v.ends_with('"'))
                .map(str::to_owned);
        } else if let (Some(expected), Some(actual)) = (&self.validator, tag)
            && expected != actual
        {
            return Err(invalid());
        }
        let data = resp
            .body_mut()
            .with_config()
            .limit(last - self.pos + 1)
            .read_to_vec()
            .map_err(io::Error::other)?;
        if data.len() as u64 != last - self.pos + 1 {
            return Err(invalid());
        }
        self.len = len;
        self.start = self.pos;
        self.buf = Cursor::new(data);
        Ok(())
    }
}
impl Read for Remote {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.len || out.is_empty() {
            return Ok(0);
        }
        if self.pos < self.start || self.pos - self.start >= self.buf.get_ref().len() as u64 {
            self.fetch()?
        }
        self.buf.set_position(self.pos - self.start);
        let n = self.buf.read(out)?;
        self.pos += n as u64;
        Ok(n)
    }
}
impl Seek for Remote {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}
