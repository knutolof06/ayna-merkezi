<p align="center">
  <a href="README.md"><img src="assets/readme/flags/gb.svg" width="30" alt="English" title="English"></a>&nbsp;
  <a href="README.zh.md"><img src="assets/readme/flags/cn.svg" width="30" alt="中文" title="中文"></a>&nbsp;
  <a href="README.hi.md"><img src="assets/readme/flags/in.svg" width="30" alt="हिन्दी" title="हिन्दी"></a>&nbsp;
  <a href="README.es.md"><img src="assets/readme/flags/es.svg" width="30" alt="Español" title="Español"></a>&nbsp;
  <a href="README.fr.md"><img src="assets/readme/flags/fr.svg" width="30" alt="Français" title="Français"></a>&nbsp;
  <a href="README.tr.md"><img src="assets/readme/flags/tr.svg" width="30" alt="Türkçe" title="Türkçe"></a>
</p>

<p align="center"><a href="https://knutolof06.github.io/ayna-merkezi/"><img src="assets/readme/hero.svg" width="100%" alt="Ayna: Windows above the mirror line, its reflection is the Mac"></a></p>

<h1 align="center">Ayna</h1>

<p align="center">
  <b>Every screen on your desk, one click from the Windows taskbar.</b><br>
  See and control a Mac on your network as if it were a window, and jump into Remote Desktop PCs without hunting for addresses.
</p>

<p align="center">
  <a href="https://knutolof06.github.io/ayna-merkezi/"><b>Website</b></a> &nbsp;·&nbsp; <a href="https://youtu.be/WSmlyFI1zSM"><b>30-second film</b></a> &nbsp;·&nbsp; <a href="../../releases/latest/download/AynaMerkezi-Setup.exe"><b>Download for Windows</b></a> &nbsp;·&nbsp; <a href="../../releases/latest/download/AynaAjan.dmg"><b>Mac helper</b></a>
</p>

<p align="center">
  <a href="../../releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/knutolof06/ayna-merkezi?label=download&color=ffe8ba&labelColor=0f1517"></a>
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-6aaeff?labelColor=0f1517">
  <img alt="macOS 13+" src="https://img.shields.io/badge/macOS-13%2B-ffb169?labelColor=0f1517">
  <img alt="Languages" src="https://img.shields.io/badge/languages-6-d5dedf?labelColor=0f1517">
</p>

> **Ayna** means *mirror* in Turkish, and *āīnā* (आईना) means the same in Hindi and Urdu. One small word, two of our six languages.

<p align="center">
  <a href="https://youtu.be/WSmlyFI1zSM"><img src="assets/readme/film.webp" width="100%" alt="A Windows desktop: clicking the taskbar icon opens the Mac, text copied on Windows is pasted there and a file is dropped into it"></a><br>
  <a href="https://youtu.be/WSmlyFI1zSM"><b>▶ Watch the 30-second film with sound</b></a>
</p>

## What it does

| | | |
|---|---|---|
| <img src="assets/readme/simge/mac.svg" width="40" alt=""> | **Mac in a window** | Your Mac's screen streams to Windows in real time (H.264, or HEVC at 4K for ~100 fps). Mouse, keyboard, clipboard, files and sound go both ways. No remote-desktop server on the Mac, just a tiny menu-bar helper. |
| <img src="assets/readme/simge/uzak.svg" width="40" alt=""> | **Remote Desktop, organised** | Your RDP accounts with live online dots, a network scan that finds machines for you and Wake-on-LAN. Sessions open in Ayna's own window, just like the Mac. Each account keeps its own password in Windows Credential Manager. |
| <img src="assets/readme/simge/cubuk.svg" width="40" alt=""> | **Lives on the taskbar** | Each kind of connection has its own icon left of Start, on every monitor. Click to open, click again to hide. |
| <img src="assets/readme/simge/dil.svg" width="40" alt=""> | **Six languages** | English, 中文, हिन्दी, Español, Français, Türkçe. Picks your Windows language by default. |
| <img src="assets/readme/simge/sir.svg" width="40" alt=""> | **Private by design** | Local network only, no cloud, no account. Every session uses fresh keys (ECDH P-256 + AES-256-GCM); new devices are approved on both screens. |
| <img src="assets/readme/simge/yeni.svg" width="40" alt=""> | **Updates itself** | Every release is signed; the apps check the signature before they replace themselves. |

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Get started

1. **Windows:** download **`AynaMerkezi-Setup.exe`** from the [latest release](../../releases/latest) and run it. No admin rights needed. *(SmartScreen may warn because the installer isn't code-signed: More info → Run anyway.)*
2. **Mac:** install **Ayna** from `AynaAjan.dmg` in the same release. In System Settings → Privacy & Security, allow **Screen Recording** and **Accessibility**. The menu-bar icon shows the Mac's 9-digit code.
3. **Connect:** click the **Mac** icon on the Windows taskbar, type the code, press **Connect**. The first time both screens show the same 6-digit check code: approve it on both sides. After that they find each other on their own.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## The Mac window

<details open>
<summary><b>Seeing and controlling</b></summary>

- Connects only when you press **Connect**. To have it connect at startup and whenever you open the window, turn on *Connect to the Mac automatically* in Features.
- Opens at the **bottom middle of the monitor**, just above the taskbar; drag the size slider (right-click the Mac icon) and it grows upwards and to both sides until it **fills the screen at 100%**.
- **Full screen** (Ctrl+Alt+F) and a **mini window** that stays on top (Ctrl+Alt+K).
- **Picture quality:** Normal (1080p), 2K, 4K, and an optional **120 FPS** mode. At 4K the Mac switches to HEVC automatically when this PC can decode it (an Apple M4 reaches about 100 frames a second at 4K).
- **One pointer:** the Windows cursor takes the Mac cursor's shape with zero lag. Games that capture the mouse (Minecraft and friends) get raw relative movement, so the camera turns freely.
- **Keys feel like Windows:** Ctrl acts as Command, Alt as Option. In Finder, Delete moves to Trash, Enter opens, F2 renames; in text, Home/End and Ctrl+←/→ work as expected.
- **Switch by key** (optional): the mouse no longer wanders onto the Mac by accident. Press Right Ctrl once to go to the Mac, press it again (or hold 5 s, your choice) to come back.
- **Several monitors:** one window, the same screen on every monitor, or each monitor as its own Mac display.
</details>

<details>
<summary><b>Moving things between the two</b></summary>

- **More than one PC:** up to four PCs can be connected to the Mac at the same time. They see the same screen and share its mouse and keyboard; extra Mac displays belong to one PC at a time.
- **Clipboard** both ways: text, images, and copied files (Ctrl+C on one side, Ctrl+V on the other).
- **Drag and drop** files onto the Mac window, or drag files out of it onto Windows.
- **Sound:** the Mac plays through this PC; optionally mute the Mac's own speaker.
- **Microphone:** send this PC's microphone to the Mac (needs [BlackHole](https://github.com/ExistentialAudio/BlackHole)).
</details>

<details>
<summary><b>Extras</b></summary>

- **App launcher** (Ctrl+Alt+L): open Mac apps, commands, web addresses, and search Mac files.
- **Screenshot** (Ctrl+Alt+P), **recording** (Ctrl+Alt+R), **last 30 seconds** kept in memory (Ctrl+Alt+B).
- **Text from screen** (Ctrl+Alt+C): select any area to copy its text, offline.
- **Clipboard history** (Ctrl+Alt+V), **game mode** (Ctrl+Alt+O).
- **Power:** sleep, wake, lock, restart, shut down; scheduled sleep; lock and sleep together with this PC.
- **A Mac app in its own window** (experimental), Mac notifications on Windows (experimental).
</details>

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

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Remote Desktop

The **Remote Desktop** icon opens a list of your RDP machines.

- **Add** an account: a PC's name or address, a user name and, if you like, its password. Several accounts on the same PC stay separate: each password is saved for that account only, in Windows Credential Manager, never in Ayna's settings, files or log.
- **Scan the network:** Ayna looks for machines answering on the Remote Desktop port in your local network and offers to add them.
- **Live status:** a green dot when a machine answers, grey when it doesn't.
- **Wake it up:** once Ayna has seen a machine online it remembers its network address and can wake it with Wake-on-LAN.
- **Connect:** the session opens in Ayna's own window at the bottom middle of the screen, like the Mac window, and follows the same size setting. Three round buttons (hide, full screen, close) wait unseen just outside its top-right corner: bring the pointer near and it lights them up like a torch. In full screen they light up inside. Right-click the account's icon for the same panel as the Mac's: size, sound, full screen, mini window. Windows' own Remote Desktop window is still there as a fallback.
- **Picture your way:** the same panel has *Display and features*: fit the window or a fixed resolution up to 4K, scale, colour depth, connection speed, where the sound plays, microphone and clipboard. With several monitors, duplicate the same screen on each of them or spread the remote desktop over all of them.
- **Files:** drop files on the window and Ayna pastes them where you dropped them, by clicking there and pressing Ctrl+V. To bring files back, drag them out through the gate that appears beside the window and drop them in any folder, or press Ctrl+C there and Ctrl+V here.
- **Screenshot, recording and the last 30 seconds**, full screen and mini window with the same Ctrl+Alt shortcuts as the Mac: they act on the screen in front.
- **Switch key:** give any Remote Desktop or Windows screen its own key. The mouse stays on this PC until you press it, and the same key brings you back.

The target PC needs Remote Desktop turned on (Windows Pro, Enterprise or Server).

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Windows to Windows

Open another Windows PC on the same network the way you open the Mac. Windows Home works too, and the screen of the PC you are viewing stays on.

- **Share:** on that PC turn on *Settings → Sharing* (off by default) and read its 9-digit code.
- **Connect:** here, add it under *Settings → Computers*. It gets its own taskbar icon, window, size and mini window. If it has several monitors, the numbered screen button above the window moves to the next one. Monitors of the shared PC that are plugged in but switched off are left out while you are connected, so no window hides on a screen you cannot see; the layout comes back afterwards (you can turn this off in Settings). Some monitors claim to be on even when they are not: the button next to the numbered one keeps only the screen you are looking at, and brings the others back.
- **You stay in charge:** a new device shows the same 6-digit code on both screens. After that the shared PC asks every time, unless you tick *Trust this device*.
- **Always visible:** while someone is watching, a small pill at the top says who, and a tray icon by the clock ends the session. No pill, no session.
- **Lock it any time:** locking the shared PC or a UAC prompt pauses the picture and all input; the viewer is told why.
- **Sound, clipboard and files:** the PC's sound plays here, text and images copy both ways, and files you drop land in the Explorer folder under the pointer (or the desktop, or Downloads). To bring files back, drag them out of the window, or press Ctrl+C there and Ctrl+V here. Received files are never opened or overwritten, and the shared PC can switch this off.

Opening a Windows PC from the Mac is planned.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## One window for everything

<p align="center"><img src="assets/readme/ayarlar.png" width="860" alt="The Ayna window: this PC on one side of the mirror, the Mac on the other"></p>

- **Overview:** this PC on one side of the mirror, the Mac on the other. The line between them lights up while they are connected; your computers are one click below.
- **Scenes:** *Work*, *Smooth*, *Presentation* and *Quiet* change several settings at once. Click the same one again and your own settings come back. A scene never turns on the microphone, notifications or anything else private.
- **Just type:** typing anywhere in the window searches settings, tools and computers; Enter selects the first result, Enter again runs it. Tab, Enter and Ctrl+1–7 work everywhere.
- **Shortcuts** are drawn on a keyboard: lit keys work with Ctrl+Alt, and you can click them.
- **Dark, light** or like Windows.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Security

- Works only on your local network. No server, no account, no telemetry.
- Each session: ephemeral **ECDH P-256**, **HKDF-SHA256**, **AES-256-GCM** in each direction.
- First pairing is confirmed on both screens with a 6-digit code; afterwards devices prove who they are with the pairing key.
- Updates: every release carries a manifest signed with the project's RSA key; the apps refuse anything that doesn't match it, and never install an older version.

Protocol details are at the top of [`src/mac.rs`](src/mac.rs) and [`mac-agent/Sources/main.swift`](mac-agent/Sources/main.swift).

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Languages

Windows: Settings → General → Language (English, 中文, हिन्दी, Español, Français, Türkçe). The default follows the Windows display language. The Mac helper follows the macOS language.

Translations live in [`src/i18n_data.rs`](src/i18n_data.rs); a test fails if any interface text is missing a translation. Corrections are very welcome.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Build it yourself

```
cargo build --release
copy target\release\iphone-ayna.exe iPhoneAyna.exe
```

- **Windows app:** Rust + the `windows` crate. Video is decoded with GStreamer from the bundled `bin\uxplay` folder.
- **Mac helper:** Swift (`mac-agent/`); `build.sh` makes a universal app, `.zip` and `.dmg`.
- **Logo:** `tools/make_icon.py` draws `assets/logo.png`, `icon.ico` and `icon.res`.
- **Installer:** `installer/AynaMerkezi.iss` (Inno Setup 6).
- **CI:** every push to `main` builds both apps, tests the installer, signs the manifest and publishes `vN` ([`build.yml`](.github/workflows/build.yml)).

Logs: `%TEMP%\iPhoneAyna.log` on Windows. File names and paths keep the project's earlier name so installed copies keep updating.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Credits

Video decoding uses GStreamer from [leapbtw/uxplay-windows](https://github.com/leapbtw/uxplay-windows) (bundled as `bin\uxplay`, version 2.0.0.1736; UxPlay is GPL-3.0, see `bin\uxplay\LICENSE.rtf`).
