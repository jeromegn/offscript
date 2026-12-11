//! Bare-metal boot artifacts for `offscript-unikernel` without `unikernel-vmm`
//! (docs/unikernel-bare-metal-boot.md):
//!
//! - [`BareMetalPack`]: the deterministic `OFFSBM01` payload (Slot 0 shared
//!   blobs, Slot 1 `unit.cwasm`, `ControlPage` template), passed as the
//!   `-initrd` of a PVH boot, a Multiboot2 `module2`, or embedded in
//!   `BOOTX64.EFI`.
//! - [`inspect_kernel`]: checks the kernel ELF's PVH note, Multiboot2 header,
//!   UEFI stub symbol and the unchanged KVM entry (`e_entry`).
//! - [`build_uefi_application`]: a self-contained PE32+ EFI application that
//!   wraps the kernel's position-independent RO `PT_LOAD` (entry
//!   `_bm_efi_main`), its `.data` and the pack. No UEFI toolchain is involved.
//! - [`build_fat32_volume`] / [`build_gpt_disk`] / [`build_uefi_esp_image`]:
//!   a GPT disk whose FAT32 EFI System Partition holds
//!   `\EFI\BOOT\BOOTX64.EFI`, bootable by OVMF and UEFI PCs from USB/NVMe.
//!
//! Everything here is pure Rust and byte-for-byte deterministic for equal
//! inputs (no timestamps, GUIDs derived from content).

use anyhow::{Context, Result, bail, ensure};
use object::Endianness;
use object::elf::{PF_W, PT_LOAD, PT_NOTE};
use object::read::elf::{ElfFile64, FileHeader as _, ProgramHeader as _};
use object::read::{Object as _, ObjectSymbol as _};
use offscript_unikernel_abi::*;
use std::borrow::Cow;

// ---------------------------------------------------------------------------
// `OFFSBM01` pack (parsed by `crates/unikernel/src/bare_metal.rs`)
// ---------------------------------------------------------------------------

/// `magic[8] version:u32 header_len:u32 entry_count:u32 entry_size:u32
/// total_len:u64 control_offset:u64 flags:u64 reserved[16]`.
pub const PACK_HEADER_LEN: usize = 64;
/// `kind:u32 flags:u32 offset:u64 len:u64 reserved:u64`.
pub const PACK_ENTRY_LEN: usize = 32;
pub const PACK_MAX_ENTRIES: usize = 16;
/// Pack data alignment (`Module::deserialize_raw` wants page-aligned images).
pub const PACK_ALIGN: usize = PAGE_SIZE as usize;

/// One blob of an `OFFSBM01` pack. Slot 0 blobs are placed after the kernel
/// in this declaration order, as `UnikernelImage::load_elf_with_capabilities`
/// places them under KVM.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u32)]
pub enum PackBlob {
    /// Tenant `unit.cwasm`, executed in place from Slot 1 (required).
    UnitCwasm = 1,
    /// Shared `runtime.cwasm` (`--link runtime` split mode).
    RuntimeCwasm = 2,
    RegexCwasm = 3,
    NormalizerCwasm = 4,
    TemporalCwasm = 5,
    IntlCwasm = 6,
    /// `FSI1` ICU4X payload.
    IntlData = 7,
    /// `FSTZ` IANA TZif pack.
    TzData = 8,
    /// `FSIC` locale index (derived from `IntlData` by [`BareMetalPack::with_intl_data`]).
    IntlCanonical = 9,
    /// Self-hosted `compiler.cwasm`.
    CompilerCwasm = 10,
}

impl PackBlob {
    pub const ALL: [PackBlob; 10] = [
        Self::UnitCwasm,
        Self::RuntimeCwasm,
        Self::RegexCwasm,
        Self::NormalizerCwasm,
        Self::TemporalCwasm,
        Self::IntlCwasm,
        Self::IntlData,
        Self::TzData,
        Self::IntlCanonical,
        Self::CompilerCwasm,
    ];

    pub fn from_u32(kind: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|k| *k as u32 == kind)
    }
}

/// Host capabilities a bare-metal guest keeps by default: both are served in
/// Ring 0 (`RDRAND`/`AES-NI`/`SHA-NI`, `deflate`) and only fall back to a
/// host call, which bare metal answers with `-ENOSYS`, when the CPU lacks them.
pub const BARE_METAL_DEFAULT_HOST_CAPS: u32 = HOST_CAP_CRYPTO | HOST_CAP_COMPRESSION;

fn zeroed_control_page() -> Box<ControlPage> {
    // SAFETY: `ControlPage` is plain integers and arrays; all-zero is valid.
    Box::new(unsafe { std::mem::zeroed() })
}

fn control_bytes(ctrl: &ControlPage) -> &[u8] {
    // SAFETY: `repr(C)` plain-old-data, 4096 bytes, no padding with invalid state.
    unsafe {
        std::slice::from_raw_parts(
            (ctrl as *const ControlPage).cast::<u8>(),
            std::mem::size_of::<ControlPage>(),
        )
    }
}

/// Builder for an `OFFSBM01` bare-metal payload. Blobs are borrowed when
/// possible, so building a pack copies each blob exactly once.
pub struct BareMetalPack<'a> {
    blobs: Vec<(PackBlob, Cow<'a, [u8]>)>,
    control: Box<ControlPage>,
}

impl<'a> BareMetalPack<'a> {
    /// A pack running `unit_cwasm` with Offscript's `wasi:cli/run` entry,
    /// a 2 MiB initial GC heap and [`BARE_METAL_DEFAULT_HOST_CAPS`].
    /// `tsc_khz`, `wall_clock_ns` and `rng_seed` stay 0: the guest calibrates
    /// them from hardware on every boot.
    pub fn new(unit_cwasm: impl Into<Cow<'a, [u8]>>) -> Self {
        let mut control = zeroed_control_page();
        control.gc_heap_initial_bytes = 2 << 20;
        control.repeat_calls = 1;
        control.flags = FLAG_BARE_METAL;
        control.host_cap_flags = BARE_METAL_DEFAULT_HOST_CAPS;
        let mut pack = Self {
            blobs: Vec::new(),
            control,
        };
        pack.set_call(CALL_OFFSCRIPT_RUN, "wasi:cli/run@0.2.1#run")
            .expect("default export name fits");
        pack.with_blob(PackBlob::UnitCwasm, unit_cwasm)
    }

    /// Add or replace one blob.
    pub fn with_blob(mut self, kind: PackBlob, bytes: impl Into<Cow<'a, [u8]>>) -> Self {
        self.blobs.retain(|(k, _)| *k != kind);
        self.blobs.push((kind, bytes.into()));
        self
    }

    pub fn with_runtime_cwasm(self, bytes: impl Into<Cow<'a, [u8]>>) -> Self {
        self.with_blob(PackBlob::RuntimeCwasm, bytes)
    }

    /// Lazy engine `index` (`0` regex, `1` normalizer, `2` temporal, `3` intl).
    pub fn with_engine_cwasm(self, index: usize, bytes: impl Into<Cow<'a, [u8]>>) -> Result<Self> {
        let kind = match index {
            0 => PackBlob::RegexCwasm,
            1 => PackBlob::NormalizerCwasm,
            2 => PackBlob::TemporalCwasm,
            3 => PackBlob::IntlCwasm,
            _ => bail!("engine index {index} out of range 0..=3"),
        };
        Ok(self.with_blob(kind, bytes))
    }

    /// `FSI1` Intl data plus its derived `FSIC` locale index (as the KVM loader).
    pub fn with_intl_data(self, bytes: impl Into<Cow<'a, [u8]>>) -> Self {
        let bytes = bytes.into();
        let index = offscript_intl_host::pack_slot0_locale_index(&bytes);
        let pack = self.with_blob(PackBlob::IntlData, bytes);
        match index {
            Some(index) => pack.with_blob(PackBlob::IntlCanonical, index),
            None => pack,
        }
    }

    pub fn with_tz_data(self, bytes: impl Into<Cow<'a, [u8]>>) -> Self {
        self.with_blob(PackBlob::TzData, bytes)
    }

    pub fn with_compiler_cwasm(self, bytes: impl Into<Cow<'a, [u8]>>) -> Self {
        self.with_blob(PackBlob::CompilerCwasm, bytes)
    }

    fn set_call(&mut self, call_kind: u32, export_name: &str) -> Result<()> {
        let name = export_name.as_bytes();
        ensure!(
            name.len() <= self.control.export_name.len(),
            "export name {export_name:?} too long"
        );
        self.control.call_kind = call_kind;
        self.control.export_name = [0; 64];
        self.control.export_name[..name.len()].copy_from_slice(name);
        self.control.export_name_len = name.len() as u32;
        Ok(())
    }

    /// Entry `call_kind` (`CALL_*`) and export name.
    pub fn with_call(mut self, call_kind: u32, export_name: &str) -> Result<Self> {
        self.set_call(call_kind, export_name)?;
        Ok(self)
    }

    pub fn with_args_f64(mut self, args: [f64; 4]) -> Self {
        self.control.args_f64 = args;
        self
    }

    pub fn with_gc_heap_initial_bytes(mut self, bytes: u64) -> Self {
        self.control.gc_heap_initial_bytes = bytes;
        self
    }

    pub fn with_repeat_calls(mut self, n: u32) -> Self {
        self.control.repeat_calls = n.max(1);
        self
    }

    /// Extra `FLAG_*` bits (`FLAG_BARE_METAL` is always set).
    pub fn with_flags(mut self, flags: u32) -> Self {
        self.control.flags |= flags;
        self
    }

    pub fn with_host_cap_flags(mut self, caps: u32) -> Self {
        self.control.host_cap_flags = caps;
        self
    }

    /// The `ControlPage` template, for fields without a dedicated setter
    /// (`net_*`, `nvme_bar0_gpa`, ...). Address, length and `magic` fields are
    /// overwritten by the guest boot stub.
    pub fn control_mut(&mut self) -> &mut ControlPage {
        &mut self.control
    }

    /// Serialize: header, sorted entry table, `ControlPage` template at 4 KiB,
    /// then each blob 4 KiB-aligned in [`PackBlob`] order.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut blobs: Vec<&(PackBlob, Cow<'a, [u8]>)> =
            self.blobs.iter().filter(|(_, b)| !b.is_empty()).collect();
        blobs.sort_by_key(|(k, _)| *k);
        ensure!(
            blobs
                .first()
                .is_some_and(|(k, _)| *k == PackBlob::UnitCwasm),
            "OFFSBM01 pack needs a non-empty Slot 1 unit.cwasm"
        );
        ensure!(blobs.len() <= PACK_MAX_ENTRIES, "too many pack entries");
        let control_off = PACK_ALIGN;
        let mut offsets = Vec::with_capacity(blobs.len());
        let mut cursor = control_off + PACK_ALIGN;
        for (_, bytes) in &blobs {
            offsets.push(cursor);
            cursor = (cursor + bytes.len()).next_multiple_of(PACK_ALIGN);
        }
        let total = offsets
            .last()
            .zip(blobs.last())
            .map_or(cursor, |(off, (_, b))| off + b.len());
        ensure!(
            total < (1 << 32),
            "OFFSBM01 pack ({total} B) must stay below 4 GiB"
        );

        let mut out = vec![0u8; total];
        out[..8].copy_from_slice(&BARE_METAL_PACK_MAGIC);
        out[8..12].copy_from_slice(&BARE_METAL_PACK_VERSION.to_le_bytes());
        out[12..16].copy_from_slice(&(PACK_HEADER_LEN as u32).to_le_bytes());
        out[16..20].copy_from_slice(&(blobs.len() as u32).to_le_bytes());
        out[20..24].copy_from_slice(&(PACK_ENTRY_LEN as u32).to_le_bytes());
        out[24..32].copy_from_slice(&(total as u64).to_le_bytes());
        out[32..40].copy_from_slice(&(control_off as u64).to_le_bytes());
        for (i, ((kind, bytes), off)) in blobs.iter().zip(&offsets).enumerate() {
            let e = PACK_HEADER_LEN + i * PACK_ENTRY_LEN;
            out[e..e + 4].copy_from_slice(&(*kind as u32).to_le_bytes());
            out[e + 8..e + 16].copy_from_slice(&(*off as u64).to_le_bytes());
            out[e + 16..e + 24].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
            out[*off..*off + bytes.len()].copy_from_slice(bytes);
        }
        // Template only: the guest fills magic, addresses and calibrated clocks.
        let mut control = zeroed_control_page();
        // SAFETY: both are `ControlPage`-sized plain data.
        unsafe { std::ptr::copy_nonoverlapping(&*self.control, &mut *control, 1) };
        control.magic = 0;
        control.tsc_khz = 0;
        control.wall_clock_ns = 0;
        control.rng_seed = [0; 4];
        control.flags |= FLAG_BARE_METAL;
        out[control_off..control_off + PACK_ALIGN].copy_from_slice(control_bytes(&control));
        Ok(out)
    }
}

/// A parsed `OFFSBM01` pack (borrowing the serialized bytes).
pub struct PackView<'b> {
    pub control: Box<ControlPage>,
    pub blobs: Vec<(PackBlob, &'b [u8])>,
}

impl PackView<'_> {
    pub fn blob(&self, kind: PackBlob) -> Option<&[u8]> {
        self.blobs.iter().find(|(k, _)| *k == kind).map(|(_, b)| *b)
    }
}

/// Validate and parse an `OFFSBM01` pack with the guest's rules.
pub fn parse_pack(bytes: &[u8]) -> Result<PackView<'_>> {
    let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let u64_at = |o: usize| u64::from_le_bytes(bytes[o..o + 8].try_into().unwrap());
    ensure!(
        bytes.len() >= PACK_HEADER_LEN,
        "pack shorter than its header"
    );
    ensure!(bytes[..8] == BARE_METAL_PACK_MAGIC, "not an OFFSBM01 pack");
    ensure!(
        u32_at(8) == BARE_METAL_PACK_VERSION,
        "unsupported pack version {}",
        u32_at(8)
    );
    ensure!(u32_at(12) as usize == PACK_HEADER_LEN && u32_at(20) as usize == PACK_ENTRY_LEN);
    let count = u32_at(16) as usize;
    let total = u64_at(24) as usize;
    let control_off = u64_at(32) as usize;
    ensure!(
        count <= PACK_MAX_ENTRIES && total <= bytes.len(),
        "pack header out of bounds"
    );
    ensure!(PACK_HEADER_LEN + count * PACK_ENTRY_LEN <= total);
    ensure!(control_off % PACK_ALIGN == 0 && control_off + PACK_ALIGN <= total);
    let mut control = zeroed_control_page();
    // SAFETY: 4096 plain bytes into a 4096-byte plain-data struct.
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes[control_off..].as_ptr(),
            (&mut *control as *mut ControlPage).cast::<u8>(),
            PACK_ALIGN,
        );
    }
    let mut blobs: Vec<(PackBlob, &[u8])> = Vec::with_capacity(count);
    for i in 0..count {
        let e = PACK_HEADER_LEN + i * PACK_ENTRY_LEN;
        let kind =
            PackBlob::from_u32(u32_at(e)).with_context(|| format!("entry {i}: unknown kind"))?;
        let (off, len) = (u64_at(e + 8) as usize, u64_at(e + 16) as usize);
        ensure!(
            len > 0 && off % PACK_ALIGN == 0 && off + len <= total,
            "entry {i} out of bounds"
        );
        ensure!(blobs.iter().all(|(k, _)| *k != kind), "duplicate {kind:?}");
        blobs.push((kind, &bytes[off..off + len]));
    }
    ensure!(
        blobs.iter().any(|(k, _)| *k == PackBlob::UnitCwasm),
        "pack lacks unit.cwasm"
    );
    Ok(PackView { control, blobs })
}

// ---------------------------------------------------------------------------
// Kernel ELF inspection
// ---------------------------------------------------------------------------

const XEN_ELFNOTE_PHYS32_ENTRY: u32 = 18;
const MULTIBOOT2_MAGIC: u32 = 0xe852_50d6;

/// Bare-metal entry points and segments of an `offscript-unikernel` ELF.
#[derive(Debug, Clone)]
pub struct BareMetalKernel<'a> {
    /// `e_entry` == `_unikernel_start64` (the unchanged KVM entry).
    pub entry64: u64,
    /// `XEN_ELFNOTE_PHYS32_ENTRY` == `_pvh_start32`.
    pub pvh_entry32: u64,
    /// File offset of the Multiboot2 header (< 32 KiB, 8-byte aligned).
    pub mb2_header_offset: usize,
    /// `_bm_efi_main`.
    pub efi_entry: u64,
    /// RO `PT_LOAD` (`.text` + `.rodata`), linked at `SLOT0_GPA`.
    pub ro: &'a [u8],
    /// RW `PT_LOAD` initialized bytes (`.data`), linked at `rw_vaddr`.
    pub rw_data: &'a [u8],
    pub rw_vaddr: u64,
    /// `rw_vaddr + p_memsz` (end of `.bss`).
    pub rw_end: u64,
}

/// Parse and verify the bare-metal boot contract of a kernel ELF.
pub fn inspect_kernel(elf_bytes: &[u8]) -> Result<BareMetalKernel<'_>> {
    let elf =
        ElfFile64::<Endianness>::parse(elf_bytes).context("parsing offscript-unikernel ELF64")?;
    let endian = elf.endian();
    let header = elf.elf_header();
    ensure!(
        header.e_type(endian) == object::elf::ET_EXEC,
        "kernel must be ET_EXEC"
    );
    ensure!(
        header.e_machine(endian) == object::elf::EM_X86_64,
        "kernel must be x86_64"
    );
    let symbol = |name: &str| -> Result<u64> {
        elf.symbols()
            .find(|s| s.name() == Ok(name))
            .map(|s| s.address())
            .with_context(|| format!("kernel ELF lacks symbol {name}"))
    };
    let entry64 = header.e_entry(endian);
    ensure!(
        entry64 == symbol("_unikernel_start64")?,
        "e_entry {entry64:#x} is not _unikernel_start64"
    );

    let mut ro: Option<&[u8]> = None;
    let mut rw = None;
    let mut pvh_entry32 = None;
    for phdr in elf.elf_program_headers() {
        match phdr.p_type(endian) {
            PT_LOAD if phdr.p_memsz(endian) > 0 => {
                let data = phdr
                    .data(endian, elf_bytes)
                    .map_err(|_| anyhow::anyhow!("invalid PT_LOAD"))?;
                let vaddr = phdr.p_vaddr(endian);
                ensure!(
                    phdr.p_paddr(endian) == vaddr,
                    "PT_LOAD {vaddr:#x}: paddr != vaddr"
                );
                if (phdr.p_flags(endian) & PF_W) == object::elf::ProgramFlags(0) {
                    ensure!(
                        ro.is_none() && vaddr == SLOT0_GPA,
                        "RO PT_LOAD must be one at Slot 0"
                    );
                    ensure!(
                        phdr.p_memsz(endian) == phdr.p_filesz(endian),
                        "RO PT_LOAD has .bss"
                    );
                    ro = Some(data);
                } else {
                    ensure!(
                        rw.is_none() && vaddr == KERNEL_RW_GPA,
                        "RW PT_LOAD must be one at KERNEL_RW_GPA"
                    );
                    rw = Some((data, vaddr, vaddr + phdr.p_memsz(endian)));
                }
            }
            PT_NOTE => {
                if let Some(mut notes) = phdr
                    .notes(endian, elf_bytes)
                    .map_err(|_| anyhow::anyhow!("invalid PT_NOTE"))?
                {
                    while let Some(note) =
                        notes.next().map_err(|_| anyhow::anyhow!("invalid note"))?
                    {
                        if note.name() == b"Xen".as_slice()
                            && note.n_type(endian)
                                == object::elf::NoteType(XEN_ELFNOTE_PHYS32_ENTRY)
                        {
                            let desc = note.desc();
                            ensure!(desc.len() >= 4, "short PHYS32_ENTRY note");
                            let mut buf = [0u8; 8];
                            buf[..desc.len().min(8)].copy_from_slice(&desc[..desc.len().min(8)]);
                            pvh_entry32 = Some(u64::from_le_bytes(buf));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let ro = ro.context("kernel has no RO PT_LOAD")?;
    let (rw_data, rw_vaddr, rw_end) = rw.context("kernel has no RW PT_LOAD")?;
    let pvh_entry32 = pvh_entry32.context("kernel lacks the Xen PVH PHYS32_ENTRY note")?;
    ensure!(
        pvh_entry32 == symbol("_pvh_start32")?,
        "PVH note does not point at _pvh_start32"
    );
    ensure!(pvh_entry32 < (1 << 32), "PVH entry must be below 4 GiB");
    ensure!(
        symbol("__unikernel_ro_start")? == SLOT0_GPA,
        "__unikernel_ro_start must be SLOT0_GPA"
    );

    let mb2_header_offset = (0..elf_bytes.len().min(32 * 1024).saturating_sub(16))
        .step_by(8)
        .find(|&o| {
            let w = |i: usize| u32::from_le_bytes(elf_bytes[o + i..o + i + 4].try_into().unwrap());
            w(0) == MULTIBOOT2_MAGIC
                && w(4) == 0
                && w(0)
                    .wrapping_add(w(4))
                    .wrapping_add(w(8))
                    .wrapping_add(w(12))
                    == 0
        })
        .context("kernel lacks a Multiboot2 header in its first 32 KiB")?;

    Ok(BareMetalKernel {
        entry64,
        pvh_entry32,
        mb2_header_offset,
        efi_entry: symbol("_bm_efi_main")?,
        ro,
        rw_data,
        rw_vaddr,
        rw_end,
    })
}

// ---------------------------------------------------------------------------
// PE32+ `BOOTX64.EFI`
// ---------------------------------------------------------------------------

/// Image layout contract shared with the guest stub (`bare_metal.rs`).
const EFI_BOOT_BLOCK_MAGIC: [u8; 8] = *b"OFFSBMEF";
const EFI_DOS_STUB_MARKER: usize = 0x40;
const EFI_RO_RVA: u32 = 0x1000;
const EFI_BOOT_BLOCK_LEN: usize = 64;
/// Handoff block + boot info (`0x2000`) + `GetMemoryMap` buffer (64 KiB).
const EFI_SCRATCH_LEN: u32 = 0x2000 + 0x1_0000;
const PE_ALIGN: u32 = 0x1000;
const PE_OFFSET: usize = 0x80;
const PE_SECTIONS: usize = 3;

fn align_u32(v: u32, a: u32) -> u32 {
    v.div_ceil(a) * a
}

fn put(buf: &mut [u8], off: usize, bytes: &[u8]) {
    buf[off..off + bytes.len()].copy_from_slice(bytes);
}

/// Build a self-contained x86_64 EFI application (`IMAGE_SUBSYSTEM_EFI_APPLICATION`).
///
/// Sections: `.text` = the kernel's RO `PT_LOAD` at RVA `0x1000` (entry
/// `_bm_efi_main`, MS x64 ABI), `.data` = boot block + kernel `.data` + pack +
/// zero-filled scratch, `.reloc` = one empty base-relocation block (the code
/// is position-independent; firmware may load the image anywhere).
pub fn build_uefi_application(kernel_elf: &[u8], pack: &[u8]) -> Result<Vec<u8>> {
    let kernel = inspect_kernel(kernel_elf)?;
    parse_pack(pack).context("embedding OFFSBM01 pack")?;
    let ro_len = u32::try_from(kernel.ro.len())?;
    let rw_len = u32::try_from(kernel.rw_data.len())?;
    let pack_len = u32::try_from(pack.len())?;
    let entry_rva = EFI_RO_RVA + u32::try_from(kernel.efi_entry - SLOT0_GPA)?;
    ensure!(
        entry_rva < EFI_RO_RVA + ro_len,
        "_bm_efi_main outside the RO segment"
    );

    let text_raw = align_u32(ro_len, PE_ALIGN);
    let data_rva = EFI_RO_RVA + text_raw;
    let rw_off = PE_ALIGN;
    let pack_off = rw_off + align_u32(rw_len, PE_ALIGN);
    let data_raw = pack_off + align_u32(pack_len, PE_ALIGN);
    let scratch_off = data_raw;
    let data_vsize = data_raw + EFI_SCRATCH_LEN;
    let reloc_rva = data_rva + align_u32(data_vsize, PE_ALIGN);
    let image_size = reloc_rva + PE_ALIGN;
    let file_len = (PE_ALIGN + text_raw + data_raw + PE_ALIGN) as usize;
    ensure!(u64::from(image_size) < (1 << 31), "EFI image too large");

    let mut out = vec![0u8; file_len];
    // DOS header + stub marker read by the guest stub.
    put(&mut out, 0, b"MZ");
    put(&mut out, 0x3c, &(PE_OFFSET as u32).to_le_bytes());
    put(&mut out, EFI_DOS_STUB_MARKER, &EFI_BOOT_BLOCK_MAGIC);
    put(&mut out, EFI_DOS_STUB_MARKER + 8, &data_rva.to_le_bytes());

    // COFF file header.
    let mut o = PE_OFFSET;
    put(&mut out, o, b"PE\0\0");
    o += 4;
    put(&mut out, o, &0x8664u16.to_le_bytes());
    put(&mut out, o + 2, &(PE_SECTIONS as u16).to_le_bytes());
    put(&mut out, o + 16, &240u16.to_le_bytes());
    // EXECUTABLE_IMAGE | LARGE_ADDRESS_AWARE | LINE_NUMS_STRIPPED | LOCAL_SYMS_STRIPPED | DEBUG_STRIPPED
    put(&mut out, o + 18, &0x022eu16.to_le_bytes());
    o += 20;

    // PE32+ optional header.
    let opt = o;
    put(&mut out, opt, &0x20bu16.to_le_bytes());
    put(&mut out, opt + 4, &text_raw.to_le_bytes()); // SizeOfCode
    put(&mut out, opt + 8, &(data_raw + PE_ALIGN).to_le_bytes()); // SizeOfInitializedData
    put(&mut out, opt + 12, &EFI_SCRATCH_LEN.to_le_bytes()); // SizeOfUninitializedData
    put(&mut out, opt + 16, &entry_rva.to_le_bytes());
    put(&mut out, opt + 20, &EFI_RO_RVA.to_le_bytes()); // BaseOfCode
    // ImageBase 0: relocatable anywhere (as Linux's EFI stub).
    put(&mut out, opt + 32, &PE_ALIGN.to_le_bytes()); // SectionAlignment
    put(&mut out, opt + 36, &PE_ALIGN.to_le_bytes()); // FileAlignment
    put(&mut out, opt + 56, &image_size.to_le_bytes());
    put(&mut out, opt + 60, &PE_ALIGN.to_le_bytes()); // SizeOfHeaders
    put(&mut out, opt + 68, &10u16.to_le_bytes()); // IMAGE_SUBSYSTEM_EFI_APPLICATION
    // DYNAMIC_BASE | NX_COMPAT: sections are W^X and the stub only executes `.text`.
    put(&mut out, opt + 70, &0x0140u16.to_le_bytes());
    put(&mut out, opt + 72, &0x10_0000u64.to_le_bytes()); // SizeOfStackReserve
    put(&mut out, opt + 80, &0x1_0000u64.to_le_bytes()); // SizeOfStackCommit
    put(&mut out, opt + 88, &0x10_0000u64.to_le_bytes()); // SizeOfHeapReserve
    put(&mut out, opt + 96, &0x1_0000u64.to_le_bytes()); // SizeOfHeapCommit
    put(&mut out, opt + 108, &16u32.to_le_bytes()); // NumberOfRvaAndSizes
    // Data directory 5: base relocations.
    put(&mut out, opt + 112 + 5 * 8, &reloc_rva.to_le_bytes());
    put(&mut out, opt + 112 + 5 * 8 + 4, &12u32.to_le_bytes());
    o = opt + 240;

    // Section table.
    let sections: [(&[u8; 8], u32, u32, u32, u32, u32); PE_SECTIONS] = [
        // name, VirtualSize, RVA, SizeOfRawData, PointerToRawData, Characteristics
        (
            b".text\0\0\0",
            ro_len,
            EFI_RO_RVA,
            text_raw,
            PE_ALIGN,
            0x6000_0020,
        ),
        (
            b".data\0\0\0",
            data_vsize,
            data_rva,
            data_raw,
            PE_ALIGN + text_raw,
            0xc000_0040,
        ),
        (
            b".reloc\0\0",
            12,
            reloc_rva,
            PE_ALIGN,
            PE_ALIGN + text_raw + data_raw,
            0x4200_0040,
        ),
    ];
    for (name, vsize, rva, raw, ptr, flags) in sections {
        put(&mut out, o, name);
        put(&mut out, o + 8, &vsize.to_le_bytes());
        put(&mut out, o + 12, &rva.to_le_bytes());
        put(&mut out, o + 16, &raw.to_le_bytes());
        put(&mut out, o + 20, &ptr.to_le_bytes());
        put(&mut out, o + 36, &flags.to_le_bytes());
        o += 40;
    }
    ensure!(o <= PE_ALIGN as usize);

    // `.text`: RO segment.
    put(&mut out, PE_ALIGN as usize, kernel.ro);
    // `.data`: boot block, kernel `.data`, pack (scratch is zero-filled by the loader).
    let data = (PE_ALIGN + text_raw) as usize;
    let mut block = [0u8; EFI_BOOT_BLOCK_LEN];
    put(&mut block, 0, &EFI_BOOT_BLOCK_MAGIC);
    put(&mut block, 8, &1u32.to_le_bytes());
    put(&mut block, 12, &(EFI_BOOT_BLOCK_LEN as u32).to_le_bytes());
    for (i, v) in [
        EFI_RO_RVA,
        ro_len,
        data_rva + rw_off,
        rw_len,
        data_rva + pack_off,
        pack_len,
        data_rva + scratch_off,
        EFI_SCRATCH_LEN,
    ]
    .into_iter()
    .enumerate()
    {
        put(&mut block, 16 + i * 4, &v.to_le_bytes());
    }
    put(&mut block, 48, &kernel.rw_vaddr.to_le_bytes());
    put(
        &mut block,
        56,
        &kernel.rw_end.next_multiple_of(HUGE_PAGE_SIZE).to_le_bytes(),
    );
    put(&mut out, data, &block);
    put(&mut out, data + rw_off as usize, kernel.rw_data);
    put(&mut out, data + pack_off as usize, pack);
    // `.reloc`: one block, PageRVA 0, two IMAGE_REL_BASED_ABSOLUTE (no-op) entries.
    let reloc = (PE_ALIGN + text_raw + data_raw) as usize;
    put(&mut out, reloc + 4, &12u32.to_le_bytes());
    Ok(out)
}

// ---------------------------------------------------------------------------
// FAT32 volume + GPT disk
// ---------------------------------------------------------------------------

const SECTOR: usize = 512;
const FAT32_RESERVED_SECTORS: u32 = 32;
const FAT32_MIN_CLUSTERS: u64 = 65_525;
const FAT_EOC: u32 = 0x0fff_ffff;
/// 2026-01-01 00:00:00 (FAT date/time): fixed for reproducible images.
const FAT_DATE: u16 = ((2026 - 1980) << 9) | (1 << 5) | 1;
const FAT_ATTR_DIR: u8 = 0x10;
const FAT_ATTR_VOLUME_ID: u8 = 0x08;

struct FatNode<'f> {
    name: [u8; 11],
    parent: usize,
    data: Option<&'f [u8]>,
    children: Vec<usize>,
    first_cluster: u32,
    clusters: u32,
}

/// Uppercase 8.3 short name (`BOOTX64.EFI` -> `"BOOTX64 EFI"`).
fn short_name(component: &str) -> Result<[u8; 11]> {
    let (base, ext) = component.split_once('.').unwrap_or((component, ""));
    let valid = |s: &str, max: usize| {
        s.len() <= max
            && s.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    };
    ensure!(
        !base.is_empty() && valid(base, 8) && valid(ext, 3),
        "{component:?} is not an uppercase 8.3 name"
    );
    let mut name = [b' '; 11];
    name[..base.len()].copy_from_slice(base.as_bytes());
    name[8..8 + ext.len()].copy_from_slice(ext.as_bytes());
    Ok(name)
}

fn dir_entry(name: &[u8; 11], attr: u8, cluster: u32, size: u32) -> [u8; 32] {
    let mut e = [0u8; 32];
    e[..11].copy_from_slice(name);
    e[11] = attr;
    for off in [16, 18, 24] {
        e[off..off + 2].copy_from_slice(&FAT_DATE.to_le_bytes());
    }
    e[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
    e[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
    e[28..32].copy_from_slice(&size.to_le_bytes());
    e
}

/// Build a FAT32 volume containing `files` (`"EFI/BOOT/BOOTX64.EFI"` paths,
/// uppercase 8.3 components). 512-byte sectors, 2 FATs, 512 B clusters up to
/// 200 MiB of data (4 KiB beyond), at least 65 525 clusters as FAT32 requires.
pub fn build_fat32_volume(files: &[(&str, &[u8])], label: &str) -> Result<Vec<u8>> {
    let mut nodes = vec![FatNode {
        name: [b' '; 11],
        parent: 0,
        data: None,
        children: Vec::new(),
        first_cluster: 0,
        clusters: 0,
    }];
    for (path, data) in files {
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        ensure!(!parts.is_empty(), "empty path");
        let mut dir = 0;
        for (i, part) in parts.iter().enumerate() {
            let name = short_name(part)?;
            let is_file = i + 1 == parts.len();
            let existing = nodes[dir]
                .children
                .iter()
                .copied()
                .find(|&c| nodes[c].name == name);
            dir = match existing {
                Some(c) => {
                    ensure!(
                        !is_file && nodes[c].data.is_none(),
                        "duplicate path {path:?}"
                    );
                    c
                }
                None => {
                    nodes.push(FatNode {
                        name,
                        parent: dir,
                        data: is_file.then_some(*data),
                        children: Vec::new(),
                        first_cluster: 0,
                        clusters: 0,
                    });
                    let id = nodes.len() - 1;
                    nodes[dir].children.push(id);
                    id
                }
            };
        }
    }

    let data_bytes: u64 = files.iter().map(|(_, d)| d.len() as u64).sum();
    let spc: u32 = if data_bytes <= 200 << 20 { 1 } else { 8 };
    let cluster_bytes = SECTOR as u64 * u64::from(spc);
    // Root: label + entries; subdirectories: `.`, `..` + entries.
    let mut next_cluster = 2u32;
    for id in 0..nodes.len() {
        let bytes = match nodes[id].data {
            Some(d) => d.len() as u64,
            None => (nodes[id].children.len() as u64 + if id == 0 { 1 } else { 2 }) * 32,
        };
        let clusters = u32::try_from(bytes.div_ceil(cluster_bytes))?;
        nodes[id].clusters = clusters;
        if clusters > 0 {
            nodes[id].first_cluster = next_cluster;
            next_cluster += clusters;
        }
    }
    let used = u64::from(next_cluster - 2);
    let clusters = (used + 1024).max(FAT32_MIN_CLUSTERS + 64);
    let fat_sectors = u32::try_from(((clusters + 2) * 4).div_ceil(SECTOR as u64))?;
    let data_start = FAT32_RESERVED_SECTORS + 2 * fat_sectors;
    let total_sectors = u32::try_from(u64::from(data_start) + clusters * u64::from(spc))?;
    let mut vol = vec![0u8; total_sectors as usize * SECTOR];

    // Boot sector (BPB), FSInfo, and their backups at sectors 6/7.
    let mut bs = [0u8; SECTOR];
    put(&mut bs, 0, &[0xeb, 0x58, 0x90]);
    put(&mut bs, 3, b"OFFSCRPT");
    put(&mut bs, 11, &(SECTOR as u16).to_le_bytes());
    bs[13] = spc as u8;
    put(&mut bs, 14, &(FAT32_RESERVED_SECTORS as u16).to_le_bytes());
    bs[16] = 2;
    bs[21] = 0xf8;
    put(&mut bs, 24, &63u16.to_le_bytes());
    put(&mut bs, 26, &255u16.to_le_bytes());
    put(&mut bs, 28, &(GPT_PARTITION_LBA as u32).to_le_bytes()); // hidden sectors
    put(&mut bs, 32, &total_sectors.to_le_bytes());
    put(&mut bs, 36, &fat_sectors.to_le_bytes());
    put(&mut bs, 44, &2u32.to_le_bytes()); // root cluster
    put(&mut bs, 48, &1u16.to_le_bytes()); // FSInfo sector
    put(&mut bs, 50, &6u16.to_le_bytes()); // backup boot sector
    bs[64] = 0x80;
    bs[66] = 0x29;
    let mut seed = Vec::new();
    for (path, d) in files {
        seed.extend_from_slice(path.as_bytes());
        seed.extend_from_slice(&(d.len() as u64).to_le_bytes());
        seed.extend_from_slice(&d[..d.len().min(4096)]);
    }
    put(&mut bs, 67, &crate::snapshot::sha256_bytes(&seed)[..4]); // volume serial
    let mut vol_label = [b' '; 11];
    for (dst, src) in vol_label
        .iter_mut()
        .zip(label.bytes().map(|b| b.to_ascii_uppercase()))
    {
        *dst = src;
    }
    put(&mut bs, 71, &vol_label);
    put(&mut bs, 82, b"FAT32   ");
    put(&mut bs, 510, &[0x55, 0xaa]);
    let mut fsinfo = [0u8; SECTOR];
    put(&mut fsinfo, 0, &0x4161_5252u32.to_le_bytes());
    put(&mut fsinfo, 484, &0x6141_7272u32.to_le_bytes());
    put(
        &mut fsinfo,
        488,
        &u32::try_from(clusters - used)?.to_le_bytes(),
    );
    put(&mut fsinfo, 492, &next_cluster.to_le_bytes());
    put(&mut fsinfo, 508, &0xaa55_0000u32.to_le_bytes());
    for base in [0, 6] {
        put(&mut vol, base * SECTOR, &bs);
        put(&mut vol, (base + 1) * SECTOR, &fsinfo);
        put(&mut vol, (base + 2) * SECTOR + 510, &[0x55, 0xaa]);
    }

    // FAT: media + EOC, then one contiguous chain per node.
    let mut fat = vec![0u8; fat_sectors as usize * SECTOR];
    put(&mut fat, 0, &0x0fff_fff8u32.to_le_bytes());
    put(&mut fat, 4, &FAT_EOC.to_le_bytes());
    for node in &nodes {
        for i in 0..node.clusters {
            let c = node.first_cluster + i;
            let next = if i + 1 == node.clusters {
                FAT_EOC
            } else {
                c + 1
            };
            put(&mut fat, c as usize * 4, &next.to_le_bytes());
        }
    }
    for copy in 0..2u32 {
        let off = (FAT32_RESERVED_SECTORS + copy * fat_sectors) as usize * SECTOR;
        put(&mut vol, off, &fat);
    }

    // Data: directory tables and file contents.
    let cluster_off = |c: u32| (data_start as usize + (c as usize - 2) * spc as usize) * SECTOR;
    for (id, node) in nodes.iter().enumerate() {
        if node.clusters == 0 {
            continue;
        }
        let at = cluster_off(node.first_cluster);
        if let Some(d) = node.data {
            put(&mut vol, at, d);
            continue;
        }
        let mut entries: Vec<[u8; 32]> = Vec::new();
        if id == 0 {
            entries.push(dir_entry(&vol_label, FAT_ATTR_VOLUME_ID, 0, 0));
        } else {
            let parent = if node.parent == 0 {
                0
            } else {
                nodes[node.parent].first_cluster
            };
            entries.push(dir_entry(
                b".          ",
                FAT_ATTR_DIR,
                node.first_cluster,
                0,
            ));
            entries.push(dir_entry(b"..         ", FAT_ATTR_DIR, parent, 0));
        }
        for &c in &node.children {
            let child = &nodes[c];
            entries.push(match child.data {
                Some(d) => dir_entry(
                    &child.name,
                    0x20,
                    child.first_cluster,
                    u32::try_from(d.len())?,
                ),
                None => dir_entry(&child.name, FAT_ATTR_DIR, child.first_cluster, 0),
            });
        }
        for (i, e) in entries.iter().enumerate() {
            put(&mut vol, at + i * 32, e);
        }
    }
    Ok(vol)
}

const GPT_PARTITION_LBA: u64 = 2048;
const GPT_ENTRIES: usize = 128;
const GPT_ENTRY_LEN: usize = 128;
/// EFI System Partition type GUID `C12A7328-F81F-11D2-BA4B-00A0C93EC93B` (on-disk order).
const ESP_TYPE_GUID: [u8; 16] = [
    0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b,
];

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// Random-looking (version 4) GUID derived from `seed`.
fn derived_guid(seed: &[u8]) -> [u8; 16] {
    let mut g = [0u8; 16];
    g.copy_from_slice(&crate::snapshot::sha256_bytes(seed)[..16]);
    g[7] = (g[7] & 0x0f) | 0x40;
    g[8] = (g[8] & 0x3f) | 0x80;
    g
}

/// Wrap a FAT volume as the single EFI System Partition (1 MiB-aligned) of a
/// GPT disk with a protective MBR and a backup header.
pub fn build_gpt_disk(esp_volume: &[u8]) -> Result<Vec<u8>> {
    ensure!(esp_volume.len() % SECTOR == 0, "volume not sector-aligned");
    let part_sectors = (esp_volume.len() / SECTOR) as u64;
    let entries_sectors = (GPT_ENTRIES * GPT_ENTRY_LEN / SECTOR) as u64;
    let total = (GPT_PARTITION_LBA + part_sectors + entries_sectors + 1).next_multiple_of(2048);
    let last_lba = total - 1;
    let mut disk = vec![0u8; total as usize * SECTOR];

    // Protective MBR.
    let mbr_part = 446;
    disk[mbr_part + 1..mbr_part + 4].copy_from_slice(&[0x00, 0x02, 0x00]);
    disk[mbr_part + 4] = 0xee;
    disk[mbr_part + 5..mbr_part + 8].copy_from_slice(&[0xff, 0xff, 0xff]);
    put(&mut disk, mbr_part + 8, &1u32.to_le_bytes());
    put(
        &mut disk,
        mbr_part + 12,
        &u32::try_from(last_lba.min(0xffff_ffff))?.to_le_bytes(),
    );
    put(&mut disk, 510, &[0x55, 0xaa]);

    let seed = crate::snapshot::sha256_bytes(esp_volume);
    let disk_guid = derived_guid(&[&seed[..], b"disk"].concat());
    let part_guid = derived_guid(&[&seed[..], b"esp"].concat());
    let mut entries = vec![0u8; GPT_ENTRIES * GPT_ENTRY_LEN];
    put(&mut entries, 0, &ESP_TYPE_GUID);
    put(&mut entries, 16, &part_guid);
    put(&mut entries, 32, &GPT_PARTITION_LBA.to_le_bytes());
    put(
        &mut entries,
        40,
        &(GPT_PARTITION_LBA + part_sectors - 1).to_le_bytes(),
    );
    for (i, ch) in "EFI System Partition".encode_utf16().enumerate() {
        put(&mut entries, 56 + i * 2, &ch.to_le_bytes());
    }
    let entries_crc = crc32(&entries);

    let header = |my_lba: u64, alt_lba: u64, entries_lba: u64| {
        let mut h = [0u8; 92];
        put(&mut h, 0, b"EFI PART");
        put(&mut h, 8, &0x0001_0000u32.to_le_bytes());
        put(&mut h, 12, &92u32.to_le_bytes());
        put(&mut h, 24, &my_lba.to_le_bytes());
        put(&mut h, 32, &alt_lba.to_le_bytes());
        put(&mut h, 40, &(2 + entries_sectors).to_le_bytes()); // first usable
        put(&mut h, 48, &(last_lba - entries_sectors - 1).to_le_bytes()); // last usable
        put(&mut h, 56, &disk_guid);
        put(&mut h, 72, &entries_lba.to_le_bytes());
        put(&mut h, 80, &(GPT_ENTRIES as u32).to_le_bytes());
        put(&mut h, 84, &(GPT_ENTRY_LEN as u32).to_le_bytes());
        put(&mut h, 88, &entries_crc.to_le_bytes());
        let crc = crc32(&h);
        put(&mut h, 16, &crc.to_le_bytes());
        h
    };
    let backup_entries_lba = last_lba - entries_sectors;
    put(&mut disk, SECTOR, &header(1, last_lba, 2));
    put(&mut disk, 2 * SECTOR, &entries);
    put(&mut disk, backup_entries_lba as usize * SECTOR, &entries);
    put(
        &mut disk,
        last_lba as usize * SECTOR,
        &header(last_lba, 1, backup_entries_lba),
    );
    put(&mut disk, GPT_PARTITION_LBA as usize * SECTOR, esp_volume);
    Ok(disk)
}

/// Byte offset of the ESP inside [`build_gpt_disk`] images (for `mtools -i img@@1M`).
pub const ESP_PARTITION_OFFSET: u64 = GPT_PARTITION_LBA * SECTOR as u64;

/// A bootable GPT disk image: FAT32 ESP with `\EFI\BOOT\BOOTX64.EFI` (kernel
/// and `OFFSBM01` pack embedded) for OVMF (`-drive format=raw,file=...`) or a
/// USB stick / NVMe drive on UEFI hardware.
pub fn build_uefi_esp_image(kernel_elf: &[u8], pack: &[u8]) -> Result<Vec<u8>> {
    let efi = build_uefi_application(kernel_elf, pack)?;
    let volume = build_fat32_volume(&[("EFI/BOOT/BOOTX64.EFI", &efi)], "OFFSCRIPT")?;
    build_gpt_disk(&volume)
}
