//! Measurement/API example. The digest file is prepared outside this process;
//! it is exactly 32 SHA-256 digest bytes, never a URL or a textual cache key.
#[global_allocator]
static ALLOCATOR: offscript::native_allocator::NativeAllocator = offscript::native_allocator::NATIVE_ALLOCATOR;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let source = std::fs::read_to_string(args.next().ok_or_else(|| anyhow::anyhow!("source path required"))?)?;
    let digest = args.next().map(std::fs::read).transpose()?;
    let lazy = offscript::lazy::LazyOptions { tier_threshold: Some(1000), batch_bytes: 1, ..Default::default() };
    let result = offscript::with_guest_stack(|| {
        let options = offscript::RunOptions::default();
        match digest {
            Some(bytes) => {
                let bytes: [u8; 32] = bytes.try_into().map_err(|_| anyhow::anyhow!("SHA-256 digest file must have exactly 32 bytes"))?;
                let identity = offscript::SourceIdentity::new(offscript::SourceDigestAlgorithm::Sha256, bytes);
                offscript::run_lazy_program_with_source_identity(&source, identity, &lazy, options)
            }
            None => offscript::run_lazy_program(&source, &lazy, options),
        }
    })?;
    print!("{result}");
    Ok(())
}
