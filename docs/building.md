# Building Basalt Desktop

The Cargo workspace builds the GPUI desktop (`desktop/`), its local Agent (`agent/`) and the
Manager that runs on a GPU machine (`manager/`). The services share `common/`. The `xtask/`
crate stages binaries, runs the integration fixture and packages the desktop. The stand-in
engine in `tools/fake-engine/` runs only during tests.

## Prerequisites

- The latest Rust stable through rustup (`cargo`, `rustfmt`, `clippy`): GPUI supports no older one, so run `rustup update stable` first.
- `cargo xtask stage` (so also `build`, `run` and `dist`) builds every Manager the bundle needs from the current tree
  and fails early, naming the install commands, if a tool is missing. The static Linux x64 Manager is built on every
  host. On Linux x64, install the target (`rustup target add x86_64-unknown-linux-musl`); the C dependencies compile
  with `musl-gcc` (`musl-tools`, needs root) or else plain `gcc`, which `xtask` picks (override with
  `CC_x86_64_unknown_linux_musl`). On every other host it is cross built with zig:
  `cargo install cargo-zigbuild`, zig (`brew install zig cmake` on a Mac, `pip install ziglang` elsewhere) and the target.
- On a Mac, one-time setup for all three Managers:
  `brew install zig cmake && cargo install cargo-zigbuild && rustup target add x86_64-unknown-linux-musl aarch64-apple-darwin x86_64-apple-darwin`
- Windows requires Visual Studio Build Tools with MSVC, the Windows SDK, CMake and NASM.
  On x64, setting `AWS_LC_SYS_PREBUILT_NASM=1` uses the pinned dependency's prebuilt objects if NASM is absent.
- macOS requires Xcode command line tools. GPUI's build script runs `cargo metadata`, which needs the network once and can
  wait for another Cargo's package lock: if a build stands still at `gpui_platform_apple`, stop it and run it again.
  Interactive HTML previews use the system WebKit
  on macOS. Other platforms show HTML source. Benchmark cards render and export natively
  on all three platforms using the bundled fonts and artwork.
- Linux requires the GPUI development libraries listed in CI. Fontconfig is loaded when the app runs, not linked
  (`RUST_FONTCONFIG_DLOPEN` in `.cargo/config.toml`). Packaging also needs the static keyboard libraries:
  `scripts/xkb-static.sh DIR` (meson >= 1.4, ninja and bison) builds pinned libxkbcommon and libxcb-xkb archives, and
  `BASALT_XKB_STATIC=DIR` links them in place of the shared libraries, which a stock desktop install lacks.

## Agent and Manager

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --exclude basalt-desktop --all-targets -- -D warnings
cargo test --locked --workspace --exclude basalt-desktop
cargo build --release -p basalt-agent -p basalt-manager                                      # host build
cargo build --release -p basalt-agent -p basalt-manager --target x86_64-unknown-linux-musl   # static Linux build
cargo build --release -p basalt-agent -p basalt-manager --target x86_64-pc-windows-msvc      # on Windows
cargo build --release -p basalt-agent -p basalt-manager --target aarch64-apple-darwin       # on a Mac (and x86_64-apple-darwin)
```

The binaries are `basalt-agent` and `basalt-manager` (`.exe` on Windows). The release profile optimises for size and
strips symbols.

## Data folders

Each keeps its state in one folder, by the OS's pattern; `--data-dir` picks another.

| | Linux | macOS | Windows |
|---|---|---|---|
| Agent | `$XDG_DATA_HOME/basalt-agent`, else `~/.local/share/basalt-agent` | `~/Library/Application Support/Basalt/Agent` | `%LOCALAPPDATA%\Basalt\Agent` |
| Manager | `$XDG_DATA_HOME/basalt-manager`, else `~/.local/share/basalt-manager` | `~/Library/Application Support/Basalt/Manager` | `%LOCALAPPDATA%\Basalt\Manager` |

The Manager notes each pack it downloads in `downloads.json` in its folder, so removing Basalt deletes only those from a
models folder the user picked. Desktop's own data is `Basalt Desktop` in the OS's data folder (`BASALT_NATIVE_PROFILE`
picks another); its Agent runs with that folder's `agent` and `chats`, not the Agent folder above.

## Desktop

The desktop embeds the helpers staged under `desktop/bundle/`. `cargo xtask stage` fills it from the current tree.
For a CI build, extract the three `bin-*` artifacts (built from one revision) together into `desktop/bundle/`,
preserving their platform folders, then run `cargo xtask manifest` and `cargo xtask dist --all`, which skips staging.
Git ignores the staged binaries.

| Folder | Manager | Agent |
|---|---|---|
| linux-x64 | basalt-manager | basalt-agent |
| windows-x64 | basalt-manager.exe | basalt-agent.exe |
| macos-arm64 | basalt-manager | basalt-agent |
| macos-x64 | basalt-manager | basalt-agent |

Local builds require the Linux x64 and both Mac Managers. The Windows x64 Manager is required on
Windows and included whenever staged on other hosts. The build embeds only the host Agent.
The native build rejects mismatched digests and binary formats.

```sh
cargo xtask run
```

Run commands from the workspace root. `cargo xtask stage` rebuilds the host Agent, the static Linux x64 Manager
(on every host) and, on a Mac, both Mac Managers, then rewrites the manifest from the files. A Manager that
needs another platform (the Mac Managers on Linux, the Windows one elsewhere) is kept as staged. `cargo xtask build`
stages and builds the debug desktop. `cargo xtask run` also launches it.
With `BASALT_FRAME_TIMES` set, a debug desktop prints once a second how many frames it drew, the UI thread's work per
frame and the time between frames; `CARGO_PROFILE_DEV_OPT_LEVEL=2` builds one fast enough for the times to mean something.
The executable is in `target/debug/` with a `Basalt.app` bundle on macOS.
An Intel Mac builds the arm64 app with `BASALT_APP_TARGET=aarch64-apple-darwin` (CI does); `dist` checks that the app is arm64
but cannot launch it. CI only builds and runs the normal tests. `scripts/test-manager-update.sh`, `test-linux-update.sh`
and `test-macos-update.sh` and `cargo xtask verify --launch` are run by hand before a release, the Mac ones on Apple silicon.

Staging records which sources each Manager was built from (`desktop/bundle/sources.json`). `build`, `run` and `dist`
refuse a Manager this host builds when the sources changed since, and report the other platforms' stale ones as
warnings. The SSH install uploads the staged Linux Manager, so this keeps it as new as the app.

The desktop uses the OS data directory under `Basalt Desktop`. It extracts the selected
helper into a private checksum-specific cache. Pairing uses Keychain on macOS, Credential
Manager on Windows and the Secret Service (GNOME Keyring, KWallet) over D-Bus on Linux, which shows its own prompt
when the keyring is locked. A Linux session without a Secret Service keeps the tokens in `device-tokens.json`
(mode 0600) in the data folder instead. The pairing file is `paired-machines.json`.

On Linux the desktop adds itself to the app menu at startup: `com.basaltllm.desktop.desktop` in
`$XDG_DATA_HOME/applications` (else `~/.local/share/applications`) and its icon in `icons/hicolor/<size>/apps/` there.
It rewrites the entry only when the binary moved (`Exec` differs) or the entry came from another version
(`X-Basalt-Version`), so edits to other keys stay; Remove Basalt deletes both. Runs with `BASALT_NATIVE_PROFILE` set
leave the menu alone.

## Checks

```sh
scripts/check.sh
```

This checks formatting, stages the host helpers, runs Clippy and tests the workspace.
`cargo xtask integration` runs just the model-free session with a temporary loopback
Manager, the embedded Agent and a stand-in engine. The installer test uses local SSH and SCP
stand-ins.

The session and the Desktop tests reach nothing outside this computer: GitHub limits requests per network, and a
Manager asks it for the engine versions as it starts. The session prints what it kept from the internet.

## Distribution

```sh
cargo xtask dist
cargo xtask verify --launch  # macOS only
```

The desktop profile in `target/desktop/` keeps the GPUI release settings separate from the
size-optimized helper binaries. Packaging writes a DMG, Windows executable or Linux tarball
to `target/dist/` and verifies the embedded binaries. On Linux it also checks that the desktop needs no shared
library beyond glibc, libgcc and libxcb, so packaging without `BASALT_XKB_STATIC` fails. `cargo xtask verify` repeats
the checks.
On macOS, `--launch` tests a temporary app copy with an isolated profile and system tools only.

For a self-updating installation, run the following after `cargo xtask dist` on a native release target.
This requires the .NET 10 SDK, Bash and Python 3 on the build machine. End users do not need the SDK.

```sh
dotnet tool install --global vpk --version 1.3.39-g8d2844f
scripts/package-updates.sh
```

Every package carries `LICENSE` and `THIRD_PARTY_LICENSES`. Regenerate the latter after a dependency change with
`cargo install cargo-about --locked --features cli`, then
`cargo about generate --locked -c tools/licenses/about.toml --all-features --workspace tools/licenses/about.hbs -o THIRD_PARTY_LICENSES`.
A license outside the accepted list in `about.toml` fails the run and needs a decision.

The Mac bundle is ad-hoc signed. Read the [release checklist](updates.md#maintainer-checklist)
before distributing a build.

## GitHub Actions

When enabling automated builds, enable **ci**, **lint** and **release** in the repository's
Actions tab. Use **ci → Run workflow** on `main` to verify the builds without creating a tag.
A release runs **ci** too; the Mac job takes most of the time, so plan about an hour and a half. Pull requests and
pushes to `main` only get **lint** (formatting and clippy without the desktop, on Linux): run `scripts/check.sh` before
opening a pull request.

The helper jobs upload `bin-ubuntu-latest`, `bin-windows-latest` and `bin-macos-15-intel`.
The Mac artifact contains both Apple Silicon and Intel helpers. Each desktop job runs
`cargo xtask dist --all` with the staged binaries, preserving the static Linux build.
It verifies all four Managers and the host Agent inside the executable, then compares
that executable with the one in the package.

| Desktop | CI artifact | Release file |
|---|---|---|
| Linux x64 | `app-ubuntu-24.04` | `Basalt-linux-x64.AppImage` |
| Windows x64 | `app-windows-latest` | `Basalt-windows-x64-Setup.exe` |
| macOS Apple Silicon | `app-macos-latest` | `Basalt-macos-arm64.dmg` |

Each artifact includes the installer and the matching full Velopack package in `target/release-assets/`.
CI applies a package to an older installation on Linux and macOS. The Linux helper job also tests Manager
replacement, a failed start and rollback with a temporary home and no GPU. The release workflow creates
a signed manifest and prepares a draft. See [Updates](updates.md) for signing, promotion and recovery.

## The disk image

`scripts/make-dmg.sh APP OUT.dmg` makes the Mac download: the app, a link to Applications and the arrow picture
(`desktop/assets/dmg/background.png` and `background@2x.png`, drawn by `tools/dmg/render.py`). It uses dmgbuild, installed
into a temporary virtual environment from hashes pinned in `scripts/dmg-requirements.txt`, so there is no Finder or
AppleScript step and it runs on a CI runner without a screen. `cargo xtask dist` and `scripts/package-updates.sh` both call it.
