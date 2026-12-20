<p align="center">
  <a href="README.md"><img src="assets/readme/flags/gb.svg" width="30" alt="English" title="English"></a>&nbsp;
  <a href="README.zh.md"><img src="assets/readme/flags/cn.svg" width="30" alt="中文" title="中文"></a>&nbsp;
  <a href="README.hi.md"><img src="assets/readme/flags/in.svg" width="30" alt="हिन्दी" title="हिन्दी"></a>&nbsp;
  <a href="README.es.md"><img src="assets/readme/flags/es.svg" width="30" alt="Español" title="Español"></a>&nbsp;
  <a href="README.fr.md"><img src="assets/readme/flags/fr.svg" width="30" alt="Français" title="Français"></a>&nbsp;
  <a href="README.tr.md"><img src="assets/readme/flags/tr.svg" width="30" alt="Türkçe" title="Türkçe"></a>
</p>

<p align="center"><a href="https://knutolof06.github.io/ayna-merkezi/"><img src="assets/readme/hero.svg" width="100%" alt="Ayna：镜线之上是 Windows，倒影是 Mac"></a></p>

<h1 align="center">Ayna</h1>

<p align="center">
  <b>桌上的每一块屏幕，在 Windows 任务栏上一点即达。</b><br>
  像打开一个窗口一样查看和控制局域网中的 Mac，无需四处查找地址就能进入远程桌面电脑。
</p>

<p align="center">
  <a href="https://knutolof06.github.io/ayna-merkezi/"><b>网站</b></a> &nbsp;·&nbsp; <a href="https://youtu.be/WSmlyFI1zSM"><b>30 秒短片</b></a> &nbsp;·&nbsp; <a href="../../releases/latest/download/AynaMerkezi-Setup.exe"><b>下载 Windows 版</b></a> &nbsp;·&nbsp; <a href="../../releases/latest/download/AynaAjan.dmg"><b>Mac 助手</b></a>
</p>

<p align="center">
  <a href="../../releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/knutolof06/ayna-merkezi?label=download&color=ffe8ba&labelColor=0f1517"></a>
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-6aaeff?labelColor=0f1517">
  <img alt="macOS 13+" src="https://img.shields.io/badge/macOS-13%2B-ffb169?labelColor=0f1517">
  <img alt="语言" src="https://img.shields.io/badge/languages-6-d5dedf?labelColor=0f1517">
</p>

> **Ayna** 在土耳其语里是 *镜子* 的意思；在印地语和乌尔都语里，*āīnā*（आईना）也是同样的意思。一个小小的词，连起了我们六种语言中的两种。

<p align="center">
  <a href="https://youtu.be/WSmlyFI1zSM"><img src="assets/readme/film.webp" width="100%" alt="Windows 桌面：点击任务栏图标打开 Mac，把在 Windows 上复制的文字粘贴过去，再拖入一个文件"></a><br>
  <a href="https://youtu.be/WSmlyFI1zSM"><b>▶ 观看 30 秒有声短片（英文）</b></a>
</p>

## 功能

| | | |
|---|---|---|
| <img src="assets/readme/simge/mac.svg" width="40" alt=""> | **窗口里的 Mac** | Mac 的屏幕实时传到 Windows（H.264；4K 时使用 HEVC，约 100 fps）。鼠标、键盘、剪贴板、文件和声音都是双向的。Mac 上不需要远程桌面服务器，只需一个小小的菜单栏助手。 |
| <img src="assets/readme/simge/uzak.svg" width="40" alt=""> | **井井有条的远程桌面** | 你的 RDP 账户：在线状态用实时圆点显示，网络扫描替你找到电脑，支持 Wake-on-LAN。会话像 Mac 一样在 Ayna 自己的窗口里打开。每个账户的密码只保存在 Windows 凭据管理器中。 |
| <img src="assets/readme/simge/cubuk.svg" width="40" alt=""> | **常驻任务栏** | 每种连接都有自己的图标，位于每台显示器上“开始”按钮的左侧。点击打开，再点一次隐藏。 |
| <img src="assets/readme/simge/dil.svg" width="40" alt=""> | **六种语言** | English, 中文, हिन्दी, Español, Français, Türkçe。默认使用你的 Windows 语言。 |
| <img src="assets/readme/simge/sir.svg" width="40" alt=""> | **隐私从设计开始** | 仅限局域网，没有云端，不需要账户。每次会话都使用全新的密钥（ECDH P-256 + AES-256-GCM）；新设备需要在两边屏幕上确认。 |
| <img src="assets/readme/simge/yeni.svg" width="40" alt=""> | **自动更新** | 每个版本都经过签名；应用在替换自身之前会先校验签名。 |

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## 开始使用

1. **Windows：**从[最新版本](../../releases/latest)下载 **`AynaMerkezi-Setup.exe`** 并运行。不需要管理员权限。*（安装程序没有代码签名，SmartScreen 可能会发出警告：更多信息 → 仍要运行。）*
2. **Mac：**用同一版本中的 `AynaAjan.dmg` 安装 **Ayna**。在 系统设置 → 隐私与安全性 中允许 **录屏与系统录音** 和 **辅助功能**。菜单栏图标会显示这台 Mac 的 9 位代码。
3. **连接：**点击 Windows 任务栏上的 **Mac** 图标，输入代码，按 **连接**。第一次连接时，两边屏幕会显示相同的 6 位校验码：在两边都确认即可。之后它们会自己找到对方。

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Mac 窗口

<details open>
<summary><b>查看与控制</b></summary>

- 只有按下**连接**时才会连接。若要在启动时和打开窗口时自动连接，请在“功能”中打开*自动连接 Mac*。
- 在**显示器底部中央**、任务栏正上方打开；拖动大小滑块（右键点击 Mac 图标），窗口向上并向两侧放大，**到 100% 时铺满屏幕**。
- **全屏**（Ctrl+Alt+F），以及始终置顶的**迷你窗口**（Ctrl+Alt+K）。
- **画质：**标准（1080p）、2K、4K，以及可选的 **120 FPS** 模式。在 4K 下，只要这台电脑能解码 HEVC，Mac 就会自动切换到 HEVC（Apple M4 在 4K 下约可达到每秒 100 帧）。
- **一个指针：**Windows 光标零延迟地变成 Mac 光标的形状。会捕获鼠标的游戏（Minecraft 之类）得到原始的相对移动，视角可以自由转动。
- **按键像在 Windows 上一样：**Ctrl 相当于 Command，Alt 相当于 Option。在 Finder 中，Delete 移到废纸篓，Enter 打开，F2 重命名；在文本中，Home/End 和 Ctrl+←/→ 照常工作。
- **按键切换**（可选）：鼠标不会再不小心跑到 Mac 上。按一下 Right Ctrl 进入 Mac，再按一下（或按住 5 秒，由你选择）回来。
- **多台显示器：**一个窗口、每台显示器显示同一画面，或者每台显示器各作为一块独立的 Mac 显示屏。
</details>

<details>
<summary><b>在两台电脑之间传送</b></summary>

- **多台电脑：**最多四台电脑可同时连接 Mac。它们看到同一屏幕，共用鼠标和键盘；额外的 Mac 显示器同一时间只供一台电脑使用。
- **剪贴板**双向互通：文字、图片和复制的文件（一边 Ctrl+C，另一边 Ctrl+V）。
- 把文件**拖放**到 Mac 窗口，或者从窗口里拖出到 Windows。
- **声音：**Mac 的声音通过这台电脑播放；也可以选择让 Mac 自己的扬声器静音。
- **麦克风：**把这台电脑的麦克风传给 Mac（需要 [BlackHole](https://github.com/ExistentialAudio/BlackHole)）。
</details>

<details>
<summary><b>更多功能</b></summary>

- **应用启动器**（Ctrl+Alt+L）：打开 Mac 应用、命令、网址，并搜索 Mac 上的文件。
- **截图**（Ctrl+Alt+P）、**录屏**（Ctrl+Alt+R），内存中保留**最近 30 秒**（Ctrl+Alt+B）。
- **屏幕取字**（Ctrl+Alt+C）：框选任意区域即可复制其中的文字，无需联网。
- **剪贴板历史记录**（Ctrl+Alt+V）、**游戏模式**（Ctrl+Alt+O）。
- **电源：**睡眠、唤醒、锁定、重新启动、关机；定时睡眠；随这台电脑一起锁定和睡眠。
- **在独立窗口中显示单个 Mac 应用**（实验性），在 Windows 上显示 Mac 通知（实验性）。
</details>

| 快捷键 | 操作 |
|---|---|
| Ctrl+Alt+M | 显示 / 隐藏 Mac 窗口 |
| Ctrl+Alt+F | 全屏 |
| Ctrl+Alt+K | 迷你窗口 |
| Ctrl+Alt+P | 截图 |
| Ctrl+Alt+R | 开始 / 停止录屏 |
| Ctrl+Alt+L | 应用启动器和文件搜索 |
| Ctrl+Alt+B | 保存最近 30 秒 |
| Ctrl+Alt+C | 从屏幕复制文字 |
| Ctrl+Alt+V | 剪贴板历史记录 |
| Ctrl+Alt+O | 游戏模式 |

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## 远程桌面

**远程桌面** 图标会打开你的 RDP 电脑列表。

- **添加**账户：电脑的名称或地址、用户名，以及（愿意的话）密码。同一台电脑上的多个账户彼此独立：每个密码只为该账户保存在 Windows 凭据管理器中，绝不会写入 Ayna 的设置、文件或日志。
- **扫描网络：**Ayna 会在你的局域网中寻找在远程桌面端口上有响应的电脑，并提议把它们加进来。
- **实时状态：**电脑有响应时显示绿点，没有响应时显示灰点。
- **唤醒：**Ayna 只要见过某台电脑在线，就会记住它的网络地址，之后可以用 Wake-on-LAN 唤醒它。
- **连接：**会话在 Ayna 自己的窗口中打开，像 Mac 窗口一样位于屏幕底部中央，并遵循同一个大小设置。三个圆形按钮（隐藏、全屏、关闭）隐藏在窗口右上角外侧：指针靠近时，它们会像被手电筒照亮一样显现。全屏时则在屏幕内显现。右键单击帐户图标会打开与 Mac 相同的面板：大小、声音、全屏、迷你窗口。Windows 自带的远程桌面窗口仍作为备用。
- **画面随您调整：**同一面板中有*显示与功能*：适应窗口或最高 4K 的固定分辨率、缩放、颜色深度、连接速度、声音播放位置、麦克风和剪贴板。有多个显示器时，可在每个显示器上复制相同屏幕，或将远程桌面铺满所有显示器。
- **文件：**将文件拖放到窗口上，Ayna 会在您放下的位置单击并按 Ctrl+V 进行粘贴。要取回文件，请将其拖过窗口旁出现的入口并放到任意文件夹，或在远程按 Ctrl+C，在本机按 Ctrl+V。
- **截图、录制和最近 30 秒**，以及全屏和迷你窗口：使用与 Mac 相同的 Ctrl+Alt 快捷键，作用于最前面的屏幕。
- **切换键：**可为每个远程桌面或 Windows 屏幕指定按键。按下之前鼠标留在本机，再按同一个键即可返回。

目标电脑需要开启远程桌面（Windows 专业版、企业版或 Server）。

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## 从 Windows 到 Windows

像打开 Mac 一样打开同一网络中的另一台 Windows 电脑。Windows 家庭版同样可用，被查看电脑的屏幕保持开启。

- **共享：**在那台电脑上打开*设置 → 共享*（默认关闭），查看 9 位代码。
- **连接：**在本机的*设置 → 电脑*中添加。它会有自己的任务栏图标、窗口、大小和迷你窗口。如果它有多个显示器，窗口上方带编号的屏幕按钮会切换到下一个。连接期间，共享电脑上已接入但关闭的显示器会被停用，窗口不会藏在您看不到的屏幕上；之后会恢复原来的布局（可在设置中关闭）。有些显示器关闭后仍报告为开启：编号按钮旁边的按钮只保留您正在看的屏幕，再按一次恢复其他屏幕。
- **由您决定：**新设备会在两个屏幕上显示相同的 6 位代码。之后共享电脑每次都会询问，除非您勾选信任该设备。
- **始终可见：**有人查看时，顶部的小标签会显示是谁，时钟旁的图标可结束会话。没有标签就没有会话。
- **随时锁定：**锁定共享电脑或出现 UAC 提示时，画面和输入都会暂停，并向查看者说明原因。
- **声音、剪贴板和文件：**那台电脑的声音在本机播放，文本和图片可双向复制，拖放的文件会进入指针下方的资源管理器文件夹（否则进入桌面或“下载”）。要取回文件，请将其拖出窗口，或在那边按 Ctrl+C，在这边按 Ctrl+V。收到的文件不会被打开，也不会覆盖现有文件；共享电脑可以关闭此功能。

计划支持从 Mac 打开 Windows 电脑。

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## 一个窗口搞定一切

<p align="center"><img src="assets/readme/ayarlar.png" width="860" alt="Ayna 窗口：镜子一边是这台电脑，另一边是 Mac"></p>

- **概览：**镜子一边是这台电脑，另一边是 Mac。连接时中间的线会亮起；您的电脑就在下方，一点即达。
- **场景：***工作*、*流畅*、*演示*和*安静*会一次更改多项设置。再点一次同一个场景，就会恢复您自己的设置。任何场景都不会打开麦克风、通知或其他涉及隐私的功能。
- **直接输入：**在窗口中打字即可搜索设置、工具和电脑；按 Enter 选中第一个结果，再按一次即可运行。Tab、Enter 和 Ctrl+1–7 处处可用。
- **快捷键**画在一个键盘上：亮起的键与 Ctrl+Alt 一起使用，也可以直接点击。
- **深色、浅色**或跟随 Windows。

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## 安全

- 只在你的局域网内工作。没有服务器，没有账户，没有遥测。
- 每次会话：临时 **ECDH P-256**、**HKDF-SHA256**，每个方向各自使用 **AES-256-GCM**。
- 首次配对需要在两边屏幕上用 6 位代码确认；之后设备用配对密钥证明自己的身份。
- 更新：每个版本都附带一份用本项目 RSA 密钥签名的清单（manifest）；应用会拒绝任何与之不符的内容，也绝不会安装更旧的版本。

协议细节写在 [`src/mac.rs`](src/mac.rs) 和 [`mac-agent/Sources/main.swift`](mac-agent/Sources/main.swift) 的开头。

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## 语言

Windows：设置 → 常规 → 语言（English, 中文, हिन्दी, Español, Français, Türkçe）。默认跟随 Windows 显示语言。Mac 助手跟随 macOS 的语言。

翻译放在 [`src/i18n_data.rs`](src/i18n_data.rs) 中；只要有任何界面文字缺少翻译，测试就会失败。非常欢迎指正。

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## 自己构建

```
cargo build --release
copy target\release\iphone-ayna.exe iPhoneAyna.exe
```

- **Windows 应用：**Rust + `windows` crate。视频由随附的 `bin\uxplay` 文件夹中的 GStreamer 解码。
- **Mac 助手：**Swift（`mac-agent/`）；`build.sh` 会生成通用（universal）应用、`.zip` 和 `.dmg`。
- **标志：**`tools/make_icon.py` 绘制 `assets/logo.png`、`icon.ico` 和 `icon.res`。
- **安装程序：**`installer/AynaMerkezi.iss`（Inno Setup 6）。
- **CI：**每次推送到 `main` 都会构建两个应用、测试安装程序、为清单签名并发布 `vN`（[`build.yml`](.github/workflows/build.yml)）。

日志：Windows 上为 `%TEMP%\iPhoneAyna.log`。文件名和路径沿用了项目早先的名字，这样已安装的副本才能继续更新。

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## 致谢

视频解码使用来自 [leapbtw/uxplay-windows](https://github.com/leapbtw/uxplay-windows) 的 GStreamer（以 `bin\uxplay` 形式随附，版本 2.0.0.1736；UxPlay 采用 GPL-3.0 许可，见 `bin\uxplay\LICENSE.rtf`）。
