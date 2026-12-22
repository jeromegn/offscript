# Shipping the Offscript CLI

The [Release workflow](../.github/workflows/release.yml) packages the user-space
CLI. Its two-stage build embeds matching script, Node compatibility and HTTP
runtimes. Applications, the VM guest and the optional Ring module have separate
deployment requirements.

## Build prerequisites

Use the pinned Rust 1.100.0 toolchain on the architecture you plan to ship.
The build runs its bootstrap executable locally. Both stages target the
same platform so the embedded code matches the final CLI.

On x86-64 or ARM64 Ubuntu, install the [musl tools](https://packages.ubuntu.com/noble/musl-tools)
and the corresponding Rust standard library, then run the release script.

```sh
sudo apt-get update
sudo apt-get install build-essential cmake git linux-libc-dev musl-tools pkg-config python3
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
All builds place the two-stage executable at `target/release/offscript`.

## Test on local hardware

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
./scripts/test-release.sh "target/dist/offscript-v0.1.0-$(uname -m)-unknown-linux-musl.tar.gz"
```

## Rehearse a release in GitHub Actions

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
./scripts/test-release.sh ./dist/offscript-dev-*-x86_64-unknown-linux-musl.tar.gz
```

Use the matching target in the filename and supply exactly one archive.
On Linux hosts with Docker, set `OFFSCRIPT_TEST_CONTAINERS=1` to include
the same container checks as the release workflow.
The test installs under a temporary home, rejects a corrupt update, reapplies
the archive offline and verifies the revision. It checks the platform cache
directory and an explicit `XDG_CACHE_HOME`. It exercises inline JavaScript,
file shorthand, type checking, weak references, eval, Node arguments, standalone
executables and HTTP module state across live promotion. It also checks for a
freshly extracted runtime index so a plain executable that silently compiles
the runtime on first use cannot pass.

## Targets and compatibility

| Target | Build and verification |
| --- | --- |
| `x86_64-unknown-linux-musl` | Native Ubuntu 24.04 runner, static musl, x86-64-v2 embedded code |
| `aarch64-unknown-linux-musl` | Native Ubuntu 24.04 Arm runner, static musl, baseline AArch64 embedded code |
| `aarch64-apple-darwin` | Native Apple Silicon on macOS 15 with `MACOSX_DEPLOYMENT_TARGET=11.0` |

Linux CI checks the target triple and inspects the installed CLI and
standalone applications with `readelf`. A static PIE can have a dynamic
section. The checks reject ELF interpreters, shared library dependencies,
runtime search paths and packed relocations.

The [Linux container tests](../scripts/test-release-linux.sh) install the same
archive on Alpine and Ubuntu, exercise offline upgrades and run scripts,
standalone executables and loopback HTTP requests as an unprivileged user.
When updating either image digest, check both `linux/amd64` and `linux/arm64`
in its manifest list. The [Linux HTTPS policy](security.md#outbound-https-on-linux)
covers minimal containers without a system trust store.

Keep the [runner labels](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
current. The macOS deployment target is a build setting. Tests run on macOS
15. The workflow does not perform Developer ID signing or notarization.

## Publish

When making the repository public, [enable private vulnerability reporting](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/configure-vulnerability-reporting/configure-for-a-repository)
and verify the link in [SECURITY.md](../SECURITY.md) from a non-maintainer
account.

A pushed tag matching `v` plus the root `Cargo.toml` version triggers the
release build. A prerelease such as `v0.1.0-rc.1` requires the matching
`0.1.0-rc.1` package version. Prereleases use their own versioned assets.

Publication waits for all three targets. The publishing job rechecks
the downloaded archive hashes and verifies that their installers are
identical. A complete release has one `install.sh`, three archives named
`offscript-TAG-TARGET.tar.gz` and three corresponding checksum files.

The [Rust SDK](https://offscript.run/docs/rust/) ships through Git. The
release notes include a Cargo dependency pinned to the full commit SHA
used for the binaries. The workflow publishes no crates to crates.io.

## Website and installer

The [Pages workflow](../.github/workflows/pages.yml) checks the generated
docs and deploys [site/](../site/) as the document root when site files,
guide sources or the generator change on `main`. Keep **Settings → Pages →
Source** set to **GitHub Actions**. To redeploy the current site, run
**Pages** manually on `main`. This works independently of CLI releases.

For the custom domain `https://offscript.run/`, configure the domain in
Pages settings and point DNS to GitHub Pages. On any other static host,
serve `site/` as the document root.
Resolve directory URLs such as [`/playground/`](../site/playground/index.html),
[`/docs/`](../site/docs/index.html) and
[`/docs/install/`](../site/docs/install/index.html) to their own `index.html`
files. Serve [install.sh](../site/install.sh) as a static file. The release workflow and
the CLI use the same file through the `scripts/install.sh` symlink. The
installer downloads versioned archives and checksums from GitHub Releases.

The site includes all generated HTML, so hosting needs no build step.
Edit [guide fragments](guides/) and the [shared page template](guides/page.tmpl).
For a new page, add its slug and title to `SECTIONS` in
[`scripts/build-docs.py`](../scripts/build-docs.py). Start with a paragraph,
use `h2` headings for the page outline, and label examples with
`<pre data-label="app.ts"><code>…</code></pre>`. Link to other guides
using relative URLs such as `../serve/`.

Use `data-run` on a standalone script's `pre`. For projects set its value
to `script`, `node` or `http`. List supporting block labels in `data-files`
separated by spaces. Each helper runs with its entry. Edit submits the
displayed files and settings together. Bookmarks preserve that snapshot.
Use `data-config` for JSON arguments, environment variables or dependency
pins. To serve an in-memory upstream, include its file in `data-files` and
set `data-config='{"upstream":"upstream.ts"}'` as in the [fetch guide](guides/fetch.html).
Set `data-path` for HTTP and `data-body` for
a JSON POST. See the [files](guides/files.html), [Hono](guides/hono.html)
and [JSON API](guides/json-api.html) guides. Include each expected result
in [the browser checks](../scripts/test-playground.cjs).
The dedicated playground uses [project controls](guides/project.tmpl)
and the shared editor from [the homepage](../site/index.html).

Regenerate the pages and local search index with Python 3.11 or later.
The generated pages include content hashes for the guide and playground
scripts and styles. Regenerate after changing those assets too.
Commit the sources and generated files together. The second command checks
for broken local links and stale output without writing files.

```sh
python3 scripts/build-docs.py
python3 scripts/build-docs.py --check
```

The [browser test](playground.md#rebuild-and-verify) also exercises search,
guide navigation, the installer link and the playground over an intercepted
static origin.

For a stable release, test the public download in a clean environment without
repository credentials. Confirm that the installed version matches the tag
and the revision matches its commit.

```sh
curl -fsSL https://offscript.run/install.sh -o install.sh
sh install.sh
export PATH="$HOME/.local/bin:$PATH"
offscript --version
offscript -e 'console.log(42)'
offscript upgrade
```

Verify the copyable installer command on [the landing page](../site/index.html)
against the published assets, including the archive checksum for each target.
