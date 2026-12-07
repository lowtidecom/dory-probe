//! Files for the commands (`--bsdl FILE`, an image to flash, `--out FILE`). Natively these are the disk's. On the
//! page (wasm) there is no disk: the page hands the wasm each file the user picked, as bytes under a name
//! ([`put`]), and takes the files a command wrote ([`take_written`]) to offer them as downloads (dulse-design
//! docs/152 §152.2 items 4 and 5). A command says the name as it would a path, so `--bsdl STM32F429.bsd` works
//! the same on both.

// The page's files: a map by name, and the files commands wrote, for the page to take. On the page (wasm) always;
// natively only in a thread that turned it on ([`overlay`]), a `dory serve --ws` connection, whose page hands its
// files over the socket and takes written ones back as downloads.
mod mem {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    thread_local! {
        pub static FILES: RefCell<Option<BTreeMap<String, Vec<u8>>>> = const { RefCell::new(None) };
        pub static WRITTEN: RefCell<Vec<(String, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
    }

    /// A path as the page names it: the file name alone (a picked file has no folder)
    pub fn key(path: &str) -> &str {
        path.rsplit(['/', '\\']).next().unwrap_or(path)
    }

    /// Natively: the thread turned the overlay on (on the page it always is)
    #[cfg(not(target_family = "wasm"))]
    pub fn on() -> bool {
        FILES.with(|f| f.borrow().is_some())
    }

    pub fn get(path: &str) -> Option<Vec<u8>> {
        FILES.with(|f| f.borrow().as_ref().and_then(|m| m.get(key(path)).cloned()))
    }

    pub fn put(name: &str, bytes: Vec<u8>) {
        FILES.with(|f| {
            f.borrow_mut().get_or_insert_with(BTreeMap::new).insert(key(name).to_string(), bytes);
        });
    }

    pub fn write(path: &str, bytes: &[u8]) {
        put(path, bytes.to_vec());
        WRITTEN.with(|w| w.borrow_mut().push((key(path).to_string(), bytes.to_vec())));
    }
}

/// Natively: from now on this thread's files are the page's (a map by name, disk paths still read), and what
/// commands write goes back to the page ([`take_written`]), not to disk
pub fn overlay() {
    mem::FILES.with(|f| {
        f.borrow_mut().get_or_insert_with(Default::default);
    });
}

pub fn put(name: &str, bytes: Vec<u8>) {
    mem::put(name, bytes)
}

pub fn remove(name: &str) {
    mem::FILES.with(|f| {
        if let Some(m) = f.borrow_mut().as_mut() {
            m.remove(mem::key(name));
        }
    });
}

pub fn names() -> Vec<(String, usize)> {
    mem::FILES.with(|f| f.borrow().as_ref().map(|m| m.iter().map(|(k, v)| (k.clone(), v.len())).collect()).unwrap_or_default())
}

pub fn take_written() -> Vec<(String, Vec<u8>)> {
    mem::WRITTEN.with(|w| std::mem::take(&mut *w.borrow_mut()))
}

#[cfg(not(target_family = "wasm"))]
mod imp {
    use super::mem;

    pub fn read(path: &str) -> std::io::Result<Vec<u8>> {
        match mem::get(path) {
            Some(b) => Ok(b),
            None => std::fs::read(path),
        }
    }

    pub fn read_to_string(path: &str) -> std::io::Result<String> {
        match mem::get(path) {
            Some(b) => String::from_utf8(b).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "stream did not contain valid UTF-8")),
            None => std::fs::read_to_string(path),
        }
    }

    pub fn write(path: &str, bytes: &[u8]) -> std::io::Result<()> {
        if mem::on() {
            mem::write(path, bytes);
            return Ok(());
        }
        std::fs::write(path, bytes)
    }

    pub fn exists(path: &str) -> bool {
        mem::get(path).is_some() || std::path::Path::new(path).exists()
    }
}

#[cfg(target_family = "wasm")]
mod imp {
    use super::mem;

    pub fn read(path: &str) -> std::io::Result<Vec<u8>> {
        mem::get(path).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "not picked on the page (the Files panel: pick it, and it is kept for this part)"))
    }

    /// std's words for a file that isn't UTF-8, so the page says what `dory` does
    pub fn read_to_string(path: &str) -> std::io::Result<String> {
        String::from_utf8(read(path)?).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "stream did not contain valid UTF-8"))
    }

    pub fn write(path: &str, bytes: &[u8]) -> std::io::Result<()> {
        mem::write(path, bytes);
        Ok(())
    }

    pub fn exists(path: &str) -> bool {
        mem::get(path).is_some()
    }
}

pub use imp::*;

/// The host's temp folder, for the small notes the lib keeps between runs (tck_cache's step-downs, its record for
/// old firmware). The page has none (std's `temp_dir` panics on wasm32, G7261): a path no file system has, so the
/// notes' reads and writes fail quietly there and the session's own memory is all the page keeps.
pub fn temp_dir() -> std::path::PathBuf {
    #[cfg(not(target_family = "wasm"))]
    #[allow(clippy::disallowed_methods)]
    return std::env::temp_dir();
    #[cfg(target_family = "wasm")]
    return std::path::PathBuf::from("/no-temp-on-the-page");
}

/// This process's id, for temp file names two dory processes mustn't share. The page has no processes (std's
/// panics on wasm32): 0, and its temp folder is one no file system has anyway
pub fn process_id() -> u32 {
    #[cfg(not(target_family = "wasm"))]
    #[allow(clippy::disallowed_methods)]
    return std::process::id();
    #[cfg(target_family = "wasm")]
    return 0;
}
