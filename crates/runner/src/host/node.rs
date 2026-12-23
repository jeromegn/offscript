//! Node CLI policy for a single precompiled program. The CLI's guest ABI,
//! filesystem, resolver, fetch transport, crypto, compression and SQLite
//! implementations are shared. This host has one realm and no module loader.
use crate::host_fetch::{FetchEvent, FetchUpload, Pending};
pub(crate) use crate::host_fetch::{
    FetchHead, FetchId, FetchKind, FetchReply, FetchRequest, deliver_fetch,
};
use crate::node_compat::{
    DnsRecord, FsDirEntry, FsError, FsMetadata, NodeState, SqliteStorage, TcpConnectRequest, TcpId,
};
#[path = "../../../../src/embedding/os.rs"]
#[allow(dead_code, unused_imports)]
pub(super) mod os;
use os::{StdDns, StdEnv, StdFs};

pub(crate) type RealmId = u64;

pub(crate) fn current_realm_id<T: Host>(
    _: &mut impl wasmtime::AsContextMut<Data = T>,
    _: wasmtime::Instance,
) -> anyhow::Result<RealmId> {
    Ok(0)
}

impl super::Host {
    pub(crate) fn node_state_mut(&mut self) -> &mut NodeState {
        self.node.get_or_insert_with(Default::default)
    }

    pub(crate) fn node_state_opt_mut(&mut self) -> Option<&mut NodeState> {
        self.node.as_deref_mut()
    }

    pub(crate) fn init_fetches(&mut self) -> &mut Pending {
        self.pending.get_or_insert_with(Default::default)
    }

    pub(crate) fn pending_fetches(&mut self) -> Option<&mut Pending> {
        self.pending.as_deref_mut()
    }
}

impl Host for super::Host {}

pub(crate) trait Host: super::Runtime {
    // Host text is copied into the guest by the prelude. Borrow argv and
    // avoid retaining another copy of the process environment in the store.
    fn argv(&self) -> &[String] {
        &self.offscript().argv
    }

    fn env_vars(&self) -> Vec<(String, String)> {
        std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect()
    }

    fn cwd(&self) -> Option<String> {
        std::env::current_dir()
            .ok()?
            .into_os_string()
            .into_string()
            .ok()
    }

    fn write_stdio(&mut self, _: RealmId, fd: u32, bytes: &[u8]) -> bool {
        StdEnv::empty().with_stdio(true).write_stdio(fd, bytes)
    }

    fn dns_lookup(
        &mut self,
        _: RealmId,
        hostname: &str,
        family: u8,
    ) -> Result<Vec<DnsRecord>, (String, String)> {
        StdDns::lookup(hostname, family)
    }

    fn fs_read_file(&mut self, _: RealmId, path: &str) -> Result<Vec<u8>, FsError> {
        StdFs::unrestricted().read_file(path)
    }

    fn fs_write_file(
        &mut self,
        _: RealmId,
        path: &str,
        data: &[u8],
        append: bool,
    ) -> Result<(), FsError> {
        StdFs::unrestricted().write_file(path, data, append)
    }

    fn fs_mkdir(&mut self, _: RealmId, path: &str, recursive: bool) -> Result<(), FsError> {
        StdFs::unrestricted().mkdir(path, recursive)
    }

    fn fs_readdir(&mut self, _: RealmId, path: &str) -> Result<Vec<FsDirEntry>, FsError> {
        StdFs::unrestricted().readdir(path)
    }

    fn fs_stat(&mut self, _: RealmId, path: &str, follow: bool) -> Result<FsMetadata, FsError> {
        StdFs::unrestricted().stat(path, follow)
    }

    fn fs_unlink(&mut self, _: RealmId, path: &str) -> Result<(), FsError> {
        StdFs::unrestricted().unlink(path)
    }

    fn fs_rm(
        &mut self,
        _: RealmId,
        path: &str,
        recursive: bool,
        force: bool,
    ) -> Result<(), FsError> {
        StdFs::unrestricted().rm(path, recursive, force)
    }

    fn fs_rename(&mut self, _: RealmId, from: &str, to: &str) -> Result<(), FsError> {
        StdFs::unrestricted().rename(from, to)
    }

    fn fs_realpath(&mut self, _: RealmId, path: &str) -> Result<String, FsError> {
        StdFs::unrestricted().realpath(path)
    }

    // No custom storage provider. Use the CLI's SQLite virtual filesystem.
    fn sqlite_open(
        &mut self,
        _: RealmId,
        _: &str,
        _: bool,
    ) -> Option<Result<Box<dyn SqliteStorage>, FsError>> {
        None
    }

    // CLI scripts have outbound HTTP access, but no raw socket provider.
    fn start_tcp_connect(&mut self, _: RealmId, _: TcpId, _: TcpConnectRequest) -> bool {
        false
    }
    fn start_tcp_upgrade_tls(&mut self, _: RealmId, _: TcpId, _: &str) -> bool {
        false
    }
    fn tcp_write(&mut self, _: RealmId, _: TcpId, _: &[u8]) -> bool {
        false
    }
    fn tcp_end(&mut self, _: RealmId, _: TcpId) {}
    fn tcp_destroy(&mut self, _: RealmId, _: TcpId) {}

    fn start_fetch(&mut self, realm: RealmId, id: FetchId, request: FetchRequest) -> bool {
        self.offscript_mut()
            .http
            .get_or_insert_with(Default::default)
            .start(realm, id, request)
    }

    fn fetch_event(&mut self, _: RealmId, id: FetchId, event: FetchEvent) {
        if let Some(http) = &self.offscript().http
            && !matches!(event, FetchEvent::Pull(_))
        {
            http.cancel(id);
        }
    }

    fn fetch_upload_limit(&self, _: RealmId) -> usize {
        os::DEFAULT_MAX_IO_BYTES
    }
    fn fetch_snapshot_limit(&self, _: RealmId) -> Option<usize> {
        None
    }
    fn stream_fetch_upload(&self, _: RealmId, _: &FetchRequest) -> bool {
        false
    }
    fn fetch_upload_event(&mut self, _: RealmId, _: FetchId, _: FetchUpload) {}
    fn fetch_base_url(&self, _: RealmId) -> Option<String> {
        None
    }
    fn allow_fetch_scheme(&self, _: RealmId, _: &str) -> bool {
        false
    }
    fn allow_local_fetch(&self, _: RealmId, _: &str) -> bool {
        true
    }
    fn allow_cross_realm_blob_fetch(&self, _: RealmId, _: &str, _: RealmId) -> bool {
        false
    }
}
