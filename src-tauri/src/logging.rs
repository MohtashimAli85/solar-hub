use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MAX_BYTES: u64 = 10 * 1024 * 1024;
const KEPT_FILES: usize = 3;
const REPEAT_WINDOW: Duration = Duration::from_secs(600);
const MAX_TRACKED: usize = 256;

static STATE_CHANGED: AtomicBool = AtomicBool::new(false);

/// Reports the counts held back so far and logs the next warning of each kind in full.
pub fn state_changed() {
    STATE_CHANGED.store(true, Ordering::SeqCst);
}

pub fn file_writer(log_dir: &Path) -> impl Write + Send + 'static {
    OnceWriter::new(RotatingFile::new(log_dir.join("solar-hub.log"), MAX_BYTES, KEPT_FILES))
}

struct RotatingFile {
    path: PathBuf,
    max: u64,
    keep: usize,
    open: Option<(File, u64)>,
}

impl RotatingFile {
    fn new(path: PathBuf, max: u64, keep: usize) -> Self {
        Self { path, max, keep, open: None }
    }

    fn numbered(&self, n: usize) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(format!(".{n}"));
        name.into()
    }

    fn shift(&self) {
        let _ = fs::remove_file(self.numbered(self.keep));
        for n in (1..self.keep).rev() {
            let _ = fs::rename(self.numbered(n), self.numbered(n + 1));
        }
    }

    fn keep_tail(&self, len: u64) -> io::Result<()> {
        let mut source = File::open(&self.path)?;
        source.seek(SeekFrom::Start(len - self.max))?;
        self.shift();
        io::copy(&mut source.take(self.max), &mut File::create(self.numbered(1))?)?;
        fs::remove_file(&self.path)
    }

    fn open(&mut self) -> io::Result<&mut (File, u64)> {
        if self.open.is_none() {
            let len = fs::metadata(&self.path).map_or(0, |meta| meta.len());
            if len > self.max {
                let _ = self.keep_tail(len);
            }
            let file = OpenOptions::new().create(true).append(true).open(&self.path)?;
            let len = file.metadata()?.len();
            self.open = Some((file, len));
        }
        self.open.as_mut().ok_or_else(|| io::Error::other("log file is not open"))
    }
}

impl Write for RotatingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let size = buf.len() as u64;
        let max = self.max;
        let (_, len) = self.open()?;
        if *len > 0 && *len + size > max {
            self.open = None;
            self.shift();
            let _ = fs::rename(&self.path, self.numbered(1));
        }
        let (file, len) = self.open()?;
        file.write_all(buf)?;
        *len += size;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.open.as_mut().map_or(Ok(()), |(file, _)| file.flush())
    }
}

struct Repeat {
    since: Instant,
    held: u64,
}

/// Writes a warning or error once, then only how often it came back.
struct OnceWriter<W: Write> {
    inner: W,
    seen: HashMap<String, Repeat>,
}

impl<W: Write> OnceWriter<W> {
    fn new(inner: W) -> Self {
        Self { inner, seen: HashMap::new() }
    }

    fn report(&mut self, line: &str, repeat: &Repeat, now: Instant) -> io::Result<()> {
        if repeat.held == 0 {
            return Ok(());
        }
        let minutes = now.duration_since(repeat.since).as_secs().div_ceil(60);
        let at = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.6fZ");
        let summary = format!("{at}  {line} (repeated {} more times in {minutes} min)\n", repeat.held);
        self.inner.write_all(summary.as_bytes())
    }

    fn settle(&mut self, now: Instant, all: bool) -> io::Result<()> {
        let due: Vec<String> = self
            .seen
            .iter()
            .filter(|(_, repeat)| all || now.duration_since(repeat.since) >= REPEAT_WINDOW)
            .map(|(line, _)| line.clone())
            .collect();
        for line in due {
            let Some(repeat) = self.seen.remove(&line) else { continue };
            self.report(&line, &repeat, now)?;
            if !all && repeat.held > 0 {
                self.seen.insert(line, Repeat { since: now, held: 0 });
            }
        }
        Ok(())
    }

    fn write_at(&mut self, buf: &[u8], now: Instant, changed: bool) -> io::Result<()> {
        self.settle(now, changed || self.seen.len() >= MAX_TRACKED)?;
        let text = String::from_utf8_lossy(buf);
        let line = text.trim_end().split_once(' ').map_or("", |(_, rest)| rest.trim_start());
        if line.starts_with("WARN ") || line.starts_with("ERROR ") {
            if let Some(repeat) = self.seen.get_mut(line) {
                repeat.held += 1;
                return Ok(());
            }
            self.seen.insert(line.to_string(), Repeat { since: now, held: 0 });
        }
        self.inner.write_all(buf)
    }
}

impl<W: Write> Write for OnceWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_at(buf, Instant::now(), STATE_CHANGED.swap(false, Ordering::SeqCst))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Write> Drop for OnceWriter<W> {
    fn drop(&mut self) {
        let _ = self.settle(Instant::now(), true);
        let _ = self.inner.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("solar-hub-logging-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn logging_rotates_by_size_and_keeps_three_old_files() {
        let dir = dir("rotate");
        let mut log = RotatingFile::new(dir.join("app.log"), 10, 3);
        for n in 0..6 {
            log.write_all(format!("line {n}\n").as_bytes()).unwrap();
        }
        let read = |name: &str| fs::read_to_string(dir.join(name)).unwrap();
        assert_eq!(read("app.log"), "line 5\n");
        assert_eq!((read("app.log.1"), read("app.log.3")), ("line 4\n".into(), "line 2\n".into()));
        assert!(!dir.join("app.log.4").exists());
    }

    #[test]
    fn logging_keeps_only_the_end_of_an_oversized_log() {
        let dir = dir("oversized");
        fs::write(dir.join("app.log"), "old old old old tail\n").unwrap();
        let mut log = RotatingFile::new(dir.join("app.log"), 10, 3);
        log.write_all(b"new\n").unwrap();
        assert_eq!(fs::read_to_string(dir.join("app.log")).unwrap(), "new\n");
        assert_eq!(fs::read_to_string(dir.join("app.log.1")).unwrap(), " old tail\n");
    }

    #[test]
    fn logging_writes_a_repeated_warning_once_then_a_count() {
        let mut log = OnceWriter::new(Vec::new());
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        for secs in 0..5 {
            log.write_at(b"2026-01-01T00:00:00Z  WARN a: off\n", at(secs), false).unwrap();
            log.write_at(b"2026-01-01T00:00:00Z  INFO a: tick\n", at(secs), false).unwrap();
        }
        let text = String::from_utf8(log.inner.clone()).unwrap();
        assert_eq!((text.matches("WARN a: off").count(), text.matches("tick").count()), (1, 5));
        log.write_at(b"x  INFO b\n", at(601), false).unwrap();
        assert!(String::from_utf8_lossy(&log.inner).contains("WARN a: off (repeated 4 more times in 11 min)"));
        log.write_at(b"x  WARN a: off\n", at(602), false).unwrap();
        log.write_at(b"x  INFO connected\n", at(603), true).unwrap();
        assert!(String::from_utf8_lossy(&log.inner).contains("(repeated 1 more times"));
        log.write_at(b"x  WARN a: off\n", at(604), false).unwrap();
        assert!(String::from_utf8_lossy(&log.inner).ends_with("x  WARN a: off\n"));
    }
}
