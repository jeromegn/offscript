//! One outstanding host read and at most one source chunk per upload.
use super::*;

#[derive(Debug)]
pub enum FetchUpload {
    Chunk(bytes::Bytes),
    End,
    Failed,
}

#[derive(Default)]
pub(super) struct Upload {
    credit: usize,
    remaining: bytes::Bytes,
}

impl Upload {
    fn take(&mut self) -> FetchUpload {
        let n = std::mem::take(&mut self.credit).min(self.remaining.len());
        FetchUpload::Chunk(if n == self.remaining.len() {
            std::mem::take(&mut self.remaining)
        } else {
            self.remaining.split_to(n)
        })
    }
}

/// Grant one read of 1..=65536 bytes between turns, then perform a microtask
/// checkpoint. False means this ticket has no open incremental upload.
pub fn pull_fetch_upload<T: Host>(
    store: &mut impl AsContextMut<Data = T>,
    id: FetchId,
    credit: usize,
) -> wasmtime::Result<bool> {
    let mut scope = RootScope::new(store);
    let mut s = scope.as_context_mut();
    let Some(entry) = s
        .data_mut()
        .ferroscript_mut()
        .pending_fetches()
        .and_then(|p| p.entries.get_mut(&id))
    else {
        return Ok(false);
    };
    let Some(upload) = &mut entry.upload else {
        return Ok(false);
    };
    wasmtime::ensure!(
        (1..=MAX_CHUNK).contains(&credit) && upload.credit == 0,
        "upload requires one outstanding read of 1..={MAX_CHUNK} bytes"
    );
    upload.credit = credit;
    if !upload.remaining.is_empty() {
        let realm = entry.realm;
        let event = upload.take();
        s.data_mut().fetch_upload_event(realm, id, event);
        return Ok(true);
    }
    let deliver = entry.bridge.deliver.clone();
    let packet = entry.packet.clone().to_rooted(&mut s);
    if let Err(error) = deliver.call(&mut s, (packet, 6 + credit as i32, None, None)) {
        s.data_mut()
            .ferroscript_mut()
            .pending_fetches()
            .unwrap()
            .entries
            .remove(&id);
        return Err(error);
    }
    Ok(true)
}

pub(super) fn link<T: Host>(linker: &mut Linker<T>) -> wasmtime::Result<()> {
    linker.func_wrap(
        "ferroscript:fetch",
        "upload",
        |mut c: Caller<'_, T>,
         id: f64,
         storage: Option<Rooted<AnyRef>>,
         offset: i32,
         n: i32|
         -> wasmtime::Result<()> {
            let id = FetchId(id as u64);
            let Some(entry) = c
                .data_mut()
                .ferroscript_mut()
                .pending_fetches()
                .and_then(|p| p.entries.get_mut(&id))
            else {
                return Ok(());
            };
            let Some(upload) = &entry.upload else {
                return Ok(());
            };
            wasmtime::ensure!(upload.credit != 0, "unsolicited Fetch upload");
            let realm = entry.realm;
            let event = match n {
                -1 | -2 => {
                    entry.upload = None;
                    if n == -1 {
                        FetchUpload::Failed
                    } else {
                        FetchUpload::End
                    }
                }
                _ => {
                    wasmtime::ensure!(
                        (1..=MAX_CHUNK as i32).contains(&n),
                        "invalid Fetch upload chunk"
                    );
                    let storage =
                        storage.ok_or_else(|| wasmtime::format_err!("missing upload chunk"))?;
                    c.data_mut().runtime_charge(n as usize)?;
                    let mut out = Vec::with_capacity(n as usize);
                    let runtime = c.ferroscript_instance();
                    with_storage(
                        &mut c,
                        runtime,
                        &mut None,
                        storage,
                        offset as u32,
                        n as u32,
                        |bytes| out.extend_from_slice(bytes),
                    )?;
                    let upload = c
                        .data_mut()
                        .ferroscript_mut()
                        .pending_fetches()
                        .unwrap()
                        .entries
                        .get_mut(&id)
                        .unwrap()
                        .upload
                        .as_mut()
                        .unwrap();
                    upload.remaining = out.into();
                    upload.take()
                }
            };
            if n == -1 {
                c.data_mut()
                    .ferroscript_mut()
                    .pending_fetches()
                    .unwrap()
                    .entries
                    .remove(&id);
            }
            c.data_mut().fetch_upload_event(realm, id, event);
            Ok(())
        },
    )?;
    Ok(())
}
