//! Host-side WASI Preview 1 sandboxed `--dir` VFS, `offscript.sources` loader,
//! and `--node-compat` (`node:zlib`, `node:crypto`, `node:fs`) RPC handlers
//! for `HC_HOST_CALL` opcodes `0x0600..=0x06ff`.

use aes::cipher::{
    BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, StreamCipher, block_padding::Pkcs7,
};
use aes_gcm::{AeadInOut, AesGcm, KeyInit as GcmKeyInit, aead::inout::InOutBuf};
use flate2::{Compress, Compression, Crc, Decompress, FlushCompress, FlushDecompress, Status};
use hmac::Mac;
use offscript_unikernel_abi::*;
use sha2::Digest;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::os::unix::fs::{FileExt as _, MetadataExt as _};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

// WASI Preview 1 errnos matching `crates/unikernel-host/src/wasi.rs`.
const ESUCCESS: i32 = 0;
const EACCES: i32 = 2;
const EBADF: i32 = 8;
const EEXIST: i32 = 20;
const EINVAL: i32 = 28;
const EIO: i32 = 29;
const EISDIR: i32 = 31;
const EMFILE: i32 = 33;
const ENOENT: i32 = 44;
const ENOSPC: i32 = 51;
const ENOSYS: i32 = 52;
const ENOTDIR: i32 = 54;
const ENOTEMPTY: i32 = 55;
const EPERM: i32 = 63;
const EXDEV: i32 = 75;
const ENOTCAPABLE: i32 = 76;
const EROFS: i32 = 69;

const FILETYPE_UNKNOWN: u8 = 0;
const FILETYPE_DIRECTORY: u8 = 3;
const FILETYPE_REGULAR_FILE: u8 = 4;
const FILETYPE_SYMBOLIC_LINK: u8 = 7;

const OFLAGS_CREAT: u16 = 1 << 0;
const OFLAGS_DIRECTORY: u16 = 1 << 1;
const OFLAGS_EXCL: u16 = 1 << 2;
const OFLAGS_TRUNC: u16 = 1 << 3;
const FDFLAGS_APPEND: u16 = 1 << 0;

const MAX_HOST_FDS: usize = 128;
const MAX_NODE_ZLIB_CONTEXTS: usize = 256;
const MAX_NODE_CRYPTO_HANDLES: usize = 512;
const MAX_NODE_ZLIB_OUT: usize = (SLOT2_HOST_RESP_LEN as usize) - 64;

// Minimal JSON helpers (zero extra crate dependencies in `crates/unikernel-vmm`).
fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn skip_ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn expect_byte(b: &[u8], i: &mut usize, c: u8) -> Option<()> {
    skip_ws(b, i);
    if *i < b.len() && b[*i] == c {
        *i += 1;
        Some(())
    } else {
        None
    }
}

fn parse_json_str(b: &[u8], i: &mut usize) -> Option<String> {
    skip_ws(b, i);
    if *i >= b.len() || b[*i] != b'"' {
        return None;
    }
    *i += 1;
    let mut out = String::new();
    while *i < b.len() {
        let ch = b[*i];
        *i += 1;
        if ch == b'"' {
            return Some(out);
        }
        if ch == b'\\' {
            if *i >= b.len() {
                return None;
            }
            let esc = b[*i];
            *i += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\x08'),
                b'f' => out.push('\x0c'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    if *i + 4 > b.len() {
                        return None;
                    }
                    let hex = std::str::from_utf8(&b[*i..*i + 4]).ok()?;
                    let code = u32::from_str_radix(hex, 16).ok()?;
                    *i += 4;
                    if let Some(c) = char::from_u32(code) {
                        out.push(c);
                    }
                }
                _ => return None,
            }
        } else if ch < 0x80 {
            out.push(ch as char);
        } else {
            let start = *i - 1;
            let rest = std::str::from_utf8(&b[start..]).ok()?;
            let c = rest.chars().next()?;
            out.push(c);
            *i = start + c.len_utf8();
        }
    }
    None
}

fn parse_json_bool(b: &[u8], i: &mut usize) -> Option<bool> {
    skip_ws(b, i);
    if b[*i..].starts_with(b"true") {
        *i += 4;
        Some(true)
    } else if b[*i..].starts_with(b"false") {
        *i += 5;
        Some(false)
    } else {
        None
    }
}

fn parse_json_u64(b: &[u8], i: &mut usize) -> Option<u64> {
    skip_ws(b, i);
    let start = *i;
    while *i < b.len() && b[*i].is_ascii_digit() {
        *i += 1;
    }
    std::str::from_utf8(&b[start..*i]).ok()?.parse().ok()
}

fn parse_json_opt_usize(b: &[u8], i: &mut usize) -> Option<Option<usize>> {
    skip_ws(b, i);
    if b[*i..].starts_with(b"null") {
        *i += 4;
        Some(None)
    } else {
        Some(Some(parse_json_u64(b, i)? as usize))
    }
}

fn parse_json_str_bool(b: &[u8]) -> Option<(String, bool)> {
    let mut i = 0;
    expect_byte(b, &mut i, b'[')?;
    let s = parse_json_str(b, &mut i)?;
    expect_byte(b, &mut i, b',')?;
    let flag = parse_json_bool(b, &mut i)?;
    expect_byte(b, &mut i, b']')?;
    Some((s, flag))
}

fn parse_json_str_bool_bool(b: &[u8]) -> Option<(String, bool, bool)> {
    let mut i = 0;
    expect_byte(b, &mut i, b'[')?;
    let s = parse_json_str(b, &mut i)?;
    expect_byte(b, &mut i, b',')?;
    let b1 = parse_json_bool(b, &mut i)?;
    expect_byte(b, &mut i, b',')?;
    let b2 = parse_json_bool(b, &mut i)?;
    expect_byte(b, &mut i, b']')?;
    Some((s, b1, b2))
}

fn parse_json_str_str(b: &[u8]) -> Option<(String, String)> {
    let mut i = 0;
    expect_byte(b, &mut i, b'[')?;
    let s1 = parse_json_str(b, &mut i)?;
    expect_byte(b, &mut i, b',')?;
    let s2 = parse_json_str(b, &mut i)?;
    expect_byte(b, &mut i, b']')?;
    Some((s1, s2))
}

/// Per-VM WASI & `--node-compat` host configuration attached before execution.
#[derive(Debug, Clone, Default)]
pub struct WasiConfig {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<String>,
    /// Sandboxed directory mounts: `(guest_path, host_path)`.
    pub preopens: Vec<(String, PathBuf)>,
    /// Like `preopens`, but creating, writing, truncating, renaming,
    /// unlinking or making directories under them fails with `EROFS`
    /// (packaged static assets).
    pub read_only_preopens: Vec<(String, PathBuf)>,
    pub stdin: Vec<u8>,
    /// Registered script sources (`(hash, utf16_units) -> utf8_text`) for
    /// `Function.prototype.toString()` via `offscript:js::script_source`.
    pub script_sources: HashMap<(u64, u32), String>,
}

impl WasiConfig {
    /// Whether this config contains host-side WASI state (`args`, `env`, `cwd`,
    /// `--dir` preopens, or `stdin`) that requires `HOST_CAP_WASI_FS` on the
    /// guest's `ControlPage`. When false, guest WASI calls (`args_*`,
    /// `environ_*`, `/tmp` tmpfs, `fd_prestat_*`, `stdin`) run at 0 `VMEXIT`s.
    #[inline]
    pub fn has_host_data(&self) -> bool {
        !self.args.is_empty()
            || !self.env.is_empty()
            || !self.preopens.is_empty()
            || !self.read_only_preopens.is_empty()
            || !self.stdin.is_empty()
            || self.cwd.is_some()
    }
}

/// Parse the `offscript.sources` custom section from a `.wasm` binary (if present).
pub fn parse_embedded_script_sources(wasm: &[u8]) -> HashMap<(u64, u32), String> {
    fn read_leb128(bytes: &[u8], at: &mut usize) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = *bytes.get(*at)?;
            *at += 1;
            value |= u64::from(byte & 0x7f) << shift;
            if (byte & 0x80) == 0 {
                return Some(value);
            }
        }
        None
    }

    let mut out = HashMap::new();
    if wasm.get(..4) != Some(b"\0asm") || wasm.len() < 8 {
        return out;
    }
    let mut at = 8usize;
    while at < wasm.len() {
        let id = wasm[at];
        at += 1;
        let Some(size) = read_leb128(wasm, &mut at).and_then(|s| usize::try_from(s).ok()) else {
            break;
        };
        let Some(end) = at.checked_add(size).filter(|&e| e <= wasm.len()) else {
            break;
        };
        if id == 0 {
            let sec = &wasm[at..end];
            let mut cur = 0usize;
            if let Some(name_len) = read_leb128(sec, &mut cur).and_then(|s| usize::try_from(s).ok())
                && sec.get(cur..cur.saturating_add(name_len)) == Some(b"offscript.sources")
            {
                let mut payload = &sec[cur + name_len..];
                while payload.len() >= 16 {
                    let hash = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                    let units = u32::from_le_bytes(payload[8..12].try_into().unwrap());
                    let len = u32::from_le_bytes(payload[12..16].try_into().unwrap()) as usize;
                    payload = &payload[16..];
                    if payload.len() < len {
                        break;
                    }
                    if let Ok(text) = std::str::from_utf8(&payload[..len]) {
                        out.insert((hash, units), text.to_owned());
                    }
                    payload = &payload[len..];
                }
            }
        }
        at = end;
    }
    out
}

// ---------------------------------------------------------------------------
// Sandboxed Host Path Resolution & Confinement
// ---------------------------------------------------------------------------

fn io_err_to_wasi(err: &std::io::Error) -> i32 {
    use std::io::ErrorKind;
    match err.kind() {
        ErrorKind::NotFound => ENOENT,
        ErrorKind::PermissionDenied => EACCES,
        ErrorKind::AlreadyExists => EEXIST,
        ErrorKind::InvalidInput => EINVAL,
        ErrorKind::IsADirectory => EISDIR,
        ErrorKind::NotADirectory => ENOTDIR,
        ErrorKind::DirectoryNotEmpty => ENOTEMPTY,
        _ => match err.raw_os_error() {
            Some(libc::ENOENT) => ENOENT,
            Some(libc::EACCES) => EACCES,
            Some(libc::EPERM) => EPERM,
            Some(libc::EEXIST) => EEXIST,
            Some(libc::EISDIR) => EISDIR,
            Some(libc::ENOTDIR) => ENOTDIR,
            Some(libc::ENOTEMPTY) => ENOTEMPTY,
            Some(libc::EINVAL) => EINVAL,
            Some(libc::EXDEV) => EXDEV,
            Some(libc::ENOSPC) => ENOSPC,
            _ => EIO,
        },
    }
}

fn io_err_to_posix(err: &std::io::Error, path: &str) -> (&'static str, String) {
    let code = match io_err_to_wasi(err) {
        ENOENT => "ENOENT",
        EACCES => "EACCES",
        EPERM => "EPERM",
        EEXIST => "EEXIST",
        EISDIR => "EISDIR",
        ENOTDIR => "ENOTDIR",
        ENOTEMPTY => "ENOTEMPTY",
        EINVAL => "EINVAL",
        ENOSPC => "ENOSPC",
        _ => "EIO",
    };
    (code, format!("{code}: {err}, '{path}'"))
}

fn normalize_guest_prefix(raw: &str) -> String {
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        String::from("/")
    } else if trimmed.starts_with('/') {
        trimmed.to_owned()
    } else {
        format!("/{trimmed}")
    }
}

/// Strictly resolve `rel` beneath `base_dir`, enforcing that every traversed
/// component and resolved symlink remains confined within `canonical_root`.
/// Rejects absolute paths, `..` escaping `canonical_root`, and symlink escapes
/// with `Err(ENOTCAPABLE)`.
fn resolve_confined(
    canonical_root: &Path,
    base_dir: &Path,
    rel: &str,
    follow_last: bool,
    allow_missing_leaf: bool,
) -> std::result::Result<PathBuf, i32> {
    if rel.as_bytes().contains(&0) {
        return Err(EINVAL);
    }
    if rel.starts_with('/') {
        return Err(ENOTCAPABLE);
    }

    let mut cur = base_dir.to_path_buf();
    let components: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
    if components.is_empty() {
        return Ok(cur);
    }

    for (idx, seg) in components.iter().enumerate() {
        let is_last = idx + 1 == components.len();
        match *seg {
            "." => continue,
            ".." => {
                if cur == canonical_root {
                    return Err(ENOTCAPABLE);
                }
                if !cur.pop() || !cur.starts_with(canonical_root) {
                    return Err(ENOTCAPABLE);
                }
                continue;
            }
            name => {
                if name.contains('/') {
                    return Err(EINVAL);
                }
                let next = cur.join(name);
                match fs::symlink_metadata(&next) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            if is_last && !follow_last {
                                cur = next;
                                break;
                            }
                            let resolved = fs::canonicalize(&next).map_err(|e| io_err_to_wasi(&e))?;
                            if !resolved.starts_with(canonical_root) {
                                return Err(ENOTCAPABLE);
                            }
                            cur = resolved;
                        } else {
                            // Verify containment via canonical parent + component.
                            if !next.starts_with(canonical_root) {
                                return Err(ENOTCAPABLE);
                            }
                            cur = next;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        if is_last && allow_missing_leaf {
                            // Ensure current parent is canonical and confined.
                            let parent_canon =
                                fs::canonicalize(&cur).map_err(|err| io_err_to_wasi(&err))?;
                            if !parent_canon.starts_with(canonical_root) {
                                return Err(ENOTCAPABLE);
                            }
                            cur = parent_canon.join(name);
                            break;
                        }
                        return Err(ENOENT);
                    }
                    Err(e) => return Err(io_err_to_wasi(&e)),
                }
            }
        }
    }

    if !cur.starts_with(canonical_root) {
        return Err(ENOTCAPABLE);
    }
    Ok(cur)
}

fn encode_metadata_to_filestat(meta: &fs::Metadata) -> [u8; 64] {
    let mut out = [0u8; 64];
    let ft = if meta.file_type().is_dir() {
        FILETYPE_DIRECTORY
    } else if meta.file_type().is_symlink() {
        FILETYPE_SYMBOLIC_LINK
    } else if meta.file_type().is_file() {
        FILETYPE_REGULAR_FILE
    } else {
        FILETYPE_UNKNOWN
    };
    let to_ns = |t: std::io::Result<SystemTime>| -> u64 {
        t.ok()
            .and_then(|st| st.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as u64)
    };
    out[0..8].copy_from_slice(&meta.dev().to_le_bytes());
    out[8..16].copy_from_slice(&meta.ino().to_le_bytes());
    out[16] = ft;
    out[24..32].copy_from_slice(&meta.nlink().to_le_bytes());
    out[32..40].copy_from_slice(&meta.len().to_le_bytes());
    out[40..48].copy_from_slice(&to_ns(meta.accessed()).to_le_bytes());
    out[48..56].copy_from_slice(&to_ns(meta.modified()).to_le_bytes());
    let ctim = (meta.ctime() as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(meta.ctime_nsec().max(0) as u64);
    out[56..64].copy_from_slice(&ctim.to_le_bytes());
    out
}

// ---------------------------------------------------------------------------
// Host Open File Table & Preopen Entries
// ---------------------------------------------------------------------------

struct PreopenRoot {
    host_fd: u32,
    guest_path: String,
    guest_prefix: String,
    canonical_root: PathBuf,
    read_only: bool,
}

enum HostOpenEntry {
    Dir {
        root_idx: usize,
        path: PathBuf,
    },
    File {
        file: File,
        append: bool,
    },
}

// ---------------------------------------------------------------------------
// Host `node:zlib` Streaming & Oneshot Codecs (flate2 + brotli + zstd)
// ---------------------------------------------------------------------------

const ZLIB_ERR_DATA: i32 = 1;
const ZLIB_ERR_LIMIT: i32 = 2;
const ZLIB_ERR_TRUNCATED: i32 = 3;
const ZLIB_ERR_ARGUMENT: i32 = 4;
const ZLIB_ERR_QUOTA: i32 = 5;
const ZLIB_ERR_CLOSED: i32 = 6;
const ZLIB_ERR_BROTLI: i32 = 9;

type BrEnc = brotli::enc::encode::BrotliEncoderStateStruct<brotli::enc::StandardAlloc>;
type BrDec = brotli::BrotliState<
    brotli::HeapAlloc<u8>,
    brotli::HeapAlloc<u32>,
    brotli::HeapAlloc<brotli::HuffmanCode>,
>;

struct BrEncWrap(BrEnc);
impl Drop for BrEncWrap {
    fn drop(&mut self) {
        brotli::enc::encode::BrotliEncoderDestroyInstance(&mut self.0);
    }
}

enum NodeZlibCodec {
    GzipEnc {
        raw: Compress,
        crc: Crc,
        header_done: bool,
        finished: bool,
    },
    DeflateEnc {
        raw: Compress,
        finished: bool,
    },
    GunzipDec {
        buf: Vec<u8>,
        finished: bool,
    },
    InflateDec {
        raw: Decompress,
        finished: bool,
    },
    UnzipDec {
        buf: Vec<u8>,
        finished: bool,
    },
    BrotliEnc {
        enc: Box<BrEncWrap>,
        finished: bool,
    },
    BrotliDec {
        dec: Box<BrDec>,
        finished: bool,
    },
    ZstdEnc {
        level: i32,
        buf: Vec<u8>,
        finished: bool,
    },
    ZstdDec {
        buf: Vec<u8>,
        finished: bool,
    },
}

impl NodeZlibCodec {
    fn new(kind: i32, level: i32, window_bits: i32) -> std::result::Result<Self, (i32, &'static str)> {
        match kind {
            0 => {
                if !(-1..=9).contains(&level) {
                    return Err((ZLIB_ERR_ARGUMENT, "invalid zlib level"));
                }
                let lv = if level < 0 { 6 } else { level as u32 };
                Ok(Self::GzipEnc {
                    raw: Compress::new(Compression::new(lv), false),
                    crc: Crc::new(),
                    header_done: false,
                    finished: false,
                })
            }
            1 => Ok(Self::GunzipDec {
                buf: Vec::new(),
                finished: false,
            }),
            2 | 4 => {
                if !(-1..=9).contains(&level) {
                    return Err((ZLIB_ERR_ARGUMENT, "invalid zlib level"));
                }
                let lv = if level < 0 { 6 } else { level as u32 };
                Ok(Self::DeflateEnc {
                    raw: Compress::new(Compression::new(lv), kind == 2),
                    finished: false,
                })
            }
            3 | 5 => Ok(Self::InflateDec {
                raw: Decompress::new(kind == 3),
                finished: false,
            }),
            6 => Ok(Self::UnzipDec {
                buf: Vec::new(),
                finished: false,
            }),
            7 => {
                let mut enc = BrEnc::new(Default::default());
                enc.params.quality = if level < 0 { 5 } else { level.clamp(0, 11) };
                enc.params.lgwin = if window_bits <= 0 {
                    22
                } else {
                    window_bits.clamp(10, 24)
                };
                Ok(Self::BrotliEnc {
                    enc: Box::new(BrEncWrap(enc)),
                    finished: false,
                })
            }
            8 => Ok(Self::BrotliDec {
                dec: Box::new(BrDec::new_strict(
                    Default::default(),
                    Default::default(),
                    Default::default(),
                )),
                finished: false,
            }),
            9 => Ok(Self::ZstdEnc {
                level: if level == 0 { 3 } else { level.clamp(-131_072, 22) },
                buf: Vec::new(),
                finished: false,
            }),
            10 => Ok(Self::ZstdDec {
                buf: Vec::new(),
                finished: false,
            }),
            _ => Err((ZLIB_ERR_ARGUMENT, "invalid zlib kind")),
        }
    }

    fn push(
        &mut self,
        input: &[u8],
        flush: i32,
        limit: usize,
    ) -> std::result::Result<(Vec<u8>, bool), (i32, &'static str)> {
        let finish = flush == 4;
        let max_cap = limit.min(MAX_NODE_ZLIB_OUT);
        let fl_comp = match flush {
            0 => FlushCompress::None,
            1 | 2 | 5 => FlushCompress::Sync,
            3 => FlushCompress::Full,
            4 => FlushCompress::Finish,
            _ => return Err((ZLIB_ERR_ARGUMENT, "invalid flush value")),
        };
        let fl_decomp = match flush {
            0 => FlushDecompress::None,
            1 | 2 | 3 | 5 => FlushDecompress::Sync,
            4 => FlushDecompress::Finish,
            _ => return Err((ZLIB_ERR_ARGUMENT, "invalid flush value")),
        };
        match self {
            Self::GzipEnc {
                raw,
                crc,
                header_done,
                finished,
            } => {
                if *finished {
                    return Err((ZLIB_ERR_CLOSED, "write after end"));
                }
                let mut out = Vec::new();
                if !*header_done {
                    out.extend_from_slice(&[31, 139, 8, 0, 0, 0, 0, 0, 0, 255]);
                    *header_done = true;
                }
                crc.update(input);
                let mut pos = 0usize;
                let mut chunk = [0u8; 16384];
                loop {
                    let before_in = raw.total_in();
                    let before_out = raw.total_out();
                    let st = raw
                        .compress(&input[pos..], &mut chunk, fl_comp)
                        .map_err(|_| (ZLIB_ERR_DATA, "gzip compress error"))?;
                    let r = (raw.total_in() - before_in) as usize;
                    let w = (raw.total_out() - before_out) as usize;
                    pos += r;
                    if out.len() + w > max_cap {
                        return Err((ZLIB_ERR_LIMIT, "output limit exceeded"));
                    }
                    out.extend_from_slice(&chunk[..w]);
                    if st == Status::StreamEnd {
                        *finished = true;
                        break;
                    }
                    if pos == input.len() && w == 0 && !finish {
                        break;
                    }
                    if r == 0 && w == 0 {
                        break;
                    }
                }
                if finish {
                    if out.len() + 8 > max_cap {
                        return Err((ZLIB_ERR_LIMIT, "output limit exceeded"));
                    }
                    out.extend_from_slice(&crc.sum().to_le_bytes());
                    out.extend_from_slice(&crc.amount().to_le_bytes());
                    *finished = true;
                }
                Ok((out, *finished))
            }
            Self::DeflateEnc { raw, finished } => {
                if *finished {
                    return Err((ZLIB_ERR_CLOSED, "write after end"));
                }
                let mut out = Vec::new();
                let mut pos = 0usize;
                let mut chunk = [0u8; 16384];
                loop {
                    let before_in = raw.total_in();
                    let before_out = raw.total_out();
                    let st = raw
                        .compress(&input[pos..], &mut chunk, fl_comp)
                        .map_err(|_| (ZLIB_ERR_DATA, "deflate error"))?;
                    let r = (raw.total_in() - before_in) as usize;
                    let w = (raw.total_out() - before_out) as usize;
                    pos += r;
                    if out.len() + w > max_cap {
                        return Err((ZLIB_ERR_LIMIT, "output limit exceeded"));
                    }
                    out.extend_from_slice(&chunk[..w]);
                    if st == Status::StreamEnd {
                        *finished = true;
                        break;
                    }
                    if pos == input.len() && w == 0 && !finish {
                        break;
                    }
                    if r == 0 && w == 0 {
                        break;
                    }
                }
                if finish {
                    *finished = true;
                }
                Ok((out, *finished))
            }
            Self::GunzipDec { buf, finished } => {
                if *finished {
                    return Err((ZLIB_ERR_CLOSED, "write after end"));
                }
                buf.extend_from_slice(input);
                if !finish {
                    return Ok((Vec::new(), false));
                }
                *finished = true;
                let mut dec = flate2::read::GzDecoder::new(buf.as_slice());
                let mut out = Vec::new();
                dec.by_ref()
                    .take((max_cap + 1) as u64)
                    .read_to_end(&mut out)
                    .map_err(|_| (ZLIB_ERR_DATA, "incorrect header check"))?;
                if out.len() > max_cap {
                    return Err((ZLIB_ERR_LIMIT, "output limit exceeded"));
                }
                Ok((out, true))
            }
            Self::UnzipDec { buf, finished } => {
                if *finished {
                    return Err((ZLIB_ERR_CLOSED, "write after end"));
                }
                buf.extend_from_slice(input);
                if !finish {
                    return Ok((Vec::new(), false));
                }
                *finished = true;
                let mut out = Vec::new();
                if buf.len() >= 2 && buf[0] == 31 && buf[1] == 139 {
                    let mut dec = flate2::read::GzDecoder::new(buf.as_slice());
                    dec.by_ref()
                        .take((max_cap + 1) as u64)
                        .read_to_end(&mut out)
                        .map_err(|_| (ZLIB_ERR_DATA, "invalid gzip stream"))?;
                } else {
                    let mut dec = flate2::read::ZlibDecoder::new(buf.as_slice());
                    dec.by_ref()
                        .take((max_cap + 1) as u64)
                        .read_to_end(&mut out)
                        .map_err(|_| (ZLIB_ERR_DATA, "invalid zlib stream"))?;
                }
                if out.len() > max_cap {
                    return Err((ZLIB_ERR_LIMIT, "output limit exceeded"));
                }
                Ok((out, true))
            }
            Self::InflateDec { raw, finished } => {
                if *finished {
                    return Err((ZLIB_ERR_CLOSED, "write after end"));
                }
                let mut out = Vec::new();
                let mut pos = 0usize;
                let mut chunk = [0u8; 16384];
                loop {
                    let before_in = raw.total_in();
                    let before_out = raw.total_out();
                    let st = raw
                        .decompress(&input[pos..], &mut chunk, fl_decomp)
                        .map_err(|_| (ZLIB_ERR_DATA, "inflate data error"))?;
                    let r = (raw.total_in() - before_in) as usize;
                    let w = (raw.total_out() - before_out) as usize;
                    pos += r;
                    if out.len() + w > max_cap {
                        return Err((ZLIB_ERR_LIMIT, "output limit exceeded"));
                    }
                    out.extend_from_slice(&chunk[..w]);
                    if st == Status::StreamEnd {
                        *finished = true;
                        break;
                    }
                    if pos == input.len() && w == 0 {
                        break;
                    }
                    if r == 0 && w == 0 {
                        break;
                    }
                }
                if finish && !*finished {
                    return Err((ZLIB_ERR_TRUNCATED, "unexpected end of file"));
                }
                Ok((out, *finished))
            }
            Self::BrotliEnc { enc, finished } => {
                use brotli::enc::encode::BrotliEncoderOperation;
                if *finished {
                    return Err((ZLIB_ERR_CLOSED, "write after end"));
                }
                let op = if finish {
                    BrotliEncoderOperation::BROTLI_OPERATION_FINISH
                } else if flush != 0 {
                    BrotliEncoderOperation::BROTLI_OPERATION_FLUSH
                } else {
                    BrotliEncoderOperation::BROTLI_OPERATION_PROCESS
                };
                let mut out = Vec::new();
                let mut left = input.len();
                let mut in_off = 0usize;
                let mut chunk = [0u8; 16384];
                loop {
                    let mut room = chunk.len();
                    let mut out_off = 0usize;
                    let ok = enc.0.compress_stream(
                        op,
                        &mut left,
                        input,
                        &mut in_off,
                        &mut room,
                        &mut chunk,
                        &mut out_off,
                        &mut None,
                        &mut |_, _, _, _| {},
                    );
                    if !ok {
                        return Err((ZLIB_ERR_BROTLI, "brotli encode failed"));
                    }
                    if out.len() + out_off > max_cap {
                        return Err((ZLIB_ERR_LIMIT, "output limit exceeded"));
                    }
                    out.extend_from_slice(&chunk[..out_off]);
                    let more = enc.0.has_more_output() || left > 0 || (finish && !enc.0.is_finished());
                    if !more {
                        break;
                    }
                }
                if finish {
                    *finished = true;
                }
                Ok((out, *finished))
            }
            Self::BrotliDec { dec, finished } => {
                if *finished {
                    return Err((ZLIB_ERR_CLOSED, "write after end"));
                }
                let mut out = Vec::new();
                let mut left = input.len();
                let mut in_off = 0usize;
                let mut total = 0usize;
                let mut chunk = [0u8; 16384];
                loop {
                    let mut room = chunk.len();
                    let mut out_off = 0usize;
                    let res = brotli::BrotliDecompressStream(
                        &mut left,
                        &mut in_off,
                        input,
                        &mut room,
                        &mut out_off,
                        &mut chunk,
                        &mut total,
                        dec,
                    );
                    if out.len() + out_off > max_cap {
                        return Err((ZLIB_ERR_LIMIT, "output limit exceeded"));
                    }
                    out.extend_from_slice(&chunk[..out_off]);
                    match res {
                        brotli::BrotliResult::ResultSuccess => {
                            *finished = true;
                            break;
                        }
                        brotli::BrotliResult::ResultFailure => {
                            return Err((ZLIB_ERR_BROTLI, "brotli decode failed"));
                        }
                        brotli::BrotliResult::NeedsMoreInput => {
                            if finish {
                                return Err((ZLIB_ERR_TRUNCATED, "unexpected end of file"));
                            }
                            break;
                        }
                        brotli::BrotliResult::NeedsMoreOutput => continue,
                    }
                }
                Ok((out, *finished))
            }
            Self::ZstdEnc {
                level,
                buf,
                finished,
            } => {
                if *finished {
                    return Err((ZLIB_ERR_CLOSED, "write after end"));
                }
                buf.extend_from_slice(input);
                if !finish {
                    return Ok((Vec::new(), false));
                }
                *finished = true;
                let out = zstd::bulk::compress(buf, *level)
                    .map_err(|_| (ZLIB_ERR_DATA, "zstd compress failed"))?;
                if out.len() > max_cap {
                    return Err((ZLIB_ERR_LIMIT, "output limit exceeded"));
                }
                Ok((out, true))
            }
            Self::ZstdDec { buf, finished } => {
                if *finished {
                    return Err((ZLIB_ERR_CLOSED, "write after end"));
                }
                buf.extend_from_slice(input);
                if !finish {
                    return Ok((Vec::new(), false));
                }
                *finished = true;
                let out = zstd::bulk::decompress(buf, max_cap)
                    .map_err(|_| (ZLIB_ERR_DATA, "zstd decompress failed"))?;
                Ok((out, true))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Host `node:crypto` Handle State (pure Rust over existing VMM crypto crates)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum HashAlg {
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

impl HashAlg {
    fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "sha1" | "sha-1" => Some(Self::Sha1),
            "sha224" | "sha-224" => Some(Self::Sha224),
            "sha256" | "sha-256" => Some(Self::Sha256),
            "sha384" | "sha-384" => Some(Self::Sha384),
            "sha512" | "sha-512" => Some(Self::Sha512),
            _ => None,
        }
    }
}

#[derive(Clone)]
enum NodeHash {
    Sha1(sha1::Sha1),
    Sha224(sha2::Sha224),
    Sha256(sha2::Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
}

impl NodeHash {
    fn new(alg: HashAlg) -> Self {
        match alg {
            HashAlg::Sha1 => Self::Sha1(sha1::Sha1::new()),
            HashAlg::Sha224 => Self::Sha224(sha2::Sha224::new()),
            HashAlg::Sha256 => Self::Sha256(sha2::Sha256::new()),
            HashAlg::Sha384 => Self::Sha384(sha2::Sha384::new()),
            HashAlg::Sha512 => Self::Sha512(sha2::Sha512::new()),
        }
    }
    fn update(&mut self, data: &[u8]) {
        match self {
            Self::Sha1(h) => h.update(data),
            Self::Sha224(h) => h.update(data),
            Self::Sha256(h) => h.update(data),
            Self::Sha384(h) => h.update(data),
            Self::Sha512(h) => h.update(data),
        }
    }
    fn finalize(self) -> Vec<u8> {
        match self {
            Self::Sha1(h) => h.finalize().to_vec(),
            Self::Sha224(h) => h.finalize().to_vec(),
            Self::Sha256(h) => h.finalize().to_vec(),
            Self::Sha384(h) => h.finalize().to_vec(),
            Self::Sha512(h) => h.finalize().to_vec(),
        }
    }
}

enum NodeHmac {
    Sha1(hmac::Hmac<sha1::Sha1>),
    Sha224(hmac::Hmac<sha2::Sha224>),
    Sha256(hmac::Hmac<sha2::Sha256>),
    Sha384(hmac::Hmac<sha2::Sha384>),
    Sha512(hmac::Hmac<sha2::Sha512>),
}

impl NodeHmac {
    fn new(alg: HashAlg, key: &[u8]) -> Option<Self> {
        Some(match alg {
            HashAlg::Sha1 => Self::Sha1(hmac::Hmac::new_from_slice(key).ok()?),
            HashAlg::Sha224 => Self::Sha224(hmac::Hmac::new_from_slice(key).ok()?),
            HashAlg::Sha256 => Self::Sha256(hmac::Hmac::new_from_slice(key).ok()?),
            HashAlg::Sha384 => Self::Sha384(hmac::Hmac::new_from_slice(key).ok()?),
            HashAlg::Sha512 => Self::Sha512(hmac::Hmac::new_from_slice(key).ok()?),
        })
    }
    fn update(&mut self, data: &[u8]) {
        match self {
            Self::Sha1(h) => h.update(data),
            Self::Sha224(h) => h.update(data),
            Self::Sha256(h) => h.update(data),
            Self::Sha384(h) => h.update(data),
            Self::Sha512(h) => h.update(data),
        }
    }
    fn finalize(self) -> Vec<u8> {
        match self {
            Self::Sha1(h) => h.finalize().into_bytes().to_vec(),
            Self::Sha224(h) => h.finalize().into_bytes().to_vec(),
            Self::Sha256(h) => h.finalize().into_bytes().to_vec(),
            Self::Sha384(h) => h.finalize().into_bytes().to_vec(),
            Self::Sha512(h) => h.finalize().into_bytes().to_vec(),
        }
    }
}

#[derive(Clone, Copy)]
enum CipherMode {
    Gcm,
    Cbc,
    Ctr,
}

struct NodeCipher {
    mode: CipherMode,
    encrypt: bool,
    key: Zeroizing<Vec<u8>>,
    iv: Vec<u8>,
    aad: Vec<u8>,
    tag: Option<Vec<u8>>,
    tag_len: usize,
    buf: Vec<u8>,
    computed_tag: Option<Vec<u8>>,
}

enum NodeCryptoObj {
    Hash(NodeHash),
    Hmac(NodeHmac),
    Cipher(NodeCipher),
    SecretKey(Zeroizing<Vec<u8>>),
}

// ---------------------------------------------------------------------------
// Per-VM WASI + Node Host State
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct WasiHostState {
    config: WasiConfig,
    stdin_pos: usize,
    preopen_roots: Vec<PreopenRoot>,
    preopens_built: bool,
    open_files: BTreeMap<u32, HostOpenEntry>,
    next_fd: u32,
    node_zlib: BTreeMap<u32, (NodeZlibCodec, usize)>,
    next_zlib_id: u32,
    node_crypto: BTreeMap<u32, NodeCryptoObj>,
    next_crypto_id: u32,
}

impl WasiHostState {
    pub fn set_config(&mut self, config: WasiConfig) {
        self.clear_state_only();
        self.config = config;
    }

    pub fn open_fd_count(&self) -> usize {
        self.open_files.len()
    }

    #[inline]
    pub fn has_host_data(&self) -> bool {
        self.config.has_host_data()
    }

    /// Close all open OS file descriptors, drop all zlib/crypto handles, and
    /// scrub all per-tenant WASI config/stdin/sources for 0 cross-tenant leakage.
    pub fn clear_state_only(&mut self) {
        self.open_files.clear();
        self.preopen_roots.clear();
        self.preopens_built = false;
        self.next_fd = 0;
        self.stdin_pos = 0;
        self.node_zlib.clear();
        self.next_zlib_id = 0;
        self.node_crypto.clear();
        self.next_crypto_id = 0;
        self.config = WasiConfig::default();
    }

    fn ensure_preopens(&mut self) {
        if self.preopens_built {
            return;
        }
        self.preopens_built = true;
        let writable = self.config.preopens.iter().map(|(g, h)| (g.clone(), h.clone(), false));
        let read_only = self.config.read_only_preopens.iter().map(|(g, h)| (g.clone(), h.clone(), true));
        let preopens: Vec<_> = writable.chain(read_only).collect();
        for (guest_path, host_path, read_only) in preopens {
            let Ok(canonical_root) = fs::canonicalize(&host_path) else {
                continue;
            };
            if !canonical_root.is_dir() {
                continue;
            }
            let root_idx = self.preopen_roots.len();
            self.next_fd = self.next_fd.wrapping_add(1).max(1);
            let host_fd = self.next_fd;
            let guest_prefix = normalize_guest_prefix(&guest_path);
            self.preopen_roots.push(PreopenRoot {
                host_fd,
                guest_path,
                guest_prefix,
                canonical_root: canonical_root.clone(),
                read_only,
            });
            self.open_files.insert(
                host_fd,
                HostOpenEntry::Dir {
                    root_idx,
                    path: canonical_root,
                },
            );
        }
    }

    fn alloc_host_fd(&mut self, entry: HostOpenEntry) -> std::result::Result<u32, i32> {
        if self.open_files.len() >= MAX_HOST_FDS {
            return Err(EMFILE);
        }
        loop {
            self.next_fd = self.next_fd.wrapping_add(1).max(1);
            if !self.open_files.contains_key(&self.next_fd) {
                self.open_files.insert(self.next_fd, entry);
                return Ok(self.next_fd);
            }
        }
    }

    fn resolve_dir_entry(&self, dir_fd: u32) -> std::result::Result<(usize, &Path, &Path), i32> {
        match self.open_files.get(&dir_fd) {
            Some(HostOpenEntry::Dir { root_idx, path }) => {
                let root = self.preopen_roots.get(*root_idx).ok_or(EBADF)?;
                Ok((*root_idx, root.canonical_root.as_path(), path.as_path()))
            }
            Some(HostOpenEntry::File { .. }) => Err(ENOTDIR),
            None => Err(EBADF),
        }
    }

    /// [`Self::resolve_dir_entry`] for an operation that modifies the tree:
    /// `EROFS` under a read-only preopen.
    fn resolve_dir_entry_mut(&self, dir_fd: u32) -> std::result::Result<(usize, &Path, &Path), i32> {
        let entry = self.resolve_dir_entry(dir_fd)?;
        if self.preopen_roots[entry.0].read_only {
            return Err(EROFS);
        }
        Ok(entry)
    }

    /// [`Self::resolve_virtual_to_host`] for a `node:fs` call that modifies
    /// the tree: `EROFS` under a read-only preopen.
    fn resolve_virtual_to_host_mut(
        &mut self,
        raw_path: &str,
        follow_last: bool,
        allow_missing_leaf: bool,
    ) -> std::result::Result<(PathBuf, String), (&'static str, String)> {
        let (root_idx, host, norm) = self.resolve_virtual_in_root(raw_path, follow_last, allow_missing_leaf)?;
        if self.preopen_roots[root_idx].read_only {
            return Err(("EROFS", format!("EROFS: read-only file system, '{norm}'")));
        }
        Ok((host, norm))
    }

    fn resolve_virtual_to_host(
        &mut self,
        raw_path: &str,
        follow_last: bool,
        allow_missing_leaf: bool,
    ) -> std::result::Result<(PathBuf, String), (&'static str, String)> {
        self.resolve_virtual_in_root(raw_path, follow_last, allow_missing_leaf).map(|(_, host, norm)| (host, norm))
    }

    /// `(preopen root index, host path, normalized guest path)`.
    fn resolve_virtual_in_root(
        &mut self,
        raw_path: &str,
        follow_last: bool,
        allow_missing_leaf: bool,
    ) -> std::result::Result<(usize, PathBuf, String), (&'static str, String)> {
        self.ensure_preopens();
        if raw_path.is_empty() {
            return Err(("ENOENT", String::from("ENOENT: no such file or directory, ''")));
        }
        if raw_path.as_bytes().contains(&0) {
            return Err(("EINVAL", String::from("EINVAL: null byte in path")));
        }
        // Normalize virtual POSIX path (collapsing . and ..).
        let mut parts: Vec<&str> = Vec::new();
        for seg in raw_path.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                s => parts.push(s),
            }
        }
        let norm = if parts.is_empty() {
            String::from("/")
        } else {
            format!("/{}", parts.join("/"))
        };

        // Longest matching preopen guest_prefix.
        let mut best: Option<(usize, &str)> = None;
        for (idx, root) in self.preopen_roots.iter().enumerate() {
            let gp = root.guest_prefix.as_str();
            let rel_opt = if gp == "/" {
                Some(norm.trim_start_matches('/'))
            } else if norm == gp {
                Some("")
            } else {
                norm.strip_prefix(gp).and_then(|r| r.strip_prefix('/'))
            };
            if let Some(rel) = rel_opt {
                if best.is_none_or(|(bidx, _)| gp.len() > self.preopen_roots[bidx].guest_prefix.len())
                {
                    best = Some((idx, rel));
                }
            }
        }
        let Some((root_idx, rel)) = best else {
            return Err(("EACCES", format!("EACCES: permission denied, '{norm}'")));
        };
        let canon_root = self.preopen_roots[root_idx].canonical_root.clone();
        match resolve_confined(&canon_root, &canon_root, rel, follow_last, allow_missing_leaf) {
            Ok(host_path) => Ok((root_idx, host_path, norm)),
            Err(ENOENT) => Err(("ENOENT", format!("ENOENT: no such file or directory, '{norm}'"))),
            Err(ENOTDIR) => Err(("ENOTDIR", format!("ENOTDIR: not a directory, '{norm}'"))),
            Err(EISDIR) => Err(("EISDIR", format!("EISDIR: illegal operation on a directory, '{norm}'"))),
            Err(_) => Err(("EACCES", format!("EACCES: permission denied, '{norm}'"))),
        }
    }

    pub fn dispatch(&mut self, req: &HostCallRequest, req_bytes: &[u8]) -> (HostCallResponse, Vec<u8>) {
        match req.op {
            HOST_OP_WASI_GET_ARGS => {
                let mut out = Vec::new();
                out.extend_from_slice(&(self.config.args.len() as u32).to_le_bytes());
                for a in &self.config.args {
                    let b = a.as_bytes();
                    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
                    out.extend_from_slice(b);
                }
                (
                    HostCallResponse {
                        status: 0,
                        out0: self.config.args.len() as u64,
                        ..Default::default()
                    },
                    out,
                )
            }
            HOST_OP_WASI_GET_ENVIRON => {
                let mut out = Vec::new();
                out.extend_from_slice(&(self.config.env.len() as u32).to_le_bytes());
                for (k, v) in &self.config.env {
                    let s = format!("{k}={v}");
                    let b = s.as_bytes();
                    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
                    out.extend_from_slice(b);
                }
                (
                    HostCallResponse {
                        status: 0,
                        out0: self.config.env.len() as u64,
                        ..Default::default()
                    },
                    out,
                )
            }
            HOST_OP_WASI_STDIN_READ => {
                let want = (req.arg0 as usize).min(512 << 10);
                let avail = self.config.stdin.len().saturating_sub(self.stdin_pos);
                let take = want.min(avail);
                let slice = self.config.stdin[self.stdin_pos..self.stdin_pos + take].to_vec();
                self.stdin_pos += take;
                (
                    HostCallResponse {
                        status: 0,
                        out0: take as u64,
                        ..Default::default()
                    },
                    slice,
                )
            }
            HOST_OP_WASI_GET_PREOPENS => {
                self.ensure_preopens();
                let mut out = Vec::new();
                out.extend_from_slice(&(self.preopen_roots.len() as u32).to_le_bytes());
                for root in &self.preopen_roots {
                    out.extend_from_slice(&root.host_fd.to_le_bytes());
                    let b = root.guest_path.as_bytes();
                    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
                    out.extend_from_slice(b);
                }
                (HostCallResponse { status: 0, ..Default::default() }, out)
            }
            HOST_OP_WASI_OPEN => self.handle_wasi_open(req, req_bytes),
            HOST_OP_WASI_CLOSE => {
                let hfd = req.arg0 as u32;
                // Keep preopen root descriptors open until VM reset.
                if !self.preopen_roots.iter().any(|r| r.host_fd == hfd) {
                    self.open_files.remove(&hfd);
                }
                (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new())
            }
            HOST_OP_WASI_READ => self.handle_wasi_read(req, false),
            HOST_OP_WASI_PREAD => self.handle_wasi_read(req, true),
            HOST_OP_WASI_WRITE => self.handle_wasi_write(req, req_bytes, false),
            HOST_OP_WASI_PWRITE => self.handle_wasi_write(req, req_bytes, true),
            HOST_OP_WASI_SEEK => self.handle_wasi_seek(req),
            HOST_OP_WASI_TELL => self.handle_wasi_tell(req),
            HOST_OP_WASI_FD_FILESTAT_GET => self.handle_wasi_fd_filestat_get(req),
            HOST_OP_WASI_FD_FILESTAT_SET_SIZE => self.handle_wasi_fd_set_size(req),
            HOST_OP_WASI_FD_FILESTAT_SET_TIMES => {
                (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new())
            }
            HOST_OP_WASI_PATH_FILESTAT_GET => self.handle_wasi_path_filestat_get(req, req_bytes),
            HOST_OP_WASI_PATH_FILESTAT_SET_TIMES => {
                (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new())
            }
            HOST_OP_WASI_PATH_CREATE_DIR => self.handle_wasi_path_mkdir(req, req_bytes),
            HOST_OP_WASI_PATH_REMOVE_DIR => self.handle_wasi_path_rmdir(req, req_bytes),
            HOST_OP_WASI_PATH_UNLINK => self.handle_wasi_path_unlink(req, req_bytes),
            HOST_OP_WASI_PATH_RENAME => self.handle_wasi_path_rename(req, req_bytes),
            HOST_OP_WASI_PATH_READLINK => self.handle_wasi_path_readlink(req, req_bytes),
            HOST_OP_WASI_PATH_SYMLINK => self.handle_wasi_path_symlink(req, req_bytes),
            HOST_OP_WASI_FD_READDIR => self.handle_wasi_fd_readdir(req),
            HOST_OP_WASI_FD_SYNC => self.handle_wasi_fd_sync(req),
            HOST_OP_WASI_FD_ALLOCATE => self.handle_wasi_fd_allocate(req),
            HOST_OP_WASI_FD_FDSTAT_SET_FLAGS => {
                if let Some(HostOpenEntry::File { append, .. }) =
                    self.open_files.get_mut(&(req.arg0 as u32))
                {
                    *append = ((req.arg1 as u16) & FDFLAGS_APPEND) != 0;
                    (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new())
                } else {
                    (HostCallResponse { status: EBADF, ..Default::default() }, Vec::new())
                }
            }
            HOST_OP_SCRIPT_SOURCE => self.handle_script_source(req),
            HOST_OP_NODE_GET_CWD => match &self.config.cwd {
                Some(c) => (
                    HostCallResponse {
                        status: c.len() as i32,
                        ..Default::default()
                    },
                    c.as_bytes().to_vec(),
                ),
                None => (HostCallResponse { status: -1, ..Default::default() }, Vec::new()),
            },
            HOST_OP_NODE_ZLIB_ONESHOT => self.handle_node_zlib_oneshot(req, req_bytes),
            HOST_OP_NODE_ZLIB_CREATE => self.handle_node_zlib_create(req),
            HOST_OP_NODE_ZLIB_PUSH => self.handle_node_zlib_push(req, req_bytes),
            HOST_OP_NODE_ZLIB_CLOSE => {
                self.node_zlib.remove(&(req.arg0 as u32));
                (HostCallResponse { status: 0, ..Default::default() }, Vec::new())
            }
            HOST_OP_NODE_CRYPTO_CALL => self.handle_node_crypto_call(req, req_bytes),
            HOST_OP_NODE_CRYPTO_DROP => {
                self.node_crypto.remove(&(req.arg0 as u32));
                (HostCallResponse { status: 0, ..Default::default() }, Vec::new())
            }
            HOST_OP_NODE_FS_CALL => self.handle_node_fs_call(req, req_bytes),
            _ => (HostCallResponse { status: -ENOSYS, ..Default::default() }, Vec::new()),
        }
    }

    // -----------------------------------------------------------------------
    // WASI Preopen Filesystem Handlers
    // -----------------------------------------------------------------------

    fn handle_wasi_open(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        self.ensure_preopens();
        let Ok(rel) = std::str::from_utf8(req_bytes) else {
            return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new());
        };
        let oflags = (req.arg1 & 0xffff) as u16;
        let fdflags = ((req.arg1 >> 16) & 0xffff) as u16;
        let dirflags = ((req.arg1 >> 32) & 0xffff_ffff) as u32;
        let follow = (dirflags & 1) != 0;
        let creat = (oflags & OFLAGS_CREAT) != 0;
        let want_dir = (oflags & OFLAGS_DIRECTORY) != 0;
        let excl = (oflags & OFLAGS_EXCL) != 0;
        let trunc = (oflags & OFLAGS_TRUNC) != 0;
        let append = (fdflags & FDFLAGS_APPEND) != 0;

        let (root_idx, target) = match self.resolve_dir_entry(req.arg0 as u32) {
            Ok((ridx, root, base)) => match resolve_confined(root, base, rel, follow, creat) {
                Ok(p) => (ridx, p),
                Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
            },
            Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
        };

        // Never open an unfollowed symlink (WASI O_NOFOLLOW + sandbox escape guard).
        if fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_symlink()) {
            let root = &self.preopen_roots[root_idx].canonical_root;
            let escapes = fs::canonicalize(&target).map_or(true, |c| !c.starts_with(root));
            let err = if escapes { ENOTCAPABLE } else { 32 /* ELOOP */ };
            return (HostCallResponse { status: err, ..Default::default() }, Vec::new());
        }

        if want_dir || target.is_dir() {
            if !target.is_dir() {
                return (HostCallResponse { status: ENOTDIR, ..Default::default() }, Vec::new());
            }
            if trunc {
                return (HostCallResponse { status: EISDIR, ..Default::default() }, Vec::new());
            }
            match self.alloc_host_fd(HostOpenEntry::Dir {
                root_idx,
                path: target,
            }) {
                Ok(hfd) => (
                    HostCallResponse {
                        status: ESUCCESS,
                        out0: u64::from(hfd),
                        out1: u64::from(FILETYPE_DIRECTORY),
                        ..Default::default()
                    },
                    Vec::new(),
                ),
                Err(e) => (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
            }
        } else {
            let mut opts = OpenOptions::new();
            opts.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                opts.custom_flags(libc::O_NOFOLLOW);
            }
            let read_only = self.preopen_roots[root_idx].read_only;
            if read_only && (creat || trunc || append) {
                return (HostCallResponse { status: EROFS, ..Default::default() }, Vec::new());
            }
            // Write rights under a read-only preopen open the file read-only;
            // writes through the descriptor then fail (`EBADF`).
            let want_write = !read_only && (creat || trunc || append || (req.arg2 & (1 << 6)) != 0);
            if want_write {
                opts.write(true);
            }
            if creat {
                opts.create(true);
            }
            if excl && creat {
                opts.create_new(true);
            }
            if trunc {
                opts.truncate(true);
            }
            if append {
                opts.append(true);
            }
            let file = match opts.open(&target) {
                Ok(f) => f,
                Err(_) if want_write && !creat && !trunc && !append => {
                    // Fallback to read-only if caller requested broad rights on RO file.
                    let mut ro = OpenOptions::new();
                    ro.read(true);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::OpenOptionsExt as _;
                        ro.custom_flags(libc::O_NOFOLLOW);
                    }
                    match ro.open(&target) {
                        Ok(f) => f,
                        Err(e) => {
                            return (
                                HostCallResponse {
                                    status: io_err_to_wasi(&e),
                                    ..Default::default()
                                },
                                Vec::new(),
                            );
                        }
                    }
                }
                Err(e) => {
                    return (
                        HostCallResponse {
                            status: io_err_to_wasi(&e),
                            ..Default::default()
                        },
                        Vec::new(),
                    );
                }
            };
            match self.alloc_host_fd(HostOpenEntry::File { file, append }) {
                Ok(hfd) => (
                    HostCallResponse {
                        status: ESUCCESS,
                        out0: u64::from(hfd),
                        out1: u64::from(FILETYPE_REGULAR_FILE),
                        ..Default::default()
                    },
                    Vec::new(),
                ),
                Err(e) => (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
            }
        }
    }

    fn handle_wasi_read(&mut self, req: &HostCallRequest, is_pread: bool) -> (HostCallResponse, Vec<u8>) {
        let want = (req.arg1 as usize).min(512 << 10);
        let Some(HostOpenEntry::File { file, .. }) = self.open_files.get_mut(&(req.arg0 as u32))
        else {
            return (HostCallResponse { status: EBADF, ..Default::default() }, Vec::new());
        };
        let mut buf = vec![0u8; want];
        let res = if is_pread {
            file.read_at(&mut buf, req.arg2)
        } else {
            file.read(&mut buf)
        };
        match res {
            Ok(n) => {
                buf.truncate(n);
                (
                    HostCallResponse {
                        status: ESUCCESS,
                        out0: n as u64,
                        ..Default::default()
                    },
                    buf,
                )
            }
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_write(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
        is_pwrite: bool,
    ) -> (HostCallResponse, Vec<u8>) {
        let Some(HostOpenEntry::File { file, .. }) = self.open_files.get_mut(&(req.arg0 as u32))
        else {
            return (HostCallResponse { status: EBADF, ..Default::default() }, Vec::new());
        };
        let res = if is_pwrite {
            file.write_at(req_bytes, req.arg1)
        } else {
            file.write(req_bytes)
        };
        match res {
            Ok(n) => (
                HostCallResponse {
                    status: ESUCCESS,
                    out0: n as u64,
                    ..Default::default()
                },
                Vec::new(),
            ),
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_seek(&mut self, req: &HostCallRequest) -> (HostCallResponse, Vec<u8>) {
        let Some(HostOpenEntry::File { file, .. }) = self.open_files.get_mut(&(req.arg0 as u32))
        else {
            return (HostCallResponse { status: EBADF, ..Default::default() }, Vec::new());
        };
        let off = req.arg1 as i64;
        let seek_from = match req.arg2 {
            0 => match u64::try_from(off) {
                Ok(u) => SeekFrom::Start(u),
                Err(_) => return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new()),
            },
            1 => SeekFrom::Current(off),
            2 => SeekFrom::End(off),
            _ => return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new()),
        };
        match file.seek(seek_from) {
            Ok(pos) => (
                HostCallResponse {
                    status: ESUCCESS,
                    out0: pos,
                    ..Default::default()
                },
                Vec::new(),
            ),
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_tell(&mut self, req: &HostCallRequest) -> (HostCallResponse, Vec<u8>) {
        let Some(HostOpenEntry::File { file, .. }) = self.open_files.get_mut(&(req.arg0 as u32))
        else {
            return (HostCallResponse { status: EBADF, ..Default::default() }, Vec::new());
        };
        match file.stream_position() {
            Ok(pos) => (
                HostCallResponse {
                    status: ESUCCESS,
                    out0: pos,
                    ..Default::default()
                },
                Vec::new(),
            ),
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_fd_filestat_get(&self, req: &HostCallRequest) -> (HostCallResponse, Vec<u8>) {
        let meta = match self.open_files.get(&(req.arg0 as u32)) {
            Some(HostOpenEntry::File { file, .. }) => file.metadata(),
            Some(HostOpenEntry::Dir { path, .. }) => fs::metadata(path),
            None => return (HostCallResponse { status: EBADF, ..Default::default() }, Vec::new()),
        };
        match meta {
            Ok(m) => (
                HostCallResponse {
                    status: ESUCCESS,
                    ..Default::default()
                },
                encode_metadata_to_filestat(&m).to_vec(),
            ),
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_fd_set_size(&mut self, req: &HostCallRequest) -> (HostCallResponse, Vec<u8>) {
        let Some(HostOpenEntry::File { file, .. }) = self.open_files.get_mut(&(req.arg0 as u32))
        else {
            return (HostCallResponse { status: EBADF, ..Default::default() }, Vec::new());
        };
        match file.set_len(req.arg1) {
            Ok(()) => (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new()),
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_path_filestat_get(
        &self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        let Ok(rel) = std::str::from_utf8(req_bytes) else {
            return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new());
        };
        let follow = (req.arg1 & 1) != 0;
        let target = match self.resolve_dir_entry(req.arg0 as u32) {
            Ok((_, root, base)) => match resolve_confined(root, base, rel, follow, false) {
                Ok(p) => p,
                Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
            },
            Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
        };
        let meta = if follow {
            fs::metadata(&target)
        } else {
            fs::symlink_metadata(&target)
        };
        match meta {
            Ok(m) => (
                HostCallResponse {
                    status: ESUCCESS,
                    ..Default::default()
                },
                encode_metadata_to_filestat(&m).to_vec(),
            ),
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_path_mkdir(
        &self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        let Ok(rel) = std::str::from_utf8(req_bytes) else {
            return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new());
        };
        let target = match self.resolve_dir_entry_mut(req.arg0 as u32) {
            Ok((_, root, base)) => match resolve_confined(root, base, rel, false, true) {
                Ok(p) => p,
                Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
            },
            Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
        };
        match fs::create_dir(&target) {
            Ok(()) => (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new()),
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_path_rmdir(
        &self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        let Ok(rel) = std::str::from_utf8(req_bytes) else {
            return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new());
        };
        let (root, target) = match self.resolve_dir_entry_mut(req.arg0 as u32) {
            Ok((_, root, base)) => match resolve_confined(root, base, rel, false, false) {
                Ok(p) => (root, p),
                Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
            },
            Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
        };
        if target == root {
            return (HostCallResponse { status: EPERM, ..Default::default() }, Vec::new());
        }
        match fs::remove_dir(&target) {
            Ok(()) => (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new()),
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_path_unlink(
        &self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        let Ok(rel) = std::str::from_utf8(req_bytes) else {
            return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new());
        };
        let target = match self.resolve_dir_entry_mut(req.arg0 as u32) {
            Ok((_, root, base)) => match resolve_confined(root, base, rel, false, false) {
                Ok(p) => p,
                Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
            },
            Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
        };
        match fs::remove_file(&target) {
            Ok(()) => (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new()),
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_path_rename(
        &self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        if req_bytes.len() < 4 {
            return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new());
        }
        let old_len = u32::from_le_bytes(req_bytes[0..4].try_into().unwrap()) as usize;
        if 4 + old_len > req_bytes.len() {
            return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new());
        }
        let (Ok(old_rel), Ok(new_rel)) = (
            std::str::from_utf8(&req_bytes[4..4 + old_len]),
            std::str::from_utf8(&req_bytes[4 + old_len..]),
        ) else {
            return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new());
        };
        let old_p = match self.resolve_dir_entry_mut(req.arg0 as u32) {
            Ok((_, root, base)) => match resolve_confined(root, base, old_rel, false, false) {
                Ok(p) => p,
                Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
            },
            Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
        };
        let new_p = match self.resolve_dir_entry_mut(req.arg1 as u32) {
            Ok((_, root, base)) => match resolve_confined(root, base, new_rel, false, true) {
                Ok(p) => p,
                Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
            },
            Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
        };
        match fs::rename(&old_p, &new_p) {
            Ok(()) => (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new()),
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_path_readlink(
        &self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        let Ok(rel) = std::str::from_utf8(req_bytes) else {
            return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new());
        };
        let target = match self.resolve_dir_entry(req.arg0 as u32) {
            Ok((_, root, base)) => match resolve_confined(root, base, rel, false, false) {
                Ok(p) => p,
                Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
            },
            Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
        };
        match fs::read_link(&target) {
            Ok(dst) => {
                let b = dst.to_string_lossy().as_bytes().to_vec();
                (HostCallResponse { status: ESUCCESS, ..Default::default() }, b)
            }
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_path_symlink(
        &self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        if req_bytes.len() < 4 {
            return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new());
        }
        let tlen = u32::from_le_bytes(req_bytes[0..4].try_into().unwrap()) as usize;
        if 4 + tlen > req_bytes.len() {
            return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new());
        }
        let (Ok(target_str), Ok(link_rel)) = (
            std::str::from_utf8(&req_bytes[4..4 + tlen]),
            std::str::from_utf8(&req_bytes[4 + tlen..]),
        ) else {
            return (HostCallResponse { status: EINVAL, ..Default::default() }, Vec::new());
        };
        // Reject absolute symlink targets or targets containing `..` escapes for strict confinement.
        if target_str.starts_with('/')
            || Path::new(target_str)
                .components()
                .any(|c| matches!(c, Component::ParentDir))
        {
            return (HostCallResponse { status: ENOTCAPABLE, ..Default::default() }, Vec::new());
        }
        let link_p = match self.resolve_dir_entry_mut(req.arg0 as u32) {
            Ok((_, root, base)) => match resolve_confined(root, base, link_rel, false, true) {
                Ok(p) => p,
                Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
            },
            Err(e) => return (HostCallResponse { status: e, ..Default::default() }, Vec::new()),
        };
        match std::os::unix::fs::symlink(target_str, &link_p) {
            Ok(()) => (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new()),
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_fd_readdir(&self, req: &HostCallRequest) -> (HostCallResponse, Vec<u8>) {
        let path = match self.open_files.get(&(req.arg0 as u32)) {
            Some(HostOpenEntry::Dir { path, .. }) => path,
            Some(HostOpenEntry::File { .. }) => {
                return (HostCallResponse { status: ENOTDIR, ..Default::default() }, Vec::new());
            }
            None => return (HostCallResponse { status: EBADF, ..Default::default() }, Vec::new()),
        };
        let cookie = req.arg1 as usize;
        let cap = (req.arg2 as usize).min(512 << 10);
        let rd = match fs::read_dir(path) {
            Ok(r) => r,
            Err(e) => {
                return (
                    HostCallResponse {
                        status: io_err_to_wasi(&e),
                        ..Default::default()
                    },
                    Vec::new(),
                );
            }
        };
        let mut entries: Vec<(String, u64, u8)> = Vec::new();
        for item in rd.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let (ino, ty) = match item.metadata() {
                Ok(m) => {
                    let ft = if m.file_type().is_dir() {
                        FILETYPE_DIRECTORY
                    } else if m.file_type().is_symlink() {
                        FILETYPE_SYMBOLIC_LINK
                    } else if m.file_type().is_file() {
                        FILETYPE_REGULAR_FILE
                    } else {
                        FILETYPE_UNKNOWN
                    };
                    (m.ino(), ft)
                }
                Err(_) => (0, FILETYPE_UNKNOWN),
            };
            entries.push((name, ino, ty));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        let mut out = Vec::with_capacity(cap.min(4096));
        for (idx, (name, ino, ty)) in entries.iter().enumerate().skip(cookie) {
            let next_cookie = (idx + 1) as u64;
            let nb = name.as_bytes();
            let mut hdr = [0u8; 24];
            hdr[0..8].copy_from_slice(&next_cookie.to_le_bytes());
            hdr[8..16].copy_from_slice(&ino.to_le_bytes());
            hdr[16..20].copy_from_slice(&(nb.len() as u32).to_le_bytes());
            hdr[20] = *ty;
            let rem = cap.saturating_sub(out.len());
            if rem == 0 {
                break;
            }
            out.extend_from_slice(&hdr[..rem.min(24)]);
            let rem2 = cap.saturating_sub(out.len());
            out.extend_from_slice(&nb[..rem2.min(nb.len())]);
            if out.len() >= cap {
                break;
            }
        }
        (HostCallResponse { status: ESUCCESS, ..Default::default() }, out)
    }

    fn handle_wasi_fd_sync(&mut self, req: &HostCallRequest) -> (HostCallResponse, Vec<u8>) {
        let Some(HostOpenEntry::File { file, .. }) = self.open_files.get(&(req.arg0 as u32)) else {
            return (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new());
        };
        let res = if req.flags != 0 {
            file.sync_data()
        } else {
            file.sync_all()
        };
        match res {
            Ok(()) => (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new()),
            Err(e) => (
                HostCallResponse {
                    status: io_err_to_wasi(&e),
                    ..Default::default()
                },
                Vec::new(),
            ),
        }
    }

    fn handle_wasi_fd_allocate(&mut self, req: &HostCallRequest) -> (HostCallResponse, Vec<u8>) {
        let Some(HostOpenEntry::File { file, .. }) = self.open_files.get_mut(&(req.arg0 as u32))
        else {
            return (HostCallResponse { status: EBADF, ..Default::default() }, Vec::new());
        };
        let end = req.arg1.saturating_add(req.arg2);
        let cur = file.metadata().map_or(0, |m| m.len());
        if end > cur {
            if let Err(e) = file.set_len(end) {
                return (
                    HostCallResponse {
                        status: io_err_to_wasi(&e),
                        ..Default::default()
                    },
                    Vec::new(),
                );
            }
        }
        (HostCallResponse { status: ESUCCESS, ..Default::default() }, Vec::new())
    }

    // -----------------------------------------------------------------------
    // Offscript `script_source` (`Function.prototype.toString()`)
    // -----------------------------------------------------------------------

    fn handle_script_source(&self, req: &HostCallRequest) -> (HostCallResponse, Vec<u8>) {
        let hash = req.arg0;
        let units = (req.arg1 & 0xffff_ffff) as u32;
        let start = (req.arg1 >> 32) as usize;
        let count = req.arg2 as usize;
        let Some(text) = self.config.script_sources.get(&(hash, units)) else {
            return (HostCallResponse { status: -1, ..Default::default() }, Vec::new());
        };
        let Some(end) = start.checked_add(count).filter(|&e| e <= units as usize) else {
            return (HostCallResponse { status: -1, ..Default::default() }, Vec::new());
        };
        let mut out = Vec::with_capacity(count * 2);
        if text.is_ascii() {
            for &b in &text.as_bytes()[start..end] {
                out.push(b);
                out.push(0);
            }
        } else {
            let utf16: Vec<u16> = text.encode_utf16().collect();
            if end > utf16.len() {
                return (HostCallResponse { status: -1, ..Default::default() }, Vec::new());
            }
            for &u in &utf16[start..end] {
                out.extend_from_slice(&u.to_le_bytes());
            }
        }
        (
            HostCallResponse {
                status: count as i32,
                ..Default::default()
            },
            out,
        )
    }

    // -----------------------------------------------------------------------
    // `--node-compat`: `node:zlib`
    // -----------------------------------------------------------------------

    fn unpack_zlib_params(packed: u64, max_out: u64) -> (i32, i32, i32, usize) {
        let kind = (packed & 0xffff) as u16 as i32;
        let level = ((packed >> 16) & 0xffff) as u16 as i16 as i32;
        let window_bits = ((packed >> 32) & 0xffff) as u16 as i16 as i32;
        let limit = if (max_out as i64) <= 0 {
            MAX_NODE_ZLIB_OUT
        } else {
            (max_out as usize).min(MAX_NODE_ZLIB_OUT)
        };
        (kind, level, window_bits, limit)
    }

    fn handle_node_zlib_oneshot(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        let (kind, level, wb, limit) = Self::unpack_zlib_params(req.arg0, req.arg1);
        let mut codec = match NodeZlibCodec::new(kind, level, wb) {
            Ok(c) => c,
            Err((code, msg)) => {
                return (
                    HostCallResponse {
                        status: -code,
                        ..Default::default()
                    },
                    msg.as_bytes().to_vec(),
                );
            }
        };
        match codec.push(req_bytes, 4, limit) {
            Ok((out, _)) => (HostCallResponse { status: 0, ..Default::default() }, out),
            Err((code, msg)) => (
                HostCallResponse {
                    status: -code,
                    ..Default::default()
                },
                msg.as_bytes().to_vec(),
            ),
        }
    }

    fn handle_node_zlib_create(&mut self, req: &HostCallRequest) -> (HostCallResponse, Vec<u8>) {
        if self.node_zlib.len() >= MAX_NODE_ZLIB_CONTEXTS {
            return (
                HostCallResponse {
                    status: -ZLIB_ERR_QUOTA,
                    ..Default::default()
                },
                b"too many live zlib streams".to_vec(),
            );
        }
        let (kind, level, wb, limit) = Self::unpack_zlib_params(req.arg0, req.arg1);
        let codec = match NodeZlibCodec::new(kind, level, wb) {
            Ok(c) => c,
            Err((code, msg)) => {
                return (
                    HostCallResponse {
                        status: -code,
                        ..Default::default()
                    },
                    msg.as_bytes().to_vec(),
                );
            }
        };
        self.next_zlib_id = self.next_zlib_id.wrapping_add(1).max(1);
        let id = self.next_zlib_id;
        self.node_zlib.insert(id, (codec, limit));
        (
            HostCallResponse {
                status: 0,
                out0: u64::from(id),
                ..Default::default()
            },
            Vec::new(),
        )
    }

    fn handle_node_zlib_push(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        let id = req.arg0 as u32;
        let flush = req.arg1 as i32;
        let Some((codec, limit)) = self.node_zlib.get_mut(&id) else {
            return (
                HostCallResponse {
                    status: -ZLIB_ERR_CLOSED,
                    ..Default::default()
                },
                b"zlib binding closed".to_vec(),
            );
        };
        let lim = *limit;
        match codec.push(req_bytes, flush, lim) {
            Ok((out, done)) => {
                if done {
                    self.node_zlib.remove(&id);
                }
                (
                    HostCallResponse {
                        status: 0,
                        out0: u64::from(done),
                        ..Default::default()
                    },
                    out,
                )
            }
            Err((code, msg)) => {
                self.node_zlib.remove(&id);
                (
                    HostCallResponse {
                        status: -code,
                        ..Default::default()
                    },
                    msg.as_bytes().to_vec(),
                )
            }
        }
    }

    // -----------------------------------------------------------------------
    // `--node-compat`: `node:crypto` (pure Rust over VMM crypto crates)
    // -----------------------------------------------------------------------

    fn handle_node_crypto_call(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        let op = (req.arg0 & 0xffff_ffff) as u32 as i32;
        let handle_id = (req.arg0 >> 32) as u32;
        let meta_len = (req.arg1 & 0xffff_ffff) as usize;
        let a_len = (req.arg1 >> 32) as usize;
        let b_len = req.arg2 as usize;

        let Some(a_end) = meta_len.checked_add(a_len) else {
            return crypto_fail("ERR_INVALID_ARG_VALUE", "crypto input overflow");
        };
        let Some(b_end) = a_end.checked_add(b_len) else {
            return crypto_fail("ERR_INVALID_ARG_VALUE", "crypto input overflow");
        };
        if b_end > req_bytes.len() {
            return crypto_fail("ERR_INVALID_ARG_VALUE", "crypto input truncated");
        }
        let meta = &req_bytes[..meta_len];
        let a = &req_bytes[meta_len..a_end];
        let b = &req_bytes[a_end..b_end];

        match self.dispatch_node_crypto(op, handle_id, meta, a, b) {
            Ok(CryptoOut::Void) => (
                HostCallResponse {
                    status: 0,
                    out0: 0,
                    ..Default::default()
                },
                Vec::new(),
            ),
            Ok(CryptoOut::Int(n)) => (
                HostCallResponse {
                    status: 0,
                    out0: 1,
                    out1: n as u64,
                    ..Default::default()
                },
                Vec::new(),
            ),
            Ok(CryptoOut::Bytes(data)) => (
                HostCallResponse {
                    status: 0,
                    out0: 2,
                    ..Default::default()
                },
                data,
            ),
            Ok(CryptoOut::New(obj)) => {
                if self.node_crypto.len() >= MAX_NODE_CRYPTO_HANDLES {
                    return crypto_fail(
                        "ERR_CRYPTO_OPERATION_FAILED",
                        "too many live node:crypto objects",
                    );
                }
                self.next_crypto_id = self.next_crypto_id.wrapping_add(1).max(1);
                let id = self.next_crypto_id;
                self.node_crypto.insert(id, obj);
                (
                    HostCallResponse {
                        status: 0,
                        out0: 3,
                        out1: u64::from(id),
                        ..Default::default()
                    },
                    Vec::new(),
                )
            }
            Err((code, msg)) => crypto_fail(code, msg),
        }
    }

    fn dispatch_node_crypto(
        &mut self,
        op: i32,
        handle_id: u32,
        meta: &[u8],
        a: &[u8],
        b: &[u8],
    ) -> std::result::Result<CryptoOut, (&'static str, &'static str)> {
        fn text<'a>(m: &'a [u8]) -> std::result::Result<&'a str, (&'static str, &'static str)> {
            std::str::from_utf8(m).map_err(|_| ("ERR_INVALID_ARG_VALUE", "Invalid UTF-8 metadata"))
        }
        fn get_secret<'a>(
            map: &'a BTreeMap<u32, NodeCryptoObj>,
            id: u32,
        ) -> std::result::Result<&'a [u8], (&'static str, &'static str)> {
            match map.get(&id) {
                Some(NodeCryptoObj::SecretKey(k)) => Ok(k.as_slice()),
                _ => Err(("ERR_CRYPTO_INVALID_KEY_OBJECT_TYPE", "Invalid key object")),
            }
        }

        match op {
            1 => {
                let alg = HashAlg::from_name(text(meta)?)
                    .ok_or(("ERR_CRYPTO_HASH_UNKNOWN", "Digest method not supported"))?;
                Ok(CryptoOut::New(NodeCryptoObj::Hash(NodeHash::new(alg))))
            }
            2 => {
                let Some(NodeCryptoObj::Hash(h)) = self.node_crypto.get_mut(&handle_id) else {
                    return Err(("ERR_CRYPTO_HASH_FINALIZED", "Digest already called"));
                };
                h.update(a);
                Ok(CryptoOut::Void)
            }
            3 => {
                let Some(NodeCryptoObj::Hash(h)) = self.node_crypto.remove(&handle_id) else {
                    return Err(("ERR_CRYPTO_HASH_FINALIZED", "Digest already called"));
                };
                Ok(CryptoOut::Bytes(h.finalize()))
            }
            4 => {
                let Some(NodeCryptoObj::Hash(h)) = self.node_crypto.get(&handle_id) else {
                    return Err(("ERR_CRYPTO_HASH_FINALIZED", "Digest already called"));
                };
                Ok(CryptoOut::New(NodeCryptoObj::Hash(h.clone())))
            }
            5 => {
                let alg = HashAlg::from_name(text(meta)?)
                    .ok_or(("ERR_CRYPTO_HASH_UNKNOWN", "Digest method not supported"))?;
                let mut h = NodeHash::new(alg);
                h.update(a);
                Ok(CryptoOut::Bytes(h.finalize()))
            }
            6 => {
                let alg = HashAlg::from_name(text(meta)?)
                    .ok_or(("ERR_CRYPTO_HASH_UNKNOWN", "Digest method not supported"))?;
                let key = if handle_id != 0 {
                    get_secret(&self.node_crypto, handle_id)?
                } else {
                    a
                };
                let hm = NodeHmac::new(alg, key)
                    .ok_or(("ERR_CRYPTO_OPERATION_FAILED", "Invalid HMAC key"))?;
                Ok(CryptoOut::New(NodeCryptoObj::Hmac(hm)))
            }
            7 => {
                let Some(NodeCryptoObj::Hmac(h)) = self.node_crypto.get_mut(&handle_id) else {
                    return Err(("ERR_CRYPTO_HASH_FINALIZED", "Digest already called"));
                };
                h.update(a);
                Ok(CryptoOut::Void)
            }
            8 => match self.node_crypto.remove(&handle_id) {
                Some(NodeCryptoObj::Hmac(h)) => Ok(CryptoOut::Bytes(h.finalize())),
                _ => Ok(CryptoOut::Bytes(Vec::new())),
            },
            9 => {
                let size: usize = text(meta)?
                    .parse()
                    .map_err(|_| ("ERR_INVALID_ARG_VALUE", "Invalid randomBytes size"))?;
                if size > (512 << 10) {
                    return Err(("ERR_OUT_OF_RANGE", "randomBytes size out of range"));
                }
                let mut out = vec![0u8; size];
                getrandom::fill(&mut out)
                    .map_err(|_| ("ERR_CRYPTO_OPERATION_FAILED", "CSPRNG failure"))?;
                Ok(CryptoOut::Bytes(out))
            }
            10 => {
                if a.len() != b.len() {
                    return Err((
                        "ERR_CRYPTO_TIMING_SAFE_EQUAL_LENGTH",
                        "Input buffers must have the same byte length",
                    ));
                }
                let mut diff = 0u8;
                for (&x, &y) in a.iter().zip(b.iter()) {
                    diff |= x ^ y;
                }
                Ok(CryptoOut::Int(i32::from(diff == 0)))
            }
            11 => {
                // PBKDF2: meta = [iterations, keylen, digest]
                let mut i = 0;
                expect_byte(meta, &mut i, b'[').ok_or(("ERR_INVALID_ARG_VALUE", "Bad pbkdf2 meta"))?;
                let iterations = parse_json_u64(meta, &mut i)
                    .ok_or(("ERR_INVALID_ARG_VALUE", "Bad iterations"))? as u32;
                expect_byte(meta, &mut i, b',').ok_or(("ERR_INVALID_ARG_VALUE", "Bad pbkdf2 meta"))?;
                let keylen = parse_json_u64(meta, &mut i)
                    .ok_or(("ERR_INVALID_ARG_VALUE", "Bad keylen"))? as usize;
                expect_byte(meta, &mut i, b',').ok_or(("ERR_INVALID_ARG_VALUE", "Bad pbkdf2 meta"))?;
                let digest = parse_json_str(meta, &mut i)
                    .ok_or(("ERR_INVALID_ARG_VALUE", "Bad digest"))?;
                let alg = HashAlg::from_name(&digest)
                    .ok_or(("ERR_CRYPTO_HASH_UNKNOWN", "Digest method not supported"))?;
                if iterations == 0 || keylen > (512 << 10) {
                    return Err(("ERR_OUT_OF_RANGE", "Invalid PBKDF2 parameters"));
                }
                let mut out = vec![0u8; keylen];
                match alg {
                    HashAlg::Sha1 => pbkdf2::pbkdf2_hmac::<sha1::Sha1>(a, b, iterations, &mut out),
                    HashAlg::Sha224 => {
                        pbkdf2::pbkdf2_hmac::<sha2::Sha224>(a, b, iterations, &mut out)
                    }
                    HashAlg::Sha256 => {
                        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(a, b, iterations, &mut out)
                    }
                    HashAlg::Sha384 => {
                        pbkdf2::pbkdf2_hmac::<sha2::Sha384>(a, b, iterations, &mut out)
                    }
                    HashAlg::Sha512 => {
                        pbkdf2::pbkdf2_hmac::<sha2::Sha512>(a, b, iterations, &mut out)
                    }
                }
                Ok(CryptoOut::Bytes(out))
            }
            13 => {
                // HKDF: meta = [digest, keylen, saltLen]
                let mut i = 0;
                expect_byte(meta, &mut i, b'[').ok_or(("ERR_INVALID_ARG_VALUE", "Bad hkdf meta"))?;
                let digest = parse_json_str(meta, &mut i)
                    .ok_or(("ERR_INVALID_ARG_VALUE", "Bad digest"))?;
                expect_byte(meta, &mut i, b',').ok_or(("ERR_INVALID_ARG_VALUE", "Bad hkdf meta"))?;
                let keylen = parse_json_u64(meta, &mut i)
                    .ok_or(("ERR_INVALID_ARG_VALUE", "Bad keylen"))? as usize;
                expect_byte(meta, &mut i, b',').ok_or(("ERR_INVALID_ARG_VALUE", "Bad hkdf meta"))?;
                let salt_len = parse_json_u64(meta, &mut i)
                    .ok_or(("ERR_INVALID_ARG_VALUE", "Bad saltLen"))? as usize;
                if salt_len > b.len() || keylen > (512 << 10) {
                    return Err(("ERR_INVALID_ARG_VALUE", "Invalid HKDF parameters"));
                }
                let (salt, info) = b.split_at(salt_len);
                let alg = HashAlg::from_name(&digest)
                    .ok_or(("ERR_CRYPTO_HASH_UNKNOWN", "Digest method not supported"))?;
                let mut out = vec![0u8; keylen];
                let ok = match alg {
                    HashAlg::Sha1 => hkdf::Hkdf::<sha1::Sha1>::new(Some(salt), a)
                        .expand(info, &mut out)
                        .is_ok(),
                    HashAlg::Sha224 => hkdf::Hkdf::<sha2::Sha224>::new(Some(salt), a)
                        .expand(info, &mut out)
                        .is_ok(),
                    HashAlg::Sha256 => hkdf::Hkdf::<sha2::Sha256>::new(Some(salt), a)
                        .expand(info, &mut out)
                        .is_ok(),
                    HashAlg::Sha384 => hkdf::Hkdf::<sha2::Sha384>::new(Some(salt), a)
                        .expand(info, &mut out)
                        .is_ok(),
                    HashAlg::Sha512 => hkdf::Hkdf::<sha2::Sha512>::new(Some(salt), a)
                        .expand(info, &mut out)
                        .is_ok(),
                };
                if !ok {
                    return Err(("ERR_CRYPTO_OPERATION_FAILED", "HKDF expand failed"));
                }
                Ok(CryptoOut::Bytes(out))
            }
            14 => {
                // CIPHER_CREATE: meta = [cipher, encrypt, authTagLength|null]
                let mut i = 0;
                expect_byte(meta, &mut i, b'[').ok_or(("ERR_INVALID_ARG_VALUE", "Bad cipher meta"))?;
                let alg_name = parse_json_str(meta, &mut i)
                    .ok_or(("ERR_INVALID_ARG_VALUE", "Bad cipher name"))?;
                expect_byte(meta, &mut i, b',').ok_or(("ERR_INVALID_ARG_VALUE", "Bad cipher meta"))?;
                let encrypt = parse_json_bool(meta, &mut i)
                    .ok_or(("ERR_INVALID_ARG_VALUE", "Bad encrypt flag"))?;
                expect_byte(meta, &mut i, b',').ok_or(("ERR_INVALID_ARG_VALUE", "Bad cipher meta"))?;
                let tag_len = parse_json_opt_usize(meta, &mut i)
                    .ok_or(("ERR_INVALID_ARG_VALUE", "Bad tagLen"))?
                    .unwrap_or(16);
                let (expected_key_len, mode) = match alg_name.to_ascii_lowercase().as_str() {
                    "aes-128-gcm" => (16, CipherMode::Gcm),
                    "aes-192-gcm" => (24, CipherMode::Gcm),
                    "aes-256-gcm" => (32, CipherMode::Gcm),
                    "aes-128-cbc" => (16, CipherMode::Cbc),
                    "aes-192-cbc" => (24, CipherMode::Cbc),
                    "aes-256-cbc" => (32, CipherMode::Cbc),
                    "aes-128-ctr" => (16, CipherMode::Ctr),
                    "aes-192-ctr" => (24, CipherMode::Ctr),
                    "aes-256-ctr" => (32, CipherMode::Ctr),
                    _ => return Err(("ERR_CRYPTO_UNKNOWN_CIPHER", "Unknown cipher")),
                };
                let key_slice = if handle_id != 0 {
                    get_secret(&self.node_crypto, handle_id)?
                } else {
                    a
                };
                if key_slice.len() != expected_key_len {
                    return Err(("ERR_CRYPTO_INVALID_KEYLEN", "Invalid key length"));
                }
                Ok(CryptoOut::New(NodeCryptoObj::Cipher(NodeCipher {
                    mode,
                    encrypt,
                    key: Zeroizing::new(key_slice.to_vec()),
                    iv: b.to_vec(),
                    aad: Vec::new(),
                    tag: None,
                    tag_len,
                    buf: Vec::new(),
                    computed_tag: None,
                })))
            }
            15 => {
                let Some(NodeCryptoObj::Cipher(c)) = self.node_crypto.get_mut(&handle_id) else {
                    return Err(("ERR_CRYPTO_INVALID_STATE", "Invalid state for update"));
                };
                c.buf.extend_from_slice(a);
                Ok(CryptoOut::Bytes(Vec::new()))
            }
            16 => {
                let Some(NodeCryptoObj::Cipher(c)) = self.node_crypto.get_mut(&handle_id) else {
                    return Err(("ERR_CRYPTO_INVALID_STATE", "Invalid state for final"));
                };
                let out = run_node_cipher_final(c)?;
                let keep_for_tag = c.encrypt && matches!(c.mode, CipherMode::Gcm);
                if !keep_for_tag {
                    self.node_crypto.remove(&handle_id);
                }
                Ok(CryptoOut::Bytes(out))
            }
            17 => {
                let Some(NodeCryptoObj::Cipher(c)) = self.node_crypto.get_mut(&handle_id) else {
                    return Err(("ERR_CRYPTO_INVALID_STATE", "Invalid state for setAAD"));
                };
                c.aad = a.to_vec();
                Ok(CryptoOut::Void)
            }
            18 => {
                let Some(NodeCryptoObj::Cipher(c)) = self.node_crypto.get_mut(&handle_id) else {
                    return Err(("ERR_CRYPTO_INVALID_STATE", "Invalid state for setAuthTag"));
                };
                c.tag = Some(a.to_vec());
                Ok(CryptoOut::Void)
            }
            19 => {
                let Some(NodeCryptoObj::Cipher(c)) = self.node_crypto.remove(&handle_id) else {
                    return Err(("ERR_CRYPTO_INVALID_STATE", "Invalid state for getAuthTag"));
                };
                let tag = c
                    .computed_tag
                    .ok_or(("ERR_CRYPTO_INVALID_STATE", "Auth tag unavailable"))?;
                Ok(CryptoOut::Bytes(tag))
            }
            20 => Ok(CryptoOut::Void),
            21 => Ok(CryptoOut::New(NodeCryptoObj::SecretKey(Zeroizing::new(
                a.to_vec(),
            )))),
            24 => {
                let k = get_secret(&self.node_crypto, handle_id)?;
                let json = format!(
                    "{{\"type\":\"secret\",\"asymmetricKeyType\":null,\"symmetricKeySize\":{},\"namedCurve\":null,\"modulusLength\":null,\"publicExponent\":null}}",
                    k.len()
                );
                Ok(CryptoOut::Bytes(json.into_bytes()))
            }
            25 => {
                let k = get_secret(&self.node_crypto, handle_id)?;
                Ok(CryptoOut::Bytes(k.to_vec()))
            }
            30 => {
                let out = match text(meta)? {
                    "hashes" => b"[\"sha1\",\"sha224\",\"sha256\",\"sha384\",\"sha512\"]".to_vec(),
                    "ciphers" => b"[\"aes-128-gcm\",\"aes-192-gcm\",\"aes-256-gcm\",\"aes-128-cbc\",\"aes-192-cbc\",\"aes-256-cbc\",\"aes-128-ctr\",\"aes-192-ctr\",\"aes-256-ctr\"]".to_vec(),
                    _ => return Err(("ERR_INVALID_ARG_VALUE", "Invalid list kind")),
                };
                Ok(CryptoOut::Bytes(out))
            }
            31 => {
                self.node_crypto.remove(&handle_id);
                Ok(CryptoOut::Void)
            }
            36 => {
                let name = text(meta)?.to_ascii_lowercase();
                let info = match name.as_str() {
                    "aes-128-gcm" => Some(("aes-128-gcm", 1, 12, 16, "gcm")),
                    "aes-192-gcm" => Some(("aes-192-gcm", 1, 12, 24, "gcm")),
                    "aes-256-gcm" => Some(("aes-256-gcm", 1, 12, 32, "gcm")),
                    "aes-128-cbc" => Some(("aes-128-cbc", 16, 16, 16, "cbc")),
                    "aes-192-cbc" => Some(("aes-192-cbc", 16, 16, 24, "cbc")),
                    "aes-256-cbc" => Some(("aes-256-cbc", 16, 16, 32, "cbc")),
                    "aes-128-ctr" => Some(("aes-128-ctr", 1, 16, 16, "ctr")),
                    "aes-192-ctr" => Some(("aes-192-ctr", 1, 16, 24, "ctr")),
                    "aes-256-ctr" => Some(("aes-256-ctr", 1, 16, 32, "ctr")),
                    _ => None,
                };
                match info {
                    Some((n, bs, iv, kl, m)) => {
                        let json = format!(
                            "{{\"name\":\"{n}\",\"blockSize\":{bs},\"ivLength\":{iv},\"keyLength\":{kl},\"mode\":\"{m}\"}}"
                        );
                        Ok(CryptoOut::Bytes(json.into_bytes()))
                    }
                    None => Ok(CryptoOut::Void),
                }
            }
            _ => Err(("ERR_CRYPTO_UNAVAILABLE", "Unsupported node:crypto operation")),
        }
    }

    // -----------------------------------------------------------------------
    // `--node-compat`: `node:fs` (backed by sandboxed `--dir` preopens)
    // -----------------------------------------------------------------------

    fn handle_node_fs_call(
        &mut self,
        req: &HostCallRequest,
        req_bytes: &[u8],
    ) -> (HostCallResponse, Vec<u8>) {
        let op = req.arg0 as i32;
        let meta_len = req.arg1 as usize;
        if meta_len > req_bytes.len() {
            return fs_fail("EINVAL", "Invalid fs_call payload");
        }
        let meta = &req_bytes[..meta_len];
        let data = &req_bytes[meta_len..];

        match op {
            1 => {
                // READ_FILE
                let Ok(raw) = std::str::from_utf8(meta) else {
                    return fs_fail("EINVAL", "Invalid UTF-8 path");
                };
                let (host_p, norm) = match self.resolve_virtual_to_host(raw, true, false) {
                    Ok(v) => v,
                    Err((c, m)) => return fs_fail(c, &m),
                };
                match fs::read(&host_p) {
                    Ok(bytes) => fs_bytes(bytes),
                    Err(e) => {
                        let (c, m) = io_err_to_posix(&e, &norm);
                        fs_fail(c, &m)
                    }
                }
            }
            2 => {
                // WRITE_FILE
                let Some((raw, append)) = parse_json_str_bool(meta) else {
                    return fs_fail("EINVAL", "Invalid writeFile metadata");
                };
                let (host_p, norm) = match self.resolve_virtual_to_host_mut(&raw, true, true) {
                    Ok(v) => v,
                    Err((c, m)) => return fs_fail(c, &m),
                };
                let mut opts = OpenOptions::new();
                opts.create(true).write(true);
                if append {
                    opts.append(true);
                } else {
                    opts.truncate(true);
                }
                match opts.open(&host_p).and_then(|mut f| f.write_all(data)) {
                    Ok(()) => fs_void(),
                    Err(e) => {
                        let (c, m) = io_err_to_posix(&e, &norm);
                        fs_fail(c, &m)
                    }
                }
            }
            3 => {
                // MKDIR
                let Some((raw, recursive)) = parse_json_str_bool(meta) else {
                    return fs_fail("EINVAL", "Invalid mkdir metadata");
                };
                let (host_p, norm) = match self.resolve_virtual_to_host_mut(&raw, true, true) {
                    Ok(v) => v,
                    Err((c, m)) => return fs_fail(c, &m),
                };
                let res = if recursive {
                    fs::create_dir_all(&host_p)
                } else {
                    fs::create_dir(&host_p)
                };
                match res {
                    Ok(()) => fs_void(),
                    Err(e) => {
                        let (c, m) = io_err_to_posix(&e, &norm);
                        fs_fail(c, &m)
                    }
                }
            }
            4 => {
                // READDIR
                let Ok(raw) = std::str::from_utf8(meta) else {
                    return fs_fail("EINVAL", "Invalid UTF-8 path");
                };
                let (host_p, norm) = match self.resolve_virtual_to_host(raw, true, false) {
                    Ok(v) => v,
                    Err((c, m)) => return fs_fail(c, &m),
                };
                let rd = match fs::read_dir(&host_p) {
                    Ok(r) => r,
                    Err(e) => {
                        let (c, m) = io_err_to_posix(&e, &norm);
                        return fs_fail(c, &m);
                    }
                };
                let mut entries: Vec<(String, u8)> = Vec::new();
                for item in rd.flatten() {
                    let name = item.file_name().to_string_lossy().into_owned();
                    let bits = match item.file_type() {
                        Ok(ft) => {
                            u8::from(ft.is_file())
                                | (u8::from(ft.is_dir()) << 1)
                                | (u8::from(ft.is_symlink()) << 2)
                        }
                        Err(_) => 0,
                    };
                    entries.push((name, bits));
                }
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                let mut json = String::from("[");
                for (idx, (name, bits)) in entries.iter().enumerate() {
                    if idx > 0 {
                        json.push(',');
                    }
                    json.push('[');
                    push_json_str(&mut json, name);
                    let _ = write!(json, ",{bits}]");
                }
                json.push(']');
                fs_bytes(json.into_bytes())
            }
            5 => {
                // STAT
                let Some((raw, follow)) = parse_json_str_bool(meta) else {
                    return fs_fail("EINVAL", "Invalid stat metadata");
                };
                let (host_p, norm) = match self.resolve_virtual_to_host(&raw, follow, false) {
                    Ok(v) => v,
                    Err((c, m)) => return fs_fail(c, &m),
                };
                let mres = if follow {
                    fs::metadata(&host_p)
                } else {
                    fs::symlink_metadata(&host_p)
                };
                let m = match mres {
                    Ok(m) => m,
                    Err(e) => {
                        let (c, msg) = io_err_to_posix(&e, &norm);
                        return fs_fail(c, &msg);
                    }
                };
                let to_ms = |t: std::io::Result<SystemTime>| -> f64 {
                    t.ok()
                        .and_then(|st| st.duration_since(UNIX_EPOCH).ok())
                        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
                };
                let json = format!(
                    "[{},{},{},{},{},{},{},{},{}]",
                    m.file_type().is_file(),
                    m.file_type().is_dir(),
                    m.file_type().is_symlink(),
                    m.len(),
                    m.mode(),
                    to_ms(m.accessed()),
                    to_ms(m.modified()),
                    (m.ctime() as f64) * 1000.0,
                    to_ms(m.created().or_else(|_| m.modified())),
                );
                fs_bytes(json.into_bytes())
            }
            6 => {
                // UNLINK
                let Ok(raw) = std::str::from_utf8(meta) else {
                    return fs_fail("EINVAL", "Invalid UTF-8 path");
                };
                let (host_p, norm) = match self.resolve_virtual_to_host_mut(raw, false, false) {
                    Ok(v) => v,
                    Err((c, m)) => return fs_fail(c, &m),
                };
                match fs::remove_file(&host_p) {
                    Ok(()) => fs_void(),
                    Err(e) => {
                        let (c, m) = io_err_to_posix(&e, &norm);
                        fs_fail(c, &m)
                    }
                }
            }
            7 => {
                // RM
                let Some((raw, recursive, force)) = parse_json_str_bool_bool(meta) else {
                    return fs_fail("EINVAL", "Invalid rm metadata");
                };
                let (host_p, norm) = match self.resolve_virtual_to_host_mut(&raw, false, false) {
                    Ok(v) => v,
                    Err(("ENOENT", _)) if force => return fs_void(),
                    Err((c, m)) => return fs_fail(c, &m),
                };
                if self.preopen_roots.iter().any(|r| r.canonical_root == host_p) {
                    return fs_fail("EPERM", &format!("EPERM: cannot remove mount root '{norm}'"));
                }
                let res = match fs::symlink_metadata(&host_p) {
                    Ok(m) if m.file_type().is_dir() => {
                        if recursive {
                            fs::remove_dir_all(&host_p)
                        } else {
                            return fs_fail(
                                "EISDIR",
                                &format!("EISDIR: illegal operation on a directory, '{norm}'"),
                            );
                        }
                    }
                    Ok(_) => fs::remove_file(&host_p),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound && force => return fs_void(),
                    Err(e) => Err(e),
                };
                match res {
                    Ok(()) => fs_void(),
                    Err(e) => {
                        let (c, m) = io_err_to_posix(&e, &norm);
                        fs_fail(c, &m)
                    }
                }
            }
            8 => {
                // RENAME
                let Some((r1, r2)) = parse_json_str_str(meta) else {
                    return fs_fail("EINVAL", "Invalid rename metadata");
                };
                let (p1, n1) = match self.resolve_virtual_to_host_mut(&r1, false, false) {
                    Ok(v) => v,
                    Err((c, m)) => return fs_fail(c, &m),
                };
                let (p2, _) = match self.resolve_virtual_to_host_mut(&r2, false, true) {
                    Ok(v) => v,
                    Err((c, m)) => return fs_fail(c, &m),
                };
                match fs::rename(&p1, &p2) {
                    Ok(()) => fs_void(),
                    Err(e) => {
                        let (c, m) = io_err_to_posix(&e, &n1);
                        fs_fail(c, &m)
                    }
                }
            }
            9 => {
                // REALPATH
                let Ok(raw) = std::str::from_utf8(meta) else {
                    return fs_fail("EINVAL", "Invalid UTF-8 path");
                };
                let (_, norm) = match self.resolve_virtual_to_host(raw, true, false) {
                    Ok(v) => v,
                    Err((c, m)) => return fs_fail(c, &m),
                };
                fs_bytes(norm.into_bytes())
            }
            20 => fs_fail("ENOTFOUND", "ENOTFOUND: DNS lookup disabled in microVM"),
            _ => fs_fail("EINVAL", "Unknown fs_call op"),
        }
    }
}

fn run_node_cipher_final(c: &mut NodeCipher) -> std::result::Result<Vec<u8>, (&'static str, &'static str)> {
    match c.mode {
        CipherMode::Gcm => {
            use aes_gcm::aead::consts::{U12, U16};
            if c.iv.len() != 12 || c.tag_len != 16 {
                return Err(("ERR_CRYPTO_INVALID_IV", "GCM requires 12-byte IV and 16-byte tag"));
            }
            let mut out = vec![0u8; c.buf.len()];
            macro_rules! gcm_run {
                ($aes:ty) => {{
                    let cipher = AesGcm::<$aes, U12, U16>::new_from_slice(&c.key)
                        .map_err(|_| ("ERR_CRYPTO_INVALID_KEYLEN", "Bad AES key"))?;
                    let nonce = aes_gcm::Nonce::<U12>::try_from(c.iv.as_slice())
                        .map_err(|_| ("ERR_CRYPTO_INVALID_IV", "Bad IV"))?;
                    let buf = InOutBuf::new(&c.buf, &mut out)
                        .map_err(|_| ("ERR_CRYPTO_OPERATION_FAILED", "Buffer mismatch"))?;
                    if c.encrypt {
                        let tag = cipher
                            .encrypt_inout_detached(&nonce, &c.aad, buf)
                            .map_err(|_| ("ERR_CRYPTO_OPERATION_FAILED", "GCM encrypt failed"))?;
                        c.computed_tag = Some(tag.to_vec());
                    } else {
                        let tag_bytes = c
                            .tag
                            .as_deref()
                            .ok_or(("ERR_CRYPTO_INVALID_STATE", "Auth tag not set"))?;
                        let tag = aes_gcm::Tag::<U16>::try_from(tag_bytes)
                            .map_err(|_| ("ERR_CRYPTO_INVALID_AUTH_TAG", "Bad auth tag"))?;
                        cipher
                            .decrypt_inout_detached(&nonce, &c.aad, buf, &tag)
                            .map_err(|_| (
                                "ERR_CRYPTO_OPERATION_FAILED",
                                "Unsupported state or unable to authenticate data",
                            ))?;
                    }
                    Ok(out)
                }};
            }
            match c.key.len() {
                16 => gcm_run!(aes::Aes128),
                24 => gcm_run!(aes::Aes192),
                32 => gcm_run!(aes::Aes256),
                _ => Err(("ERR_CRYPTO_INVALID_KEYLEN", "Invalid key length")),
            }
        }
        CipherMode::Cbc => {
            if c.iv.len() != 16 {
                return Err(("ERR_CRYPTO_INVALID_IV", "CBC requires 16-byte IV"));
            }
            let mut out = vec![0u8; c.buf.len() + 16];
            macro_rules! cbc_run {
                ($aes:ty) => {{
                    let n = if c.encrypt {
                        cbc::Encryptor::<$aes>::new_from_slices(&c.key, &c.iv)
                            .map_err(|_| ("ERR_CRYPTO_OPERATION_FAILED", "CBC init failed"))?
                            .encrypt_padded_b2b::<Pkcs7>(&c.buf, &mut out)
                            .map(|s| s.len())
                            .map_err(|_| ("ERR_CRYPTO_OPERATION_FAILED", "CBC encrypt failed"))?
                    } else {
                        cbc::Decryptor::<$aes>::new_from_slices(&c.key, &c.iv)
                            .map_err(|_| ("ERR_CRYPTO_OPERATION_FAILED", "CBC init failed"))?
                            .decrypt_padded_b2b::<Pkcs7>(&c.buf, &mut out)
                            .map(|s| s.len())
                            .map_err(|_| ("ERR_CRYPTO_OPERATION_FAILED", "CBC decrypt failed"))?
                    };
                    out.truncate(n);
                    Ok(out)
                }};
            }
            match c.key.len() {
                16 => cbc_run!(aes::Aes128),
                24 => cbc_run!(aes::Aes192),
                32 => cbc_run!(aes::Aes256),
                _ => Err(("ERR_CRYPTO_INVALID_KEYLEN", "Invalid key length")),
            }
        }
        CipherMode::Ctr => {
            if c.iv.len() != 16 {
                return Err(("ERR_CRYPTO_INVALID_IV", "CTR requires 16-byte IV"));
            }
            let mut out = vec![0u8; c.buf.len()];
            macro_rules! ctr_run {
                ($aes:ty) => {{
                    let mut cipher = ctr::Ctr128BE::<$aes>::new_from_slices(&c.key, &c.iv)
                        .map_err(|_| ("ERR_CRYPTO_OPERATION_FAILED", "CTR init failed"))?;
                    cipher
                        .try_apply_keystream_b2b(&c.buf, &mut out)
                        .map_err(|_| ("ERR_CRYPTO_OPERATION_FAILED", "CTR failed"))?;
                    Ok(out)
                }};
            }
            match c.key.len() {
                16 => ctr_run!(aes::Aes128),
                24 => ctr_run!(aes::Aes192),
                32 => ctr_run!(aes::Aes256),
                _ => Err(("ERR_CRYPTO_INVALID_KEYLEN", "Invalid key length")),
            }
        }
    }
}

enum CryptoOut {
    Void,
    Int(i32),
    Bytes(Vec<u8>),
    New(NodeCryptoObj),
}

fn crypto_fail(code: &str, msg: &str) -> (HostCallResponse, Vec<u8>) {
    (
        HostCallResponse {
            status: 0,
            out0: 4,
            ..Default::default()
        },
        format!("{code}\n{msg}").into_bytes(),
    )
}

fn fs_void() -> (HostCallResponse, Vec<u8>) {
    (
        HostCallResponse {
            status: 0,
            out0: 0,
            ..Default::default()
        },
        Vec::new(),
    )
}

fn fs_bytes(bytes: Vec<u8>) -> (HostCallResponse, Vec<u8>) {
    (
        HostCallResponse {
            status: 0,
            out0: 1,
            ..Default::default()
        },
        bytes,
    )
}

fn fs_fail(code: &str, msg: &str) -> (HostCallResponse, Vec<u8>) {
    (
        HostCallResponse {
            status: 0,
            out0: 2,
            ..Default::default()
        },
        format!("{code}\n{msg}").into_bytes(),
    )
}
