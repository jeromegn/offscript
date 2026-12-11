//! Host-side interoperability harness: drives QEMU's reference
//! `-device nvme` through the `qtest` protocol (PCI config cycles, BAR0 MMIO,
//! and guest-RAM DMA buffers), running the exact same [`pci`] / [`nvme`] /
//! [`fat32`] code the Ring-0 unikernel uses. The resulting disk image is then
//! checked with `fsck.fat` and mtools.

use std::boxed::Box;
use std::cell::RefCell;
use std::format;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::string::{String, ToString};
use std::time::{Duration, Instant};
use std::vec::Vec;

use crate::nvme::{DmaRegion, Hal, PAGE};
use crate::pci::{Bdf, ConfigAccess};

pub struct Qtest {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
    child: Child,
    sock: PathBuf,
}

pub fn find_tool(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let extra = ["/run/current-system/sw/bin"];
    std::env::split_paths(&path)
        .chain(extra.iter().map(PathBuf::from))
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

impl Qtest {
    pub fn spawn(qemu: &Path, image: &Path) -> Self {
        static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let sock = std::env::temp_dir().join(format!("offs-nvme-qtest-{}-{n}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).expect("bind qtest socket");
        let child = Command::new(qemu)
            .args(["-machine", "pc,accel=qtest", "-display", "none", "-nodefaults", "-m", "64M"])
            .arg("-qtest")
            .arg(format!("unix:{}", sock.display()))
            .arg("-drive")
            .arg(format!("file={},if=none,id=nv0,format=raw", image.display()))
            .args(["-device", "nvme,drive=nv0,serial=OFFSNVME"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .expect("spawn qemu-system-x86_64");
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let stream = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "qemu did not connect to qtest socket");
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => panic!("qtest accept: {e}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let reader = BufReader::new(stream.try_clone().unwrap());
        Self { stream, reader, child, sock }
    }

    fn cmd(&mut self, line: &str) -> String {
        self.stream.write_all(line.as_bytes()).unwrap();
        self.stream.write_all(b"\n").unwrap();
        loop {
            let mut resp = String::new();
            let n = self.reader.read_line(&mut resp).expect("qtest read");
            assert!(n > 0, "qtest connection closed during `{line}`");
            if resp.starts_with("IRQ") {
                continue;
            }
            assert!(resp.starts_with("OK"), "qtest `{line}` -> {resp}");
            return resp.trim_end().into();
        }
    }

    fn value(&mut self, line: &str) -> u64 {
        let r = self.cmd(line);
        let hex = r.split_whitespace().nth(1).expect("qtest value");
        u64::from_str_radix(hex.trim_start_matches("0x"), 16).unwrap()
    }

    pub fn outl(&mut self, port: u16, v: u32) {
        self.cmd(&format!("outl {port:#x} {v:#x}"));
    }
    pub fn inl(&mut self, port: u16) -> u32 {
        self.value(&format!("inl {port:#x}")) as u32
    }
    pub fn readl(&mut self, addr: u64) -> u32 {
        self.value(&format!("readl {addr:#x}")) as u32
    }
    pub fn writel(&mut self, addr: u64, v: u32) {
        self.cmd(&format!("writel {addr:#x} {v:#x}"));
    }
    pub fn read_mem(&mut self, addr: u64, out: &mut [u8]) {
        let r = self.cmd(&format!("read {addr:#x} {:#x}", out.len()));
        let hex = r.split_whitespace().nth(1).unwrap().trim_start_matches("0x");
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
        }
    }
    pub fn write_mem(&mut self, addr: u64, data: &[u8]) {
        let mut s = String::with_capacity(32 + data.len() * 2);
        s.push_str(&format!("write {addr:#x} {:#x} 0x", data.len()));
        for b in data {
            s.push_str(&format!("{b:02x}"));
        }
        self.cmd(&s);
    }
    pub fn clock_step(&mut self, ns: u64) {
        self.cmd(&format!("clock_step {ns}"));
    }
}

impl Drop for Qtest {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.sock);
    }
}

pub struct QtestCfg(pub Rc<RefCell<Qtest>>);

impl ConfigAccess for QtestCfg {
    fn read32(&mut self, bdf: Bdf, offset: u8) -> u32 {
        let mut q = self.0.borrow_mut();
        q.outl(0xcf8, bdf.config_address(offset));
        q.inl(0xcfc)
    }
    fn write32(&mut self, bdf: Bdf, offset: u8, value: u32) {
        let mut q = self.0.borrow_mut();
        q.outl(0xcf8, bdf.config_address(offset));
        q.outl(0xcfc, value);
    }
}

/// DMA regions live in QEMU guest RAM (bump-allocated from 1 MiB) with a host
/// shadow copy synchronized on `sync_for_*`; caller buffers always bounce.
pub struct QtestHal {
    q: Rc<RefCell<Qtest>>,
    bar: u64,
    next_gpa: u64,
    regions: Vec<(usize, u64, usize, Box<[u8]>)>,
    pub polls: u64,
}

impl QtestHal {
    pub fn new(q: Rc<RefCell<Qtest>>, bar: u64) -> Self {
        Self { q, bar, next_gpa: 0x10_0000, regions: Vec::new(), polls: 0 }
    }

    fn gpa_of(&self, virt: usize, len: usize) -> u64 {
        for (v, g, l, _) in &self.regions {
            if virt >= *v && virt + len <= v + l {
                return g + (virt - v) as u64;
            }
        }
        panic!("qtest DMA sync outside any region: {virt:#x}+{len}");
    }
}

impl Hal for QtestHal {
    fn mmio_read32(&mut self, off: usize) -> u32 {
        self.q.borrow_mut().readl(self.bar + off as u64)
    }
    fn mmio_write32(&mut self, off: usize, val: u32) {
        self.q.borrow_mut().writel(self.bar + off as u64, val)
    }
    fn dma_alloc(&mut self, pages: usize) -> Option<DmaRegion> {
        let len = pages * PAGE;
        let mut shadow = std::vec![0u8; len].into_boxed_slice();
        let virt = shadow.as_mut_ptr();
        let gpa = self.next_gpa;
        self.next_gpa += len as u64;
        self.q.borrow_mut().cmd(&format!("memset {gpa:#x} {len:#x} 0"));
        self.regions.push((virt as usize, gpa, len, shadow));
        Some(DmaRegion { virt, phys: gpa, len })
    }
    fn dma_free(&mut self, region: DmaRegion) {
        self.regions.retain(|(v, ..)| *v != region.virt as usize);
    }
    fn dma_translate(&mut self, _virt: usize, _device_writes: bool) -> Option<u64> {
        None
    }
    fn sync_for_device(&mut self, virt: *const u8, len: usize) {
        let gpa = self.gpa_of(virt as usize, len);
        let data = unsafe { std::slice::from_raw_parts(virt, len) };
        self.q.borrow_mut().write_mem(gpa, data);
    }
    fn sync_for_cpu(&mut self, virt: *mut u8, len: usize) {
        let gpa = self.gpa_of(virt as usize, len);
        let out = unsafe { std::slice::from_raw_parts_mut(virt, len) };
        self.q.borrow_mut().read_mem(gpa, out);
    }
    fn relax(&mut self) {
        self.polls += 1;
        self.q.borrow_mut().clock_step(10_000);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fat32::{self, Fat32, OpenFlags, Opened};
    use crate::nvme::Controller;
    use crate::pci;

    const NOW: u64 = 1_765_400_000 * 1_000_000_000;

    fn pattern(seed: u32, len: usize) -> Vec<u8> {
        (0..len as u32).map(|i| (i.wrapping_mul(2_654_435_761).wrapping_add(seed) >> 13) as u8).collect()
    }

    fn boot(qemu: &Path, img: &Path) -> (Rc<RefCell<Qtest>>, Controller<QtestHal>) {
        let q = Rc::new(RefCell::new(Qtest::spawn(qemu, img)));
        let mut cfg = QtestCfg(q.clone());
        let f = pci::find_nvme(&mut cfg, 4).expect("QEMU NVMe function on the PCI bus");
        assert_eq!((f.vendor_id, f.device_id), (0x1b36, 0x0010));
        let (bar, size) = pci::enable_bar0(&mut cfg, f.bdf, pci::DEFAULT_BAR0_GPA).expect("BAR0");
        assert_eq!(bar, pci::DEFAULT_BAR0_GPA);
        assert!(size >= 0x2000, "BAR0 size {size:#x}");
        let ctrl = Controller::init(QtestHal::new(q.clone(), bar)).expect("NVMe bring-up against QEMU");
        (q, ctrl)
    }

    /// The Ring-0 driver + FAT32 against QEMU's `-device nvme` reference
    /// controller; the image is then verified by `fsck.fat` and `mtype`.
    #[test]
    fn qemu_reference_nvme_raw_blocks_and_fat32_interop() {
        let Some(qemu) = find_tool("qemu-system-x86_64") else {
            std::eprintln!("SKIP: qemu-system-x86_64 not installed");
            return;
        };
        let dir = std::env::temp_dir().join(format!("offs-nvme-qemu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let img = dir.join("nvme.img");
        std::fs::File::create(&img).unwrap().set_len(64 << 20).unwrap();

        let records = b"[{\"id\":1,\"name\":\"alpha\"},{\"id\":2,\"name\":\"beta\"}]\n";
        let long_name = "Quarterly Report (final) - v2.json";
        let raw_a = pattern(1, 4096);
        let raw_b = pattern(2, 40 * 1024);
        {
            let (_q, mut ctrl) = boot(&qemu, &img);
            let model = String::from_utf8_lossy(&ctrl.info.model).trim().to_string();
            let serial = String::from_utf8_lossy(&ctrl.info.serial).trim().to_string();
            std::eprintln!(
                "QEMU NVMe: model={model:?} serial={serial:?} vs={:#x} nsze={} lba={}B mdts={}KiB vwc={}",
                ctrl.info.version, ctrl.info.nsze, ctrl.block_size(), ctrl.info.max_transfer >> 10,
                ctrl.info.volatile_write_cache
            );
            assert_eq!(serial, "OFFSNVME");
            assert_eq!(ctrl.capacity_bytes(), 64 << 20);

            // Raw LBAs in the tail outside the FAT32 volume (56 MiB ..).
            let lba_a = (56 << 20) / 512;
            let lba_b = (60 << 20) / 512;
            ctrl.write_blocks(lba_a, &raw_a).unwrap();
            ctrl.write_blocks(lba_b, &raw_b).unwrap();
            ctrl.flush().unwrap();
            let mut back = std::vec![0u8; raw_b.len()];
            ctrl.read_blocks(lba_b, &mut back).unwrap();
            assert_eq!(back, raw_b);
            assert_eq!(ctrl.read_blocks(ctrl.info.nsze, &mut back[..512]), Err(crate::NvmeError::Range));

            fat32::format(&mut ctrl, 0, 48 << 20, 0x0ff5_c0de).unwrap();
            let mut fs = Fat32::mount(ctrl, 0).map_err(|(_, e)| e).unwrap();
            fs.mkdir_all("db/logs", NOW).unwrap();
            let rw = OpenFlags { read: true, write: true, create: true, ..Default::default() };
            for (path, data) in [
                (String::from("db/records.json"), records.to_vec()),
                (format!("db/{long_name}"), pattern(3, 70_000)),
                (String::from("db/logs/app.log"), b"boot\nready\n".to_vec()),
            ] {
                let Opened::File(h) = fs.open(&path, rw, NOW).unwrap() else { panic!() };
                fs.write_at(h, Some(0), &data, NOW).unwrap();
                fs.close(h).unwrap();
            }
            fs.sync().unwrap();
            let (mut ctrl, r) = fs.unmount();
            r.unwrap();
            let polls = ctrl.hal_mut().polls;
            std::eprintln!(
                "QEMU NVMe stats: commands={} bounce={} KiB zero-copy={} KiB flushes={} polls={polls}",
                ctrl.stats.commands, ctrl.stats.bounce_bytes >> 10, ctrl.stats.zero_copy_bytes >> 10,
                ctrl.stats.flushes
            );
        }

        // Second QEMU boot over the same image: data persisted through the controller.
        {
            let (_q, ctrl) = boot(&qemu, &img);
            let mut fs = Fat32::mount(ctrl, 0).map_err(|(_, e)| e).unwrap();
            let mut names: Vec<String> = fs.read_dir("db").unwrap().into_iter().map(|e| e.name).collect();
            names.sort();
            assert_eq!(names, [String::from(long_name), "logs".into(), "records.json".into()]);
            let Opened::File(h) = fs.open("DB/RECORDS.JSON", OpenFlags { read: true, ..Default::default() }, NOW).unwrap() else {
                panic!()
            };
            let mut b = std::vec![0u8; records.len()];
            assert_eq!(fs.read_at(h, 0, &mut b).unwrap(), records.len());
            assert_eq!(&b, records);
            fs.close(h).unwrap();
            let dev = fs.device();
            let mut back = std::vec![0u8; 4096];
            dev.read_blocks((56 << 20) / 512, &mut back).unwrap();
            assert_eq!(back, raw_a);
        }

        // Independent implementations agree on the on-disk format.
        let disk = std::fs::read(&img).unwrap();
        assert_eq!(&disk[(56 << 20)..(56 << 20) + 4096], &raw_a[..]);
        assert_eq!(&disk[(60 << 20)..(60 << 20) + raw_b.len()], &raw_b[..]);
        if let Some(fsck) = find_tool("fsck.fat") {
            let out = Command::new(fsck).arg("-n").arg(&img).output().unwrap();
            assert!(
                out.status.success(),
                "fsck.fat rejected the image:\n{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        if let Some(mtype) = find_tool("mtype") {
            let out = Command::new(&mtype)
                .env("MTOOLS_SKIP_CHECK", "1")
                .arg("-i")
                .arg(&img)
                .arg("::/db/records.json")
                .output()
                .unwrap();
            assert!(out.status.success(), "mtype: {}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(out.stdout, records);
            let out = Command::new(&mtype)
                .env("MTOOLS_SKIP_CHECK", "1")
                .arg("-i")
                .arg(&img)
                .arg(format!("::/db/{long_name}"))
                .output()
                .unwrap();
            assert_eq!(out.stdout, pattern(3, 70_000));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Volumes formatted by `mkfs.fat` mount and round-trip through our driver.
    #[test]
    fn mkfs_fat_image_mounts_and_fsck_accepts_our_writes() {
        let (Some(mkfs), Some(fsck)) = (find_tool("mkfs.fat"), find_tool("fsck.fat")) else {
            std::eprintln!("SKIP: dosfstools not installed");
            return;
        };
        let img = std::env::temp_dir().join(format!("offs-nvme-mkfs-{}.img", std::process::id()));
        std::fs::File::create(&img).unwrap().set_len(40 << 20).unwrap();
        let out = Command::new(mkfs).args(["-F", "32", "-s", "1"]).arg(&img).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let mut disk = crate::MemDisk::new(40 << 20, 512);
        disk.data = std::fs::read(&img).unwrap();
        assert_eq!(fat32::probe(&mut disk).unwrap(), Some(0));
        let mut fs = Fat32::mount(disk, 0).map_err(|(_, e)| e).unwrap();
        fs.mkdir_all("a/Long Directory Name", NOW).unwrap();
        for i in 0..40 {
            let path = format!("a/Long Directory Name/entry {i:03} with a long name.txt");
            let Opened::File(h) = fs.open(&path, OpenFlags { write: true, create: true, ..Default::default() }, NOW).unwrap() else {
                panic!()
            };
            fs.write_at(h, None, &pattern(i, 1000 + 97 * i as usize), NOW).unwrap();
            fs.close(h).unwrap();
        }
        fs.unlink("a/Long Directory Name/entry 007 with a long name.txt").unwrap();
        fs.rename("a/Long Directory Name/entry 008 with a long name.txt", "a/moved.TXT", NOW).unwrap();
        let (disk, r) = fs.unmount();
        r.unwrap();
        std::fs::write(&img, &disk.data).unwrap();
        let out = Command::new(fsck).arg("-n").arg(&img).output().unwrap();
        assert!(
            out.status.success(),
            "fsck.fat: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if let Some(mdir) = find_tool("mdir") {
            let out = Command::new(mdir)
                .env("MTOOLS_SKIP_CHECK", "1")
                .args(["-b", "-i"])
                .arg(&img)
                .arg("::/a/Long Directory Name")
                .output()
                .unwrap();
            let listing = String::from_utf8_lossy(&out.stdout);
            assert!(listing.contains("entry 039 with a long name.txt"), "{listing}");
            assert!(!listing.contains("entry 007"), "{listing}");
        }
        let _ = std::fs::remove_file(&img);
    }
}
