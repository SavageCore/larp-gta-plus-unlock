# GTA+ Unlock

A standalone native mod for the title that makes its local GTA+ membership checks report
an active membership. It is a DLL and works on the title's own code in memory, so it does
not depend on the runner that launched the game: VODKA, LarpCity,
[Kelvaroq](https://github.com/fablinoo/kelvaroq) and other runners all work, as does any
loader that puts the DLL in the game process.

This is the standalone form of the GTA+ Unlock option from
[skuza-oss/vodka#582](https://github.com/skuza-oss/vodka/pull/582), so it can be used
without that PR being merged.

## Install

1. Download `gta_plus_unlock.dll` from the
   [latest release](https://github.com/SavageCore/larp-gta-plus-unlock/releases/latest).
2. Copy it into the `mods` folder next to the runner executable
   (`<runner>\mods\gta_plus_unlock.dll`, for example beside `vodka.exe`). Create `mods`
   if it does not exist.
3. Start the game through the runner as usual.

To remove it, delete the DLL from `mods`.

If your runner already has the built-in GTA+ Unlock option (it writes `LARP_GTA_PLUS`),
this mod steps aside and the built-in option decides.

## My other mods

- [Exit Game](https://github.com/SavageCore/larp-exit-game): shows the pause menu's Exit
  Game item and makes it quit the title to the desktop.
- [Quicksave](https://github.com/SavageCore/larp-quicksave): F5 quick save and F6 quick
  load for the title without opening the pause menu.
- [RSG Account](https://github.com/SavageCore/larp-rsg-account): makes the Rockstar
  Account Linking Reward report as owned.
- [Date Format](https://github.com/SavageCore/larp-date-format): adds Date Format and
  Year Format rows below Clock Format and shows save dates with the full year.

## Verify the download

Each release ships `gta_plus_unlock.dll.sha256` beside the DLL:

```powershell
$expected = (Get-Content .\gta_plus_unlock.dll.sha256).Split()[0]
(Get-FileHash .\gta_plus_unlock.dll -Algorithm SHA256).Hash.ToLower() -eq $expected
```

`True` means the file is intact. To compare by eye:

```powershell
Get-FileHash .\gta_plus_unlock.dll -Algorithm SHA256
```

In cmd.exe: `certutil -hashfile gta_plus_unlock.dll SHA256`

In Git Bash or WSL with `sha256sum`: `sha256sum -c gta_plus_unlock.dll.sha256`

The DLL is unsigned, so Windows SmartScreen may warn; the hash is the check.

## How it works

- On load, the mod registers for loader DLL notifications (`LdrRegisterDllNotification`).
- For each loaded module it checks the PE header's `SizeOfImage` and the bytes at two
  RVAs against the known prologues. The check is name-agnostic: any loader that maps the
  supported image as a module is recognized.
- The notification callback only records a matching base; an installer thread then
  installs the detours outside the loader lock, because Microsoft warns against calling
  into other modules from that callback.
- On a match it installs two inline detours (relay plus trampoline), each validated
  against the image first, and rolls the first one back if the second fails to install:
  - the GTA+ membership query returns an active status for membership kind `0`;
  - the product-status query returns an active status for product key `0x24fbbfb7`;
  - every other argument is forwarded to the original function unchanged.

Only the mapped image changes; the title's files are untouched.

Supported build: the original title executable with BLAKE3
`b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93` (the build PR #582
targets). Any other build is refused because the entry bytes do not match.

## Build

```powershell
cargo build --release
```

The DLL is written to `target\release\gta_plus_unlock.dll`. The toolchain is pinned in
`rust-toolchain.toml`; the MSVC target and linker are required.

`cargo test` runs the detour tests against synthetic functions.

## Releases

The workflow in `.github/workflows/release.yml` runs on tags:

```powershell
git tag v0.1.0
git push origin v0.1.0
```

It tests, builds, writes `gta_plus_unlock.dll.sha256`, and publishes a GitHub release with
the DLL and the checksum file.

## Scope and limits

- Local and in-memory only: it does not save anything or grant account entitlements.
- It works wherever a DLL can be loaded into the process that maps the supported image;
  a runner's `mods` folder is the usual install. The runner itself is not modified.
- Unsigned. Use at your own risk. Not affiliated with Rockstar Games or skuza.

## Credits

Original PR: [skuza-oss/vodka#582](https://github.com/skuza-oss/vodka/pull/582) — the GTA+
Unlock option.

The GTA+ unlock implementation is by [BingYanchi](https://github.com/BingYanchi), as
contributed in [skuza-oss/vodka#582](https://github.com/skuza-oss/vodka/pull/582#issuecomment-7742037727).
This repository packages it as a standalone DLL with a CI-built release.

## License

MIT. See [LICENSE](LICENSE).
