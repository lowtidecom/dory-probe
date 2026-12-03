//! Files for the commands (`--bsdl FILE`, an image to flash, `--out FILE`). Natively these are the disk's. On the
//! page (wasm) there is no disk: the page hands the wasm each file the user picked, as bytes under a name
//! ([`put`]), and takes the files a command wrote ([`take_written`]) to offer them as downloads (dulse-design
//! docs/152 §152.2 items 4 and 5). A command says the name as it would a path, so `--bsdl STM32F429.bsd` works
//! the same on both.

#[cfg(not(target_family = "wasm"))]
mod imp {
    pub fn read(path: &str) -> std::io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    pub fn read_to_string(path: &str) -> std::io::Result<String> {
        std::fs::read_to_string(path)
    }

    pub fn write(path: &str, bytes: &[u8]) -> std::io::Result<()> {
        std::fs::write(path, bytes)
    }

    pub fn exists(path: &str) -> bool {
        std::path::Path::new(path).exists()
    }
}

#[cfg(target_family = "wasm")]
mod imp {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    thread_local! {
        static FILES: RefCell<BTreeMap<String, Vec<u8>>> = const { RefCell::new(BTreeMap::new()) };
        static WRITTEN: RefCell<Vec<(String, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
    }

    /// A path as the page names it: the file name alone (a picked file has no folder)
    fn key(path: &str) -> &str {
        path.rsplit(['/', '\\']).next().unwrap_or(path)
    }

    pub fn read(path: &str) -> std::io::Result<Vec<u8>> {
        FILES.with(|f| f.borrow().get(key(path)).cloned()).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "not picked on the page (the Files panel: pick it, and it is kept for this part)")
        })
    }

    /// std's words for a file that isn't UTF-8, so the page says what `dory` does
    pub fn read_to_string(path: &str) -> std::io::Result<String> {
        String::from_utf8(read(path)?).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "stream did not contain valid UTF-8"))
    }

    pub fn write(path: &str, bytes: &[u8]) -> std::io::Result<()> {
        let k = key(path).to_string();
        FILES.with(|f| f.borrow_mut().insert(k.clone(), bytes.to_vec()));
        WRITTEN.with(|w| w.borrow_mut().push((k, bytes.to_vec())));
        Ok(())
    }

    pub fn exists(path: &str) -> bool {
        FILES.with(|f| f.borrow().contains_key(key(path)))
    }

    pub fn put(name: &str, bytes: Vec<u8>) {
        FILES.with(|f| f.borrow_mut().insert(key(name).to_string(), bytes));
    }

    pub fn remove(name: &str) {
        FILES.with(|f| f.borrow_mut().remove(key(name)));
    }

    pub fn names() -> Vec<(String, usize)> {
        FILES.with(|f| f.borrow().iter().map(|(k, v)| (k.clone(), v.len())).collect())
    }

    pub fn take_written() -> Vec<(String, Vec<u8>)> {
        WRITTEN.with(|w| std::mem::take(&mut *w.borrow_mut()))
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
