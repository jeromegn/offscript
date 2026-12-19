# Shipping the Offscript CLI

The [Release workflow](../.github/workflows/release.yml) packages the user-space
CLI. Its two-stage build embeds matching script, Node compatibility and HTTP
runtimes. Applications, the VM guest and the optional Ring module have separate
deployment requirements.

## Rehearse a release

1. Choose the commit to test. Check that its pinned Git dependencies resolve
   from a clean checkout without a developer's credentials. Run the regular CI
   checks on that commit.
2. Check that the workflow is present on the default branch, as required for
   [manual runs](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/manually-run-a-workflow).
   From Actions, select **Release** and **Run workflow** on the candidate ref.
   Manual runs only create development artifacts, even on a tag. Each artifact
   contains `install.sh`, a target archive and the adjacent `.sha256` file.
3. Download the artifact for each target. Extract the Actions zip and keep the
   three files together. On the corresponding machine, run the archive test
   from the checkout with the full candidate Git SHA in `OFFSCRIPT_BUILD_REVISION`.

```sh
export OFFSCRIPT_BUILD_REVISION="$(git rev-parse HEAD)"
OFFSCRIPT_MAX_GLIBC=2.35 ./scripts/test-release.sh ./dist/offscript-dev-*-x86_64-unknown-linux-gnu.tar.gz
```

Use the matching target in the filename and supply exactly one archive.
The test installs under a temporary home, rejects a corrupt update, reapplies
the archive offline and verifies the revision. It exercises inline JavaScript,
file shorthand, type checking, weak references, eval, Node arguments, standalone
executables and HTTP module state across live promotion. It also checks for a
freshly extracted runtime index so a plain executable that silently compiles
the runtime on first use cannot pass.

## Targets and compatibility

| Target | Build and verification |
| --- | --- |
| `x86_64-unknown-linux-gnu` | Native Ubuntu 24.04 runner, Ubuntu 22.04 build environment, x86-64-v2 embedded code |
| `aarch64-unknown-linux-gnu` | Native Ubuntu 24.04 Arm runner, Ubuntu 22.04 build environment, baseline AArch64 embedded code |
| `aarch64-apple-darwin` | Native Apple Silicon on macOS 15 with `MACOSX_DEPLOYMENT_TARGET=11.0` |

Both Linux builds compile and run a first example in a pinned multi-architecture
Ubuntu image with [glibc 2.35](https://packages.ubuntu.com/jammy/libc6). The
installed archive runs again on the host. CI checks its ELF symbol versions,
packed relocations and library search paths. Disabling packed relocations
alone leaves other glibc requirements unchanged. A local build on a newer
distribution can require newer libraries. The Linux target assumes glibc.
This workflow does not cover musl.

When updating the image digest, check both `linux/amd64` and `linux/arm64`
in the manifest list. Keep the [runner labels](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
current independently of the Linux build image. The macOS deployment target
is a build setting. Tests run on macOS 15. The workflow does not perform
Developer ID signing or notarization.

## Publish

A pushed tag matching `v` plus the root `Cargo.toml` version triggers the
release build. A prerelease such as `v0.1.0-rc.1` requires the matching
`0.1.0-rc.1` package version. Prereleases use their own versioned assets.

Publication waits for all three targets. The publishing job rechecks
the downloaded archive hashes and verifies that their installers are
identical. A complete release has one `install.sh`, three archives named
`offscript-TAG-TARGET.tar.gz` and three corresponding checksum files.

After the first stable release, test the public download in a clean environment
without repository credentials. Confirm that the installed version matches the
tag and the revision matches its commit.

```sh
curl -fsSL https://github.com/jeromegn/offscript/releases/latest/download/install.sh -o install.sh
sh install.sh
export PATH="$HOME/.local/bin:$PATH"
offscript --version
offscript -e 'console.log(42)'
offscript upgrade
```

Only then switch `data-channel="preview"` to `data-channel="stable"` in
[the landing page](../site/index.html) and verify its copyable command.
