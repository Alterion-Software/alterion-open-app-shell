//! The browser's disk. See the crate's documentation.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use wasm_bindgen::prelude::*;
use web_time::SystemTime;

#[wasm_bindgen(inline_js = r#"
const DB = "alterion-fs", STORE = "files";
let opened = null;
function db() {
  if (!opened) {
    opened = new Promise((resolve, reject) => {
      const request = indexedDB.open(DB, 1);
      request.onupgradeneeded = () => request.result.createObjectStore(STORE);
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
  }
  return opened;
}
export async function fs_load_all() {
  try {
    const database = await db();
    return await new Promise((resolve, reject) => {
      const out = [];
      const request = database.transaction(STORE).objectStore(STORE).openCursor();
      request.onsuccess = () => {
        const cursor = request.result;
        if (!cursor) { resolve(out); return; }
        out.push([cursor.key, cursor.value.dir ? null : cursor.value.bytes, cursor.value.modified || 0]);
        cursor.continue();
      };
      request.onerror = () => reject(request.error);
    });
  } catch (error) {
    console.warn("alterion-fs: the stored disk could not be read", error);
    return [];
  }
}
export function fs_put(path, bytes, modified) {
  db().then((database) => {
    const value = bytes === undefined ? { dir: true, modified } : { bytes, modified };
    database.transaction(STORE, "readwrite").objectStore(STORE).put(value, path);
  }).catch((error) => console.warn("alterion-fs: not stored", path, error));
}
export function fs_delete(path) {
  db().then((database) => {
    database.transaction(STORE, "readwrite").objectStore(STORE).delete(path);
  }).catch((error) => console.warn("alterion-fs: not deleted", path, error));
}
"#)]
extern "C" {
    async fn fs_load_all() -> JsValue;
    fn fs_put(path: &str, bytes: Option<Vec<u8>>, modified: f64);
    fn fs_delete(path: &str);
}

#[derive(Clone)]
enum Node {
    Dir { modified: f64 },
    File { bytes: Vec<u8>, modified: f64 },
}

thread_local! {
    static DISK: RefCell<BTreeMap<String, Node>> = RefCell::new(BTreeMap::new());
}

fn now() -> f64 {
    js_sys::Date::now()
}

/// The one spelling of a path the disk is keyed by: absolute, `/` separated,
/// with `.` and `..` resolved and no trailing slash.
fn key(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop();
            }
            _ => {}
        }
    }
    format!("/{}", parts.join("/"))
}

fn parent_key(key: &str) -> Option<String> {
    if key == "/" {
        return None;
    }
    let cut = key.rfind('/')?;
    Some(if cut == 0 { "/".to_string() } else { key[..cut].to_string() })
}

fn not_found(path: &Path) -> io::Error {
    io::Error::new(ErrorKind::NotFound, format!("{}: no such file or folder", path.display()))
}

fn store(key: &str, node: &Node) {
    match node {
        Node::Dir { modified } => fs_put(key, None, *modified),
        Node::File { bytes, modified } => fs_put(key, Some(bytes.clone()), *modified),
    }
}

fn make_dirs(disk: &mut BTreeMap<String, Node>, key: &str) {
    let mut chain = Vec::new();
    let mut at = Some(key.to_string());
    while let Some(here) = at {
        if here == "/" || disk.contains_key(&here) {
            break;
        }
        at = parent_key(&here);
        chain.push(here);
    }
    for dir in chain.into_iter().rev() {
        let node = Node::Dir { modified: now() };
        store(&dir, &node);
        disk.insert(dir, node);
    }
}

/// The home folder on the browser's disk. `Documents` inside it is made on
/// [`mount`], so a save dialog always has somewhere to start.
pub const WEB_HOME: &str = "/home/web";

/// Read the disk IndexedDB holds into memory. Called once by the browser
/// build before the application starts.
pub async fn mount() {
    let _ = create_dir_all(format!("{WEB_HOME}/Documents"));
    let entries = fs_load_all().await;
    let entries: js_sys::Array = entries.unchecked_into();
    DISK.with(|disk| {
        let mut disk = disk.borrow_mut();
        for entry in entries.iter() {
            let entry: js_sys::Array = entry.unchecked_into();
            let Some(path) = entry.get(0).as_string() else { continue };
            let modified = entry.get(2).as_f64().unwrap_or(0.0);
            let bytes = entry.get(1);
            let node = if bytes.is_null() || bytes.is_undefined() {
                Node::Dir { modified }
            } else {
                Node::File { bytes: js_sys::Uint8Array::new(&bytes).to_vec(), modified }
            };
            disk.insert(path, node);
        }
    });
}

pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    let path = path.as_ref();
    DISK.with(|disk| match disk.borrow().get(&key(path)) {
        Some(Node::File { bytes, .. }) => Ok(bytes.clone()),
        Some(Node::Dir { .. }) => Err(io::Error::new(ErrorKind::IsADirectory, "is a folder")),
        None => Err(not_found(path)),
    })
}

pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|_| io::Error::new(ErrorKind::InvalidData, "not UTF-8"))
}

/// Write a file. Unlike `std::fs::write` the folder it goes in is made if it
/// is missing: in the browser there is nobody else to make it.
pub fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
    let key = key(path.as_ref());
    if key == "/" {
        return Err(io::Error::new(ErrorKind::InvalidInput, "no file name"));
    }
    DISK.with(|disk| {
        let mut disk = disk.borrow_mut();
        if let Some(parent) = parent_key(&key) {
            make_dirs(&mut disk, &parent);
        }
        if matches!(disk.get(&key), Some(Node::Dir { .. })) {
            return Err(io::Error::new(ErrorKind::IsADirectory, "is a folder"));
        }
        let node = Node::File { bytes: contents.as_ref().to_vec(), modified: now() };
        store(&key, &node);
        disk.insert(key, node);
        Ok(())
    })
}

pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let key = key(path.as_ref());
    DISK.with(|disk| make_dirs(&mut disk.borrow_mut(), &key));
    Ok(())
}

pub fn create_dir(path: impl AsRef<Path>) -> io::Result<()> {
    create_dir_all(path)
}

pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    let key = key(path);
    DISK.with(|disk| match disk.borrow_mut().remove(&key) {
        Some(_) => {
            fs_delete(&key);
            Ok(())
        }
        None => Err(not_found(path)),
    })
}

fn under(key: &str) -> String {
    if key == "/" { "/".to_string() } else { format!("{key}/") }
}

pub fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    let key = key(path);
    let prefix = under(&key);
    DISK.with(|disk| {
        let mut disk = disk.borrow_mut();
        let gone: Vec<String> = disk
            .keys()
            .filter(|each| **each == key || each.starts_with(&prefix))
            .cloned()
            .collect();
        if gone.is_empty() {
            return Err(not_found(path));
        }
        for each in gone {
            disk.remove(&each);
            fs_delete(&each);
        }
        Ok(())
    })
}

pub fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    remove_dir_all(path)
}

pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    let from_path = from.as_ref();
    let (from, to) = (key(from_path), key(to.as_ref()));
    let prefix = under(&from);
    DISK.with(|disk| {
        let mut disk = disk.borrow_mut();
        let moving: Vec<String> = disk
            .keys()
            .filter(|each| **each == from || each.starts_with(&prefix))
            .cloned()
            .collect();
        if moving.is_empty() {
            return Err(not_found(from_path));
        }
        if let Some(parent) = parent_key(&to) {
            make_dirs(&mut disk, &parent);
        }
        for old in moving {
            let node = disk.remove(&old).expect("listed above");
            fs_delete(&old);
            let new = format!("{to}{}", &old[from.len()..]);
            store(&new, &node);
            disk.insert(new, node);
        }
        Ok(())
    })
}

pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    let bytes = read(from)?;
    let length = bytes.len() as u64;
    write(to, bytes)?;
    Ok(length)
}

pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    let path = path.as_ref();
    let key = key(path);
    if key == "/" || DISK.with(|disk| disk.borrow().contains_key(&key)) {
        Ok(PathBuf::from(key))
    } else {
        Err(not_found(path))
    }
}

/// Whether a path names anything on the disk, as `std::fs::exists` says it.
pub fn exists(path: impl AsRef<Path>) -> io::Result<bool> {
    Ok(canonicalize(path).is_ok())
}

/// The kind of thing a path names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileType {
    dir: bool,
}

impl FileType {
    pub fn is_dir(&self) -> bool {
        self.dir
    }
    pub fn is_file(&self) -> bool {
        !self.dir
    }
    pub fn is_symlink(&self) -> bool {
        false
    }
}

/// What `metadata` answers.
#[derive(Clone, Debug)]
pub struct Metadata {
    dir: bool,
    len: u64,
    modified: f64,
}

impl Metadata {
    pub fn is_dir(&self) -> bool {
        self.dir
    }
    pub fn is_file(&self) -> bool {
        !self.dir
    }
    pub fn len(&self) -> u64 {
        self.len
    }
    pub fn file_type(&self) -> FileType {
        FileType { dir: self.dir }
    }
    pub fn modified(&self) -> io::Result<SystemTime> {
        Ok(SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(self.modified as u64))
    }
}

fn metadata_of(node: &Node) -> Metadata {
    match node {
        Node::Dir { modified } => Metadata { dir: true, len: 0, modified: *modified },
        Node::File { bytes, modified } => {
            Metadata { dir: false, len: bytes.len() as u64, modified: *modified }
        }
    }
}

pub fn metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    let path = path.as_ref();
    let key = key(path);
    if key == "/" {
        return Ok(Metadata { dir: true, len: 0, modified: 0.0 });
    }
    DISK.with(|disk| disk.borrow().get(&key).map(metadata_of).ok_or_else(|| not_found(path)))
}

pub fn symlink_metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    metadata(path)
}

/// One entry of a folder.
#[derive(Clone, Debug)]
pub struct DirEntry {
    path: PathBuf,
    meta: Metadata,
}

impl DirEntry {
    pub fn path(&self) -> PathBuf {
        self.path.clone()
    }
    pub fn file_name(&self) -> OsString {
        self.path.file_name().unwrap_or_default().to_os_string()
    }
    pub fn file_type(&self) -> io::Result<FileType> {
        Ok(self.meta.file_type())
    }
    pub fn metadata(&self) -> io::Result<Metadata> {
        Ok(self.meta.clone())
    }
}

/// A folder's entries, as `read_dir` returns them.
pub struct ReadDir(std::vec::IntoIter<DirEntry>);

impl Iterator for ReadDir {
    type Item = io::Result<DirEntry>;
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(Ok)
    }
}

pub fn read_dir(path: impl AsRef<Path>) -> io::Result<ReadDir> {
    let path = path.as_ref();
    let key = key(path);
    let prefix = under(&key);
    DISK.with(|disk| {
        let disk = disk.borrow();
        if key != "/" && !matches!(disk.get(&key), Some(Node::Dir { .. })) {
            return Err(not_found(path));
        }
        let entries = disk
            .range(prefix.clone()..)
            .take_while(|(each, _)| each.starts_with(&prefix))
            .filter(|(each, _)| !each[prefix.len()..].contains('/'))
            .map(|(each, node)| DirEntry { path: PathBuf::from(each), meta: metadata_of(node) })
            .collect::<Vec<_>>();
        Ok(ReadDir(entries.into_iter()))
    })
}
