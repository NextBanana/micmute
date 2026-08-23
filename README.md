# MicMute (Rust)

Mute your microphone with a hotkey. A lean reimplementation of the original
[MicSwitch](https://github.com/iXab3r/MicSwitch) in Rust.

A single Win32 program with no framework, no runtime and no installer. The exe
is around 320 KB and brings everything it needs.

## Features

- **Hotkey toggle** — freely assignable, system wide, works over any program
- **Push-to-talk** — the microphone is only open while the key is held
- **Mouse buttons** — middle button and thumb buttons 4 and 5 can be assigned
- **Tray icon** — shows the state, left click switches
- **Notification tone** when muting and unmuting
- **Overlay** — a freely placeable glyph on screen, adjustable in size and
  transparency, optionally locked and click-through, with five display modes
- **All microphones** — optionally switches every active capture device
  instead of only the default one
- **Autostart** through the registry Run key
- Picks up changes made elsewhere (Windows settings, a headset button, other
  programs) and follows them without noticeable delay

## Usage

Start the program. There is only a tray icon, no window.

| Action | Effect |
|---|---|
| Left click the tray icon | Switch the microphone |
| Right click the tray icon | Menu |
| Right click the overlay | The same menu |
| Drag the overlay | Move it, as long as the position is not locked |

The overlay submenu offers five display modes:

| Menu entry | Behaviour | `overlay_mode` |
|---|---|---|
| Always show | permanently visible | `always` |
| Only while muted | visible while muted, hidden otherwise | `muted` |
| Only while live | visible while the microphone is open | `unmuted` |
| Only when switching | brief flash on every change | `change` |
| Off | never visible | `off` |

The flash duration for *Only when switching* is `overlay_flash_ms` in the
configuration and defaults to 1.8 seconds.

In the state-dependent modes the overlay can only be moved while it happens to
be visible. To reposition it, either switch to the matching state or briefly
select *Always show*.

The hotkey is set through *Change hotkey …*: press the key or mouse button you
want, Esc cancels. The default is `Ctrl + Shift + M`.

*Swallow the key* keeps the hotkey from also reaching the program in the
foreground, which helps when the key would otherwise trigger something in a
game.

## Configuration

`%APPDATA%\MicMute\config.ini`, a plain text file. It is created on first
start and rewritten whenever something changes in the menu. The hotkey is
stored as `modifiers:keycode` so the file stays valid regardless of keyboard
layout.

### Coming from the MicSwitch-named builds

Version 3.0.0 renamed the program, which moves two things. Neither is picked up
automatically:

- Settings now live in `%APPDATA%\MicMute` instead of `%APPDATA%\MicSwitch`.
  Copy `config.ini` across, or just set things up again from the menu. The old
  folder can then be deleted.
- Autostart is registered under a new name. Turn *Start with Windows* off in the
  old version before replacing it, otherwise a stale `MicSwitch` entry remains
  in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` pointing at an exe
  that no longer exists.

## Building

Requires [Rust](https://rustup.rs/).

**On Windows (recommended)**

```cmd
cargo build --release
```

Result: `target\release\micmute.exe`

This needs the MSVC toolchain and the Visual Studio Build Tools. Step by step
instructions are in [BUILD-MSVC.md](BUILD-MSVC.md), including the route through
GitHub Actions that requires nothing installed locally.

**Cross-compiling on Linux**

```sh
rustup target add x86_64-pc-windows-gnu
sudo apt install gcc-mingw-w64-x86-64
cargo build --release --target x86_64-pc-windows-gnu
```

Result: `target/x86_64-pc-windows-gnu/release/micmute.exe`

Either way the exe depends on Windows system DLLs only — no mingw runtime, no
.NET.

## Layout

```
src/
  main.rs      window, tray icon, menu, state machine, message loop
  audio.rs     Core Audio: reading and setting the mute state
  hooks.rs     global keyboard and mouse hooks
  hotkey.rs    hotkey type, display name from the system layout
  glyph.rs     software rasteriser for the microphone glyph (platform neutral)
  icon.rs      Windows side of the rasteriser (DIB, HICON)
  overlay.rs   layered window with per-pixel transparency
  sound.rs     notification tones, generated in memory
  config.rs    INI file and autostart entry
  util.rs      UTF-16 helpers, paths
assets/
  micmute.ico        generated from the rasteriser, 16 to 256 pixels
  micmute.manifest   DPI, privilege level, supported Windows versions
  micmute.rc         resource script with the version block
build.rs               embeds the resources
```

Around 1,900 lines. The only dependency is the Windows bindings (`windows` and
`windows-core`; the latter is required by the generated COM objects and is
already in the dependency tree of the former).

## Design decisions

**No icon file in the binary.** The tray glyph and the overlay are rendered at
runtime from distance functions. That gives a cleanly antialiased image at any
DPI level and any overlay size without shipping image files. The same
rasteriser serves both outputs.

**Event driven rather than polling.** Windows reports mute changes through
`IAudioEndpointVolumeCallback` and device changes through
`IMMNotificationClient`. Both callbacks run on a foreign thread and do nothing
but post a window message — they neither block nor call back into the audio
API. Periodic polling is gone entirely: the program reacts immediately instead
of after a delay and needs no wakeups at all when idle.

Recurring timers now only run where they are needed: the key watchdog while the
hotkey is held, and an infrequent z-order top-up while the overlay is visible.
With the overlay off and no key held, no timer runs at all.

Should the notifications fail to arrive on some system, `poll_ms=2000` in the
configuration additionally enables the old polling behaviour. The default is
`0`, meaning off.

**Audio endpoints are re-resolved on failure.** A stale endpoint causes one
rebind and a retry rather than a keypress that quietly does nothing — precisely
the failure class the original repeatedly crashed on.

**The hooks touch no shared state.** The hook callbacks read atomics only and
post messages to the main window, so the message pumping done by
`TrackPopupMenu` cannot deadlock against them — a classic pitfall with
low-level hooks.

**The mouse hook only runs when needed**, that is with a mouse button assigned
or during hotkey capture. A global mouse hook otherwise sees every single mouse
movement.

**Push-to-talk has a safety line.** If the release event goes missing — focus
change, locked screen — the microphone would stay open. A watchdog therefore
checks whether the key is still physically held and mutes otherwise.

**The overlay reasserts its z-order.** `WS_EX_TOPMOST` alone is not enough: the
taskbar is topmost as well, and within that band whoever was raised last wins.
Clicking the taskbar used to push the overlay underneath. A WinEvent hook on
`EVENT_SYSTEM_FOREGROUND` reports every focus change, after which the overlay
is raised again.

## Antivirus

Some scanners report this program as a trojan. That is a false positive, but it
has understandable reasons — and only some of them can be addressed.

**Where the suspicion comes from**

1. The program installs a system-wide keyboard hook (`WH_KEYBOARD_LL`). That is
   technically the same interface a keylogger uses. For global hotkeys with
   push-to-talk there is no alternative: `RegisterHotKey` reports the press but
   not the release.
2. The exe is unsigned and has no distribution through which a reputation could
   build up.
3. Binaries linked with the GNU toolchain (mingw) are flagged by heuristics
   considerably more often than those from the MSVC linker.

**What has been done about it**

- Icon, application manifest and a full version block are embedded. An exe
  without those is an additional warning sign to heuristics.
- The manifest explicitly requests `asInvoker`, that is no elevation.
- The mouse hook is only installed when a mouse button is assigned.
- `.github/workflows/build.yml` builds the program on a Windows runner with the
  MSVC toolchain, verifies the embedded resources and prints the SHA256 sum.
  That build is flagged less often than a cross-compiled one. See
  [BUILD-MSVC.md](BUILD-MSVC.md).

**What remains**

- **Report the false positive.** For Microsoft Defender that goes through
  <https://www.microsoft.com/en-us/wdsi/filesubmission> as "Software developer",
  category "Incorrectly detected". Such reports are usually processed within a
  few days and the signature is adjusted.
- **Sign it.** A code signing certificate largely removes the problem, but it
  costs money and requires an identity check. A self-signed certificate does
  not help against Defender or SmartScreen.
- **Build it yourself.** Producing the exe on your own machine sidesteps the
  reputation question for downloaded files entirely.

## Security and hardening

Findings from a review of the program:

**DLL search path.** For statically imported DLLs the Windows loader searches
the program directory first. The KnownDLLs mechanism prevents that for core
DLLs, but not for `winmm.dll`, which is needed for the notification tones. A
forgery placed there would have been loaded. `winmm` is therefore now loaded at
runtime with `LOAD_LIBRARY_SEARCH_SYSTEM32` and no longer appears in the import
table. Additionally `SetDefaultDllDirectories` restricts the search path for
all further loads to System32 at startup.

**Re-entering the window procedure.** An open context menu keeps pumping
messages. Timers and hotkeys could therefore re-enter the window procedure
while it was already modifying program state — two concurrent mutable accesses
to the same data. The menu now returns its selection through `TPM_RETURNCMD`
instead of `WM_COMMAND`, and a guard rejects nested calls. Side effect: a
hotkey pressed exactly while the menu is open is dropped.

**Hotkey capture without end.** Clicking *Change hotkey* and then pressing
nothing used to leave the capture open indefinitely, so the next keypress
anywhere in the system would have been swallowed. It now aborts after ten
seconds. The program also warns when a key without a modifier is chosen, since
that would switch during ordinary typing as well.

**Configuration file.** The directory comes from `SHGetKnownFolderPath` rather
than `%APPDATA%`; if both fail, the temp directory is used and never the
working directory. Reading is capped at 64 KB.

**Buffer edges.** Truncation for tooltip and balloon text leaves no half
surrogate pair behind and no longer runs past the end on an empty target. DIB
creation checks that the pixel count matches the stated size.

**Privileges.** The manifest requests `asInvoker`. The program needs no
elevation, opens no network connection and writes nothing beyond its
configuration file and the autostart entry.

**Robustness at startup.** On autostart the program sometimes launches before
Explorer is ready; registering the tray icon is retried up to ten times. If the
keyboard hook or access to the audio devices fails, there is a notification
instead of silent uselessness.

**Overlay position.** A stored position is checked against the bounds of all
monitors. After unplugging a screen the overlay slides back into the visible
area instead of becoming unreachable.

**Deliberately unchanged:** the glyph is rasterised anew on every state change
rather than cached. At 64×64 pixels that is a few dozen microseconds, a handful
of times per minute — a cache with a lifecycle for the GDI bitmaps would be
more code for no measurable gain.

## Differences from the original

The original is a WPF application on .NET 6 (out of support since November
2024) that pulls in the PoeShared framework through four project references,
along with ReactiveUI, DynamicData, the Unity container, Prism, log4net and a
Squirrel auto-updater — plus packages such as CsQuery (an HTML parser) and
SevenZipSharp. That explains its memory footprint.

Not carried over: auto-update, volume control, separate icon and sound files,
settings window. The settings live in the context menu.

## Still open

The exe is compiled and linked on Linux but has **not been run on Windows**.
The code builds and the bindings come from the official Windows metadata, but
that is no substitute for a practical test. Worth checking:

- Tray icon appears and switches on left click
- The hotkey works in fullscreen games too
- Push-to-talk timing
- Overlay: dragging, locking, size, transparency
- Behaviour when the default microphone changes while running
- The overlay stays visible after clicking the taskbar
- State-dependent overlay modes switch correctly
- The display follows changes made elsewhere without noticeable delay
- Exiting does not hang (the COM callbacks are unregistered first)
- The tray icon appears on autostart, before Explorer is ready

With games in exclusive fullscreen an overlay can force a switch to borderless
windowed mode or not appear at all. That is a Windows characteristic, not a bug
in this program. The *Only when switching* mode or the notification tone helps
in that case.

## License

MIT
