# Building Tandem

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

```powershell
pwsh packaging/windows/package.ps1
```

`dist/` then holds `Tandem-<version>-windows-x64-setup.exe` and a portable zip.
The installer is per user (no administrator rights), adds a Start menu entry and
opens `.tandem` files with Tandem.

## macOS app and disk image

Also needed: Apple's command line tools (`xcode-select --install`).

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
bash packaging/macos/package.sh
```

`dist/` then holds `Tandem.app` and
`Tandem-<version>-macos-universal.dmg`, for Apple silicon and Intel Macs, macOS
11 or newer.

To check that double-clicked files reach the app:
`bash packaging/macos/test-file-open.sh`.

## Opening an unsigned build

Until the signing in [SIGNING.md](SIGNING.md) is set up:

- **Windows:** SmartScreen shows "Windows protected your PC". Choose
  *More info*, then *Run anyway*.
- **macOS:** try to open Tandem once, then go to *System Settings → Privacy &
  Security* and choose *Open Anyway*.

## GitHub Actions

| Workflow | Runs on | Does |
|---|---|---|
| `ci.yml` | pull requests, manual | format, lint and test on Linux |
| `platforms.yml` | once a day if `main` changed, tags `v*`, manual | tests on Windows and macOS, builds and tries both installers |
| `release.yml` | a tag `v*` | builds both installers into a draft release |

To try a branch on Windows and macOS before merging it, or to get fresh
installers: *Actions → Windows and macOS → Run workflow*. Installers from these
runs are kept for 7 days.

To release: set `version` in `Cargo.toml`, commit, then
`git tag v0.1.0 && git push origin v0.1.0`. Check the draft on the repository's
Releases page and publish it there.

On a private repository the free Actions allowance is limited. A Windows minute
costs about 1.7 times a Linux minute and a Mac minute about 10 times.

## Not built

Windows on Arm (the x64 build runs there under emulation), Linux, automatic
updates, and the Mac App Store and Microsoft Store packages.
