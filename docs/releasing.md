# Build and package the Offscript CLI

To use a prebuilt binary, follow the [install guide](https://offscript.run/docs/install/).
To build your own CLI with the script, Node.js and HTTP runtimes included,
run both build stages on the target platform.

## Build prerequisites

Use the pinned Rust 1.100.0 toolchain on the architecture you plan to ship.
The build runs its bootstrap executable locally. Both stages target the
same platform so the embedded code matches the final CLI.

On x86-64 or ARM64 Ubuntu, install the [musl tools](https://packages.ubuntu.com/noble/musl-tools)
and the corresponding Rust standard library, then run the release script.

```sh
sudo apt-get update
sudo apt-get install binutils build-essential cmake git linux-libc-dev musl-tools pkg-config python3
rustup target add --toolchain 1.100.0 "$(uname -m)-unknown-linux-musl"
./scripts/build-release.sh
./target/release/offscript --version
```

Rust provides the static musl runtime. The build uses `musl-gcc` for C
dependencies on GNU/Linux. To supply your own compiler and sysroot, set
`CC_x86_64_unknown_linux_musl` or `CC_aarch64_unknown_linux_musl`. Include
the kernel headers needed by AWS-LC, including `linux/random.h`. To build
for the local Rust host for development, run
`OFFSCRIPT_RELEASE_TARGET=host ./scripts/build-release.sh`.

On Apple Silicon, install the Xcode command line tools and use
`MACOSX_DEPLOYMENT_TARGET=11.0 ./scripts/build-release.sh`.
The release script builds `crates/runner` in separate Cargo invocations so the
CLI's compiler dependencies stay out of the runners. On Linux, `objcopy`
compresses debug information before the CLI records each runner's digest.
Keep `offscript-runner-script`, `offscript-runner-http`,
`offscript-runner-http-crypto` and `offscript-runner-node` beside
`target/release/offscript` when packaging. The CLI also works on its own, though
standalone builds can be larger without these files.

## Package and test the CLI

Build from a clean checkout in a private directory, such as a folder in your
home directory. The bootstrap rejects native artifacts below a world-writable
ancestor such as `/tmp`. Use the same commit on each machine.

On either Linux architecture, run the following after installing the tools above.

```sh
./scripts/build-release.sh && ./scripts/package-release.sh
```

On Apple silicon, use the same deployment target as CI.

```sh
MACOSX_DEPLOYMENT_TARGET=11.0 ./scripts/build-release.sh && ./scripts/package-release.sh
```

The [packaging script](../scripts/package-release.sh) checks the version,
revision and target, writes the installer, archive and checksum to
`target/dist/`, then tests the archive in a temporary home. It creates no tag
and uploads nothing. To retest a transferred Linux archive on matching hardware,
keep all three files together and run this from the repository root.

```sh
./scripts/test-release.sh "target/dist/offscript-v0.1.1-$(uname -m)-unknown-linux-musl.tar.gz"
```

## Install an archive offline

The package includes the CLI, all four runtime files, README, licenses and notice. Keep the matching
`install.sh` and `.sha256` file beside it. To install from this directory
without a network connection, pass the archive to the installer.

```sh
cd target/dist
sh ./install.sh --from ./offscript-*.tar.gz
```

The wildcard assumes a single archive. If you have several, use the exact
filename for your platform. Run `offscript --version` to check the installed
version, target and revision.

## Publish the website

Submit code and documentation together in a pull request. CI checks the
generated pages, links and playground. Merge the version bump before pushing
the matching release tag.

After a successful release, Pages checks that the latest stable release
has all three archives, checksums and installer. It checks out the commit
listed in the SDK instructions and pins links to that revision. The homepage
shows the installed version while individual benchmarks keep the versions
they measured.

A manual Pages run from main republishes the latest stable site. Changes to
the Pages workflow do the same. Ordinary pushes to main leave the live
site unchanged. Include site corrections in a patch release.
