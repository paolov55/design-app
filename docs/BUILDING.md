# Building Kinwell Design

You need [Rust](https://rustup.rs) 1.97 or newer. There are no libraries to
install on Windows or macOS.

```sh
cargo run -p tandem-app          # run while developing
cargo test --workspace
```

Installers can only be built on the system they are for. GitHub Actions does
both (see the end), so you do not need a Mac and a PC.

## Windows installer

Also needed:

- Visual Studio Build Tools with "Desktop development with C++"
- [NSIS 3](https://nsis.sourceforge.io): `winget install NSIS.NSIS`
- PowerShell 7: `winget install Microsoft.PowerShell`
- Python 3: `winget install Python.Python.3.13`

```powershell
pwsh packaging/windows/package.ps1
```

`dist/` then holds `KinwellDesign-<version>-windows-x64-setup.exe` and a portable zip.
The installer is per user (no administrator rights), adds a Start menu entry and
opens `.kinwell` files (and older `.tandem` ones) with Kinwell Design.
An install under the old name, Tandem, is removed by the new one.

## macOS app and disk image

Also needed: Apple's command line tools (`xcode-select --install`), which bring
Python 3.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
bash packaging/macos/package.sh
```

`dist/` then holds `Kinwell Design.app` and
`KinwellDesign-<version>-macos-universal.dmg`, for Apple silicon and Intel Macs, macOS
11 or newer.

To check that double-clicked files reach the app:
`bash packaging/macos/test-file-open.sh`.

## Licences in the installers

Both ship a `licenses` folder: the files listed in `packaging/licenses.txt`, and
`Third-party-licenses.txt` with the notices of every library built into the app,
which `packaging/third-party.py` writes from `Cargo.lock` while packaging. It
stops the build if a library brings a licence nobody has looked at yet.

## Opening an unsigned build

Until the signing in [SIGNING.md](SIGNING.md) is set up:

- **Windows:** SmartScreen shows "Windows protected your PC". Choose
  *More info*, then *Run anyway*.
- **macOS:** try to open Kinwell Design once, then go to *System Settings → Privacy &
  Security* and choose *Open Anyway*.

## GitHub Actions

| Workflow | Runs on | Does |
|---|---|---|
| `ci.yml` | pull requests, `main`, manual | format, lint and test on Linux; test on Windows and macOS |
| `platforms.yml` | pull requests that touch packaging, once a day if `main` changed, tags `v*`, manual | builds and tries both installers |
| `release.yml` | a tag `v*`, manual | builds both installers into a draft release (by hand: builds only) |

To get fresh installers, or to try a branch's: *Actions → Installers → Run
workflow*. They are kept for 7 days.

To release: set `version` in `Cargo.toml`, commit, then
`git tag v0.1.0 && git push origin v0.1.0`. Check the draft on the repository's
Releases page and publish it there.

Standard runners are free while the repository is public. If it becomes private
again they use a limited allowance, and a Mac minute costs about ten times a
Linux one.

Because it is public, pull requests from strangers run `ci.yml` and
`platforms.yml` with their code, without secrets and with a read-only token.
Keep *Settings → Actions → General → Require approval for first-time
contributors* switched on.

## Not built

Windows on Arm (the x64 build runs there under emulation), Linux, automatic
updates, and the Mac App Store and Microsoft Store packages.
