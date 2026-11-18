#!/usr/bin/env python3
"""Prepare a temporary copy of our Intl guest with decoder timing markers."""
import argparse
from pathlib import Path
import shutil
import subprocess

p = argparse.ArgumentParser(description=__doc__)
p.add_argument("directory", type=Path)
p.add_argument("--revision", help="take our guest source at this local git revision")
a = p.parse_args()
root = Path(__file__).resolve().parents[3]
a.directory.mkdir()
paths = subprocess.check_output(
    ["git", "ls-tree", "-r", "--name-only", a.revision or "HEAD", "--", "crates/intl"],
    cwd=root, text=True,
).splitlines()
for name in paths:
    rel = Path(name).relative_to("crates/intl")
    target = a.directory / rel
    target.parent.mkdir(parents=True, exist_ok=True)
    if a.revision:
        target.write_bytes(subprocess.check_output(["git", "show", f"{a.revision}:{name}"], cwd=root))
    else:
        shutil.copyfile(root / name, target)
manifest = a.directory / "Cargo.toml"
manifest.write_text(manifest.read_text().replace("[dependencies]", '''[dependencies]
serde = { version = "=1.0.229", default-features = false }
yoke = { version = "=0.8.4", default-features = false }'''))
lock = a.directory / "Cargo.lock"
lock.write_text(lock.read_text().replace(' "icu_time",\n "writeable",\n]', ' "icu_time",\n "serde",\n "writeable",\n "yoke",\n]', 1))
for source in a.directory.glob("*.rs"):
    content = source.read_text().replace(
        "for<'a> icu_provider::buf::DeserializingBufferProvider<'a, HostProvider>",
        "crate::provider::TimedProvider",
    ).replace(
        "icu_provider::buf::AsDeserializingBufferProvider::as_deserializing(&crate::provider::HostProvider)",
        "crate::provider::HostProvider.as_deserializing()",
    )
    source.write_text(content)
provider = a.directory / "provider.rs"
provider.write_text(provider.read_text() + '''
// Diagnostic only. The shipping guest uses ICU4X's existing buffer adapter.
struct TimedProvider;

impl HostProvider {
    pub(crate) fn as_deserializing(&self) -> TimedProvider { TimedProvider }
}

#[link(wasm_import_module = "ferroscript:intl")]
unsafe extern "C" {
    #[link_name = "locale_op"]
    fn timing(op: i32, marker: u32, start: i32, out: i32, capacity: i32) -> i32;
}

impl<M: DataMarker> DataProvider<M> for TimedProvider
where for<'de> <M::DataStruct as yoke::Yokeable<'de>>::Output: serde::Deserialize<'de>
{
    fn load(&self, request: DataRequest) -> core::result::Result<DataResponse<M>, DataError> {
        self.load_data(M::INFO, request)
    }
}

impl<M: DynamicDataMarker> DynamicDataProvider<M> for TimedProvider
where for<'de> <M::DataStruct as yoke::Yokeable<'de>>::Output: serde::Deserialize<'de>
{
    fn load_data(&self, info: DataMarkerInfo, request: DataRequest) -> core::result::Result<DataResponse<M>, DataError> {
        let response = HostProvider.load_data(info, request)?;
        let format = response.metadata.buffer_format.ok_or_else(|| DataErrorKind::Deserialize.with_req(info, request))?;
        let marker = u32::from_le_bytes(info.id.hashed().to_bytes());
        unsafe { timing(98, marker, 1, 0, 0); }
        let payload = response.payload.into_deserialized(format);
        unsafe { timing(98, marker, 0, 0, 0); }
        Ok(DataResponse {
            metadata: response.metadata,
            payload: payload.map_err(|err| err.with_req(info, request))?,
        })
    }
}
'''.replace("struct TimedProvider;", "pub(crate) struct TimedProvider;"))
