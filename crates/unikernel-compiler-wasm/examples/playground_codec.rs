//! One private instance per playground run that uses compression. The worker
//! calls synchronously and copies each output before reusing the buffers.
extern crate alloc;
use std::cell::RefCell;

// Reuse the guest streaming implementation with a portable CRC on wasm32.
mod hw_crypto {
    pub fn crc32(previous: u32, bytes: &[u8]) -> u32 {
        let mut crc = crc32fast::Hasher::new_with_initial(previous);
        crc.update(bytes);
        crc.finalize()
    }
}
#[allow(dead_code)]
#[path = "../../unikernel-crypto/src/deflate.rs"]
mod deflate;
use deflate::{CHUNK, GuestCodec, MAX_GUEST_CODECS};

#[repr(C)]
struct Buffers {
    read: u32,
    written: u32,
    input: [u8; CHUNK],
    output: [u8; CHUNK],
}

thread_local! {
    static BUFFERS: RefCell<Buffers> = const { RefCell::new(Buffers {
        read: 0, written: 0, input: [0; CHUNK], output: [0; CHUNK],
    }) };
    static CODECS: RefCell<[Option<GuestCodec>; MAX_GUEST_CODECS]> =
        const { RefCell::new([const { None }; MAX_GUEST_CODECS]) };
}

#[unsafe(no_mangle)]
pub extern "C" fn buffers() -> *mut u8 {
    BUFFERS.with(RefCell::as_ptr).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn create(format: u8, mode: u8) -> i32 {
    CODECS.with_borrow_mut(|slots| {
        let Some(index) = slots.iter().position(Option::is_none) else {
            return -1;
        };
        slots[index] = Some(GuestCodec::new(format, mode == 1));
        index as i32
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn release_codec(index: usize) {
    CODECS.with_borrow_mut(|slots| slots[index] = None);
}

#[unsafe(no_mangle)]
pub extern "C" fn step(index: usize, length: usize, finish: bool) -> i32 {
    CODECS.with_borrow_mut(|slots| {
        BUFFERS.with_borrow_mut(|buf| {
            let codec = slots[index].as_mut().unwrap();
            let (status, read, written, _) =
                codec.step(&buf.input[..length], &mut buf.output, finish);
            buf.read = read as u32;
            buf.written = written as u32;
            status
        })
    })
}
