<p align="center"><img src="assets/logo.png" width="128" alt="Ayna Merkezi logo"></p>

# Ayna Merkezi (iPhone + Mac)

*[Türkçe](README.tr.md)*

Mirror your iPhone on Windows and control it with the PC's mouse and keyboard. Connect to a Mac on the same
network (e.g. a Mac mini) with its code, and see and control its screen. The iPhone needs no extra hardware or
app; the Mac only runs this project's small menu-bar helper (**Ayna Ajan**) — no other remote-desktop software.

- **Main window (Ayna Merkezi / Settings):** turn iPhone on/off (when off, the receiver stops and its icon
  disappears), screen size, Mac connection, language (English / Türkçe), *Start with Windows*, *Refresh Zoom on
  connect* and **Check for updates / Install**. Opens from the notification-area icon, the right-click menu of
  the taskbar icons (*Settings*), or by starting the exe again.
- **Notification area:** the app's own icon (left click: Settings; right click: Settings, Check for updates,
  Quit). The icon of the bundled AirPlay receiver (uxplay-windows) is removed from there.
- **Taskbar icons on every monitor:** an iPhone icon left of Start and a Mac icon left of it. Windows open on the
  monitor of the icon you click. Right click: show/hide, **Disconnect**, **Settings**, **Check for updates**,
  *Start with Windows*, **Quit**.

## iPhone

- **Mirroring:** AirPlay (UxPlay receiver). The image appears in a borderless window with iPhone-like rounded
  corners right above the taskbar icon. **Ctrl + wheel** resizes it.
- **Control:** the PC's own Bluetooth connects to the iPhone as a **touch screen**; a click in the window is a
  finger tap at the same spot. No pointer, no AssistiveTouch.
- **Keyboard and clipboard:** typing goes to the iPhone; **Ctrl+V** types the Windows clipboard text.
- **Side buttons:** volume +/− on the left edge, power on the right edge (wakes / locks the iPhone).
- **Sending files:** drop files onto the iPhone window or icon; they go to iCloud Drive › *iPhone Ayna*
  (requires iCloud for Windows).

### Setup (once)

1. Download **`AynaMerkezi-Setup.exe`** from the [latest release](../../releases/latest) and run it. It installs
   for the current user (no admin rights) into `%LOCALAPPDATA%\Programs\Ayna Merkezi`, adds a Start menu entry
   (optionally a desktop icon and *Start with Windows*) and starts the app. To remove it: **Control Panel ›
   Programs and Features › Ayna Merkezi › Uninstall** (or Settings › Apps); it can also remove the settings.
   Windows may show a SmartScreen warning because the installer isn't code-signed (*More info › Run anyway*).
   Portable alternative: extract `AynaMerkezi-Windows.zip` and run `iPhoneAyna.exe` from it (it needs the
   `bin\uxplay` folder next to it); `iPhoneAyna.exe` alone in the release is the update file.
2. **Mirroring:** same Wi-Fi; on the iPhone, Control Center → Screen Mirroring → **Ayna**.
3. **Control:** iPhone Settings → Bluetooth → pair the PC. Settings → Accessibility → **Zoom: On** (iOS only
   accepts external touch input while Zoom is on; triple-finger double tap to zoom out again). Choose the same
   hardware keyboard layout as on Windows.

| On the PC | On the iPhone |
| --- | --- |
| Left click / drag | Tap / swipe |
| Wheel | Scroll |
| Right click | Long press |
| Middle click | Home screen |
| Keyboard | Typing (Ctrl acts as Cmd) |
| Ctrl+V | Types the clipboard text |
| Esc | Hides the window |

## Mac

Same local network only; no server or internet needed.

**On the Mac (once):** install **Ayna Ajan** from `AynaAjan.dmg` (release assets), allow **Screen Recording** and
**Accessibility** in System Settings › Privacy & Security, and read the Mac's 9-digit **code** in the menu bar.

**On Windows:** click the **Mac icon**, type the code, **Connect**. The first time, both screens show a 6-digit
verification code: if they match, press **Allow** on the Mac and **Codes match** on Windows. After that the
devices prove their identity with a pairing key and connect automatically.

- **Mac window:** borderless, rounded, opens to the right of the Mac icon. **Ctrl → Command**, **Alt → Option**,
  Windows key → Control. Hiding the window keeps the connection; it reconnects by itself after sleep or network
  loss. If the Mac stops answering discovery, the last known address is tried directly.
- **Windows shortcuts on the Mac:** in Finder **Delete** moves to Trash, **Enter** opens, **F2** renames,
  **Backspace** goes back, **Ctrl+X / Ctrl+V** moves; in text **Home/End**, **Ctrl+←/→** word by word,
  **Ctrl+Y** redo, **Alt+F4** close window.
- **Drag and drop files** both ways: drop onto the Mac window to copy into the Finder folder under the pointer
  (or the Desktop); drag a file out of the Mac window to drop it anywhere on Windows. The file icon and name
  follow the pointer on both sides.
- **Shared clipboard:** text and images copied on either side are available on the other while connected.
  Copied files work too: Ctrl+C on one side, Ctrl+V on the other (up to 2 GB from the Mac; drag larger ones).
  Content password managers mark as hidden is not shared. Turn it off in Settings › *Features*.
- **One pointer:** the Mac cursor isn't drawn into the video; the Windows cursor stays lag-free but takes the
  Mac cursor's shape.
- **Games (pointer lock):** when a game hides and captures the mouse, the Windows cursor is confined to the Mac
  window and raw mouse movement is sent as relative motion, so the camera turns freely. To release the mouse,
  **hold the switch key (Right Ctrl) for 5 seconds** (a countdown appears; one press if *5-second hold to return*
  is off). Click the window to capture again;
  leaving the window also releases it (with Alt+Tab, if *Switch to the Mac by key* is off).
- **Switch to the Mac by key (off by default):** with Settings › *Features* › *Switch to the Mac by key* on, nothing reaches the Mac
  when the mouse is over its window. **Press Right Ctrl once** to go to the Mac: the pointer stays inside the Mac
  window, the Windows key and Alt+Tab go to the Mac too, and the window gets a blue border. **Hold the same key for
  5 seconds** to return (one press if *5-second hold to return* is off); the pointer and the front window come back as you left them. Dragging files works both ways
  as before. With separate screens, push the pointer against an edge to reach the other Mac window. Change the key
  under *Key for the Mac*; Right Ctrl and Right Shift still work in shortcuts, any other key only switches while the
  Mac window is open. On the Mac side, volume keys stay with Windows and Print Screen takes a Mac screenshot. If the connection drops or the window closes you are back on Windows; Ctrl+Alt+Del
  always works.
- **Mac icon right-click:** Mac screen size, *Show iPhone via Mac*, *Disconnect*, *Settings*, *Quit*.
- **Several monitors:** Settings › *Features* › *Screens*: *Single window* (default), *Same screen* (the Mac icon on each
  extra monitor opens a window with the same Mac screen) or *Separate screens* (each extra monitor becomes its own
  Mac display, arranged like the Windows monitors; the Mac desktop spans them). Windows open only from that
  monitor's Mac icon; its right-click menu can remove the monitor from the Mac or add it back. Separate screens
  need the current Ayna Ajan and use more bandwidth (one video stream per screen).
- **iPhone via Mac (experimental):** *Show iPhone via Mac* starts the Mac's iPhone Mirroring without opening a
  window; the **iPhone taskbar icon** then shows it in the usual iPhone window, next to the Mac window, while the
  iPhone stays locked with its screen off. The mouse follows the window under the pointer, the keyboard follows
  the active window. The Mac has one pointer and one frontmost app, so the two are used in turn: typing on the
  iPhone moves the Mac's current app to the background until you return to the Mac window. *Stop iPhone via Mac*
  ends it. The Mac never shows it on its own screen: Ayna Ajan opens it on a hidden virtual
  display. Requires macOS 15 on Apple silicon, iOS 18, the same Apple Account, and iPhone Mirroring set to
  authenticate automatically.

### Features window

Settings › *Features* switches each of these on or off and shows the Mac's CPU, memory, disk and temperature.

- **Sound:** the Mac's audio plays on this PC; its own speaker can be muted meanwhile. The speaker icon in the Mac icon's right-click menu silences the Mac everywhere.
- **Microphone** (off by default): sends this PC's microphone to the Mac. Needs the free
  [BlackHole](https://github.com/ExistentialAudio/BlackHole) driver, selected as the microphone in the Mac app.
- **Full screen and mini window:** full screen shows frame rate and latency in the corner; the mini window stays on
  top at the bottom right.
- **App launcher:** type to open a Mac app, a command or a web address on the Mac. Three or more letters also search
  the files in your Mac home folder: Enter opens, Ctrl+Enter downloads. Right-click an app to put a shortcut on the
  Windows desktop or to open it in its own window.
- **Mac app in its own window** (experimental): shows only that app, without its menu bar.
- **Last 30 seconds:** kept in memory; Ctrl+Alt+B saves them as MP4.
- **Text from screen:** select any area to copy its text. Uses Windows' own text recognition, offline.
- **Clipboard history** (off by default): kept in memory only.
- **120 FPS** (experimental, off by default): a Mac without a monitor runs its desktop at 120 Hz. At 4K the picture is
  sent as HEVC (the H.264 encoder cannot keep up with 4K frames); the Mac's chip may still fall short of 120 (about
  100 frames a second measured on an Apple M4).
- **Game mode:** full screen, 1080p stream, no notifications.
- **Scheduled sleep:** puts the Mac to sleep nightly at the chosen time, or once when the current transfer ends.
- **Screenshot and recording:** saved to Pictures / Videos › *Ayna Merkezi* (PNG and MP4). The pointer is not
  included; recordings have sound only while *Mac sound on this PC* is on.
- **Power:** sleep, wake, lock, restart, shut down. Waking is reliable over Ethernet and varies on Wi-Fi. An Apple
  silicon Mac that is shut down cannot be turned on over the network; use *Sleep*.
- **Lock together / sleep together** (off by default): the Mac follows this PC.
- **Sleep the Mac at shutdown** (on by default): a connected Mac goes to sleep when this PC shuts down, not when it restarts.
- **Mac notifications** (experimental, off by default).

| Shortcut | Action |
|---|---|
| Ctrl+Alt+M | Show / hide the Mac window |
| Ctrl+Alt+F | Full screen |
| Ctrl+Alt+K | Mini window |
| Ctrl+Alt+P | Screenshot |
| Ctrl+Alt+R | Start / stop recording |
| Ctrl+Alt+L | App launcher and file search |
| Ctrl+Alt+B | Save the last 30 seconds |
| Ctrl+Alt+C | Copy text from the screen |
| Ctrl+Alt+V | Clipboard history |
| Ctrl+Alt+O | Game mode |

**Security:** each session uses ephemeral ECDH P-256, HKDF-SHA256 and AES-256-GCM per direction; pairing needs
confirmation on both screens. Protocol details are at the top of `src/mac.rs` and
`mac-agent/Sources/main.swift`.

## Updates

Every push to `main` builds a signed release (`vN`). Windows and the Mac helper check for updates on their own
(or **Check for updates** / **Install**), verify the RSA-signed manifest and file hashes, and replace
themselves. Windows installs while no window is open; the Mac helper installs while nobody is connected,
or right away with **Install Version N** in its menu (Windows reconnects by itself).

## Language

Windows: Settings › Language (English / Türkçe); default follows the Windows display language. Mac: follows the
macOS language.

## Known limitations

- AirPlay compresses with H.264; not lossless.
- The Bluetooth adapter must support the *peripheral* role.
- Logs: `%TEMP%\iPhoneAyna.log`, `%TEMP%\iPhoneAyna-uxplay.log`.

## Development

```
cargo build --release
copy target\release\iphone-ayna.exe iPhoneAyna.exe
```

Rust + `windows` crate (Windows app), Swift (`mac-agent/`, `build.sh` makes a universal .app and .dmg).
`tools/make_icon.py` regenerates the logo (`assets/`). `bin\` (UxPlay binaries) is not in the repository.
`installer/AynaMerkezi.iss` (Inno Setup 6) builds `AynaMerkezi-Setup.exe`.
GitHub Actions builds both, tests the installer (silent install + uninstall) and publishes the release
(`.github/workflows/build.yml`).

Built on: [abhishek-raj/windows-ble-hid](https://github.com/abhishek-raj/windows-ble-hid),
[sakx7/iOSBleDigitizer](https://github.com/sakx7/iOSBleDigitizer),
[leapbtw/uxplay-windows](https://github.com/leapbtw/uxplay-windows) (bundled in the release zip as `bin\uxplay`,
version 2.0.0.1736; UxPlay is GPL-3.0, see `bin\uxplay\LICENSE.rtf`).
