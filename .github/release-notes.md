Standalone native mod that unlocks local GTA+ membership in the supported title build.

## What's changed in v0.1.1

- Detours are now installed by a worker thread instead of inside the loader
  notification callback, which Microsoft warns against calling other modules from.
- If installing the second detour fails, the first is rolled back, and the log
  message says so accurately.
- Memory-protection restore and instruction-cache flush failures are now checked
  instead of ignored.

## Install

1. Download `gta_plus_unlock.dll` below.
2. Copy it into the `mods` folder of the runner you use:
   `<runner>\mods\gta_plus_unlock.dll`
   (for example beside `vodka.exe`). Create `mods` if it does not exist.
3. Start the game as usual.

To remove it, delete the DLL from `mods`.

Works with any runner that loads mod DLLs into the game process (VODKA, LarpCity,
Kelvaroq and others); the mod changes the title's own code in memory, not the runner.

If your runner already has the built-in GTA+ Unlock option (it writes `LARP_GTA_PLUS`), this mod steps aside and the built-in option decides.

## Verify the download

Each release ships `gta_plus_unlock.dll.sha256` beside the DLL. In PowerShell (Terminal):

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

## Credits

GTA+ unlock implementation by [BingYanchi](https://github.com/BingYanchi), as contributed in
[skuza-oss/vodka#582](https://github.com/skuza-oss/vodka/pull/582#issuecomment-7742037727).

## Notes

- Only the supported original title build is patched: both function entries are checked before anything is written, and any other build is refused.
- Local membership only: it changes what the title's own membership queries answer in memory. Nothing is written to the game files, and it does not grant account entitlements.
- Use at your own risk.
