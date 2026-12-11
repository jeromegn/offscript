//! `zstd` stand-in for the `wasm32-wasip1` self-hosted compiler (see Cargo.toml).

use std::io;

fn unsupported<T>() -> io::Result<T> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "zstd is unavailable in the self-hosted compiler"))
}

pub mod stream {
    use std::io;

    pub fn copy_decode<R: io::Read, W: io::Write>(_source: R, _destination: W) -> io::Result<()> {
        super::unsupported()
    }

    pub fn copy_encode<R: io::Read, W: io::Write>(_source: R, _destination: W, _level: i32) -> io::Result<()> {
        super::unsupported()
    }

    pub mod read {
        use std::io;
        use std::marker::PhantomData;

        pub struct Decoder<'a, R> {
            _reader: R,
            _marker: PhantomData<&'a ()>,
        }

        impl<R: io::Read> Decoder<'static, io::BufReader<R>> {
            pub fn new(_reader: R) -> io::Result<Self> {
                super::super::unsupported()
            }
        }

        impl<R> io::Read for Decoder<'_, R> {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                super::super::unsupported()
            }
        }
    }

    pub mod raw {
        use std::io;
        use std::marker::PhantomData;

        pub enum CParameter {
            WindowLog(u32),
        }

        pub enum DParameter {
            WindowLogMax(u32),
        }

        pub struct InBuffer<'a> {
            pub src: &'a [u8],
            pub pos: usize,
        }

        impl<'a> InBuffer<'a> {
            pub fn around(src: &'a [u8]) -> Self {
                Self { src, pos: 0 }
            }
            pub fn pos(&self) -> usize {
                self.pos
            }
        }

        pub struct OutBuffer<'a, C: ?Sized> {
            pub dst: &'a mut C,
            pos: usize,
        }

        impl<'a> OutBuffer<'a, [u8]> {
            pub fn around(dst: &'a mut [u8]) -> Self {
                Self { dst, pos: 0 }
            }
        }

        impl<C: ?Sized> OutBuffer<'_, C> {
            pub fn pos(&self) -> usize {
                self.pos
            }
        }

        pub trait Operation {
            fn run(&mut self, input: &mut InBuffer<'_>, output: &mut OutBuffer<'_, [u8]>) -> io::Result<usize>;
            fn flush(&mut self, _output: &mut OutBuffer<'_, [u8]>) -> io::Result<usize> {
                Ok(0)
            }
            fn finish(&mut self, _output: &mut OutBuffer<'_, [u8]>, _finished_frame: bool) -> io::Result<usize> {
                Ok(0)
            }
        }

        pub struct Encoder<'a>(PhantomData<&'a ()>);
        pub struct Decoder<'a>(PhantomData<&'a ()>);

        impl Encoder<'static> {
            pub fn new(_level: i32) -> io::Result<Self> {
                super::super::unsupported()
            }
        }

        impl Encoder<'_> {
            pub fn set_pledged_src_size(&mut self, _size: Option<u64>) -> io::Result<()> {
                super::super::unsupported()
            }
            pub fn set_parameter(&mut self, _parameter: CParameter) -> io::Result<()> {
                super::super::unsupported()
            }
        }

        impl Decoder<'static> {
            pub fn new() -> io::Result<Self> {
                super::super::unsupported()
            }
        }

        impl Decoder<'_> {
            pub fn set_parameter(&mut self, _parameter: DParameter) -> io::Result<()> {
                super::super::unsupported()
            }
        }

        impl Operation for Encoder<'_> {
            fn run(&mut self, _input: &mut InBuffer<'_>, _output: &mut OutBuffer<'_, [u8]>) -> io::Result<usize> {
                super::super::unsupported()
            }
        }

        impl Operation for Decoder<'_> {
            fn run(&mut self, _input: &mut InBuffer<'_>, _output: &mut OutBuffer<'_, [u8]>) -> io::Result<usize> {
                super::super::unsupported()
            }
        }
    }
}
