<p align="center">
  <a href="README.md"><img src="assets/readme/flags/gb.svg" width="30" alt="English" title="English"></a>&nbsp;
  <a href="README.zh.md"><img src="assets/readme/flags/cn.svg" width="30" alt="中文" title="中文"></a>&nbsp;
  <a href="README.hi.md"><img src="assets/readme/flags/in.svg" width="30" alt="हिन्दी" title="हिन्दी"></a>&nbsp;
  <a href="README.es.md"><img src="assets/readme/flags/es.svg" width="30" alt="Español" title="Español"></a>&nbsp;
  <a href="README.fr.md"><img src="assets/readme/flags/fr.svg" width="30" alt="Français" title="Français"></a>&nbsp;
  <a href="README.tr.md"><img src="assets/readme/flags/tr.svg" width="30" alt="Türkçe" title="Türkçe"></a>
</p>

<p align="center"><a href="https://knutolof06.github.io/ayna-merkezi/"><img src="assets/readme/hero.svg" width="100%" alt="Ayna: Windows sobre la línea del espejo, su reflejo es el Mac"></a></p>

<h1 align="center">Ayna</h1>

<p align="center">
  <b>Cada pantalla de su escritorio, a un clic desde la barra de tareas de Windows.</b><br>
  Vea y controle un Mac de su red como si fuera una ventana, y entre en los PC con Escritorio remoto sin buscar direcciones.
</p>

<p align="center">
  <a href="https://knutolof06.github.io/ayna-merkezi/"><b>Sitio web</b></a> &nbsp;·&nbsp; <a href="https://youtu.be/WSmlyFI1zSM"><b>Vídeo de 30 segundos</b></a> &nbsp;·&nbsp; <a href="../../releases/latest/download/AynaMerkezi-Setup.exe"><b>Descargar para Windows</b></a> &nbsp;·&nbsp; <a href="../../releases/latest/download/AynaAjan.dmg"><b>Ayudante para Mac</b></a>
</p>

<p align="center">
  <a href="../../releases/latest"><img alt="Última versión" src="https://img.shields.io/github/v/release/knutolof06/ayna-merkezi?label=download&color=ffe8ba&labelColor=0f1517"></a>
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-6aaeff?labelColor=0f1517">
  <img alt="macOS 13+" src="https://img.shields.io/badge/macOS-13%2B-ffb169?labelColor=0f1517">
  <img alt="Idiomas" src="https://img.shields.io/badge/languages-6-d5dedf?labelColor=0f1517">
</p>

> **Ayna** significa *espejo* en turco, y *āīnā* (आईना) significa lo mismo en hindi y en urdu. Una palabra pequeña, compartida por dos de nuestros seis idiomas.

<p align="center">
  <a href="https://youtu.be/WSmlyFI1zSM"><img src="assets/readme/film.webp" width="100%" alt="Un escritorio de Windows: el icono de la barra de tareas abre el Mac, se pega allí un texto copiado en Windows y se suelta un archivo"></a><br>
  <a href="https://youtu.be/WSmlyFI1zSM"><b>▶ Vea el vídeo de 30 segundos con sonido (en inglés)</b></a>
</p>

## Qué hace

| | | |
|---|---|---|
| <img src="assets/readme/simge/mac.svg" width="40" alt=""> | **El Mac en una ventana** | La pantalla de su Mac llega a Windows en tiempo real (H.264, o HEVC en 4K para unos 100 fps). Ratón, teclado, portapapeles, archivos y sonido van en los dos sentidos. No hace falta ningún servidor de escritorio remoto en el Mac, solo un pequeño asistente en la barra de menús. |
| <img src="assets/readme/simge/uzak.svg" width="40" alt=""> | **Escritorio remoto, ordenado** | Sus cuentas RDP con un punto que indica en directo si están en línea, un escaneo de red que encuentra los equipos por usted y Wake-on-LAN. Las sesiones se abren en la propia ventana de Ayna, igual que el Mac. Cada cuenta guarda su propia contraseña en el Administrador de credenciales de Windows. |
| <img src="assets/readme/simge/cubuk.svg" width="40" alt=""> | **Vive en la barra de tareas** | Cada tipo de conexión tiene su propio icono a la izquierda de Inicio, en cada monitor. Un clic para abrir, otro para ocultar. |
| <img src="assets/readme/simge/dil.svg" width="40" alt=""> | **Seis idiomas** | English, 中文, हिन्दी, Español, Français, Türkçe. Por defecto usa el idioma de Windows. |
| <img src="assets/readme/simge/sir.svg" width="40" alt=""> | **Privado desde el diseño** | Solo red local: sin nube y sin cuenta. Cada sesión usa claves nuevas (ECDH P-256 + AES-256-GCM); los dispositivos nuevos se aprueban en las dos pantallas. |
| <img src="assets/readme/simge/yeni.svg" width="40" alt=""> | **Se actualiza solo** | Cada versión va firmada; las aplicaciones comprueban la firma antes de reemplazarse. |

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Primeros pasos

1. **Windows:** descargue **`AynaMerkezi-Setup.exe`** de la [última versión](../../releases/latest) y ejecútelo. No necesita permisos de administrador. *(SmartScreen puede mostrar un aviso porque el instalador no tiene firma de código: Más información → Ejecutar de todas formas.)*
2. **Mac:** instale **Ayna** con `AynaAjan.dmg` de la misma versión. En Ajustes del Sistema → Privacidad y seguridad, permita **Grabación de pantalla** y **Accesibilidad**. El icono de la barra de menús muestra el código de 9 dígitos del Mac.
3. **Conectar:** haga clic en el icono **Mac** de la barra de tareas de Windows, escriba el código y pulse **Conectar**. La primera vez, las dos pantallas muestran el mismo código de verificación de 6 dígitos: apruébelo en ambos lados. Después se encuentran solos.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## La ventana del Mac

<details open>
<summary><b>Ver y controlar</b></summary>

- Solo se conecta cuando pulsa **Conectar**. Para que lo haga al iniciar y al abrir la ventana, active *Conectar al Mac automáticamente* en Funciones.
- Se abre en la **parte inferior central del monitor**, justo encima de la barra de tareas; arrastre el control de tamaño (clic derecho en el icono del Mac) y crece hacia arriba y hacia los dos lados hasta **llenar la pantalla al 100 %**.
- **Pantalla completa** (Ctrl+Alt+F) y una **miniventana** que se mantiene encima (Ctrl+Alt+K).
- **Calidad de imagen:** Normal (1080p), 2K, 4K y un modo opcional de **120 FPS**. En 4K el Mac pasa a HEVC automáticamente cuando este PC puede decodificarlo (un Apple M4 llega a unos 100 fotogramas por segundo en 4K).
- **Un solo puntero:** el cursor de Windows toma la forma del cursor del Mac sin ningún retraso. Los juegos que capturan el ratón (Minecraft y compañía) reciben el movimiento relativo en bruto, así que la cámara gira con libertad.
- **Las teclas se comportan como en Windows:** Ctrl hace de Command y Alt de Option. En Finder, Delete mueve a la Papelera, Enter abre y F2 cambia el nombre; en el texto, Home/End y Ctrl+←/→ funcionan como espera.
- **Cambio con una tecla** (opcional): el ratón ya no se escapa al Mac por accidente. Pulse Right Ctrl una vez para ir al Mac y otra vez (o manténgala 5 s, como prefiera) para volver.
- **Varios monitores:** una sola ventana, la misma pantalla en cada monitor, o cada monitor como una pantalla independiente del Mac.
</details>

<details>
<summary><b>Pasar cosas de uno a otro</b></summary>

- **Más de un PC:** hasta cuatro PC pueden conectarse al Mac a la vez. Ven la misma pantalla y comparten ratón y teclado; las pantallas adicionales del Mac las usa un PC cada vez.
- **Portapapeles** en los dos sentidos: texto, imágenes y archivos copiados (Ctrl+C en un lado, Ctrl+V en el otro).
- **Arrastre y suelte** archivos sobre la ventana del Mac, o arrástrelos desde ella a Windows.
- **Sonido:** el Mac suena a través de este PC; si quiere, puede silenciar el altavoz del propio Mac.
- **Micrófono:** envíe el micrófono de este PC al Mac (necesita [BlackHole](https://github.com/ExistentialAudio/BlackHole)).
</details>

<details>
<summary><b>Extras</b></summary>

- **Lanzador de aplicaciones** (Ctrl+Alt+L): abra aplicaciones del Mac, comandos y direcciones web, y busque archivos del Mac.
- **Captura de pantalla** (Ctrl+Alt+P), **grabación** (Ctrl+Alt+R) y los **últimos 30 segundos** guardados en memoria (Ctrl+Alt+B).
- **Texto de la pantalla** (Ctrl+Alt+C): seleccione cualquier zona para copiar su texto, sin conexión.
- **Historial del Portapapeles** (Ctrl+Alt+V), **modo juego** (Ctrl+Alt+O).
- **Energía:** suspender, activar, bloquear, reiniciar, apagar; suspensión programada; bloqueo y suspensión a la vez que este PC.
- **Una aplicación del Mac en su propia ventana** (experimental), notificaciones del Mac en Windows (experimental).
</details>

| Atajo | Acción |
|---|---|
| Ctrl+Alt+M | Mostrar / ocultar la ventana del Mac |
| Ctrl+Alt+F | Pantalla completa |
| Ctrl+Alt+K | Miniventana |
| Ctrl+Alt+P | Captura de pantalla |
| Ctrl+Alt+R | Iniciar / detener la grabación |
| Ctrl+Alt+L | Lanzador de aplicaciones y búsqueda de archivos |
| Ctrl+Alt+B | Guardar los últimos 30 segundos |
| Ctrl+Alt+C | Copiar texto de la pantalla |
| Ctrl+Alt+V | Historial del Portapapeles |
| Ctrl+Alt+O | Modo juego |

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Escritorio remoto

El icono de **Escritorio remoto** abre una lista de sus equipos RDP.

- **Agregue** una cuenta: el nombre o la dirección de un PC, un nombre de usuario y, si quiere, su contraseña. Varias cuentas del mismo PC se mantienen separadas: cada contraseña se guarda solo para esa cuenta, en el Administrador de credenciales de Windows, nunca en los ajustes, los archivos ni el registro de Ayna.
- **Escanear la red:** Ayna busca en su red local equipos que respondan en el puerto de Escritorio remoto y le propone agregarlos.
- **Estado en directo:** un punto verde cuando un equipo responde, gris cuando no.
- **Despertarlo:** en cuanto Ayna ha visto un equipo en línea, recuerda su dirección de red y puede despertarlo con Wake-on-LAN.
- **Conéctese:** la sesión se abre en la propia ventana de Ayna, en la parte inferior central de la pantalla como la ventana del Mac, y sigue el mismo ajuste de tamaño. Tres botones redondos (ocultar, pantalla completa, cerrar) esperan invisibles justo fuera de su esquina superior derecha: al acercar el puntero se iluminan como con una linterna. En pantalla completa se iluminan dentro. Con clic derecho en el icono de la cuenta se abre el mismo panel que el del Mac: tamaño, sonido, pantalla completa y miniventana. La ventana de Escritorio remoto de Windows sigue ahí como respaldo.
- **La imagen a su gusto:** el mismo panel incluye *Pantalla y funciones*: ajustar a la ventana o una resolución fija de hasta 4K, escala, profundidad de color, velocidad de conexión, dónde suena el audio, micrófono y portapapeles. Con varios monitores, duplique la misma pantalla en cada uno o extienda el escritorio remoto por todos.
- **Archivos:** suelte archivos en la ventana y Ayna los pega donde los soltó, haciendo clic allí y pulsando Ctrl+V. Para traer archivos, páselos por la puerta que aparece junto a la ventana y suéltelos en cualquier carpeta, o pulse Ctrl+C allí y Ctrl+V aquí.
- **Captura, grabación y los últimos 30 segundos**, pantalla completa y miniventana con los mismos atajos Ctrl+Alt que el Mac: actúan sobre la pantalla que está delante.
- **Tecla de cambio:** asigne una tecla a cada pantalla de Escritorio remoto o de Windows. El ratón se queda en este PC hasta que la pulse, y la misma tecla le trae de vuelta.

El PC de destino necesita tener activado Escritorio remoto (Windows Pro, Enterprise o Server).

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## De Windows a Windows

Abra otro PC con Windows de la misma red igual que abre el Mac. También sirve Windows Home, y la pantalla del PC que está viendo sigue encendida.

- **Comparta:** en ese PC active *Configuración → Compartir* (desactivado de serie) y lea su código de 9 cifras.
- **Conéctese:** aquí, añádalo en *Configuración → Ordenadores*. Tendrá su propio icono en la barra de tareas, ventana, tamaño y miniventana. Si tiene varios monitores, el botón de pantalla numerado sobre la ventana pasa al siguiente. Los monitores conectados pero apagados del PC compartido se omiten mientras está conectado, así ninguna ventana queda en una pantalla que no puede ver; después vuelve la disposición anterior (se puede desactivar en la configuración). Algunos monitores dicen estar encendidos aunque no lo estén: el botón junto al numerado deja solo la pantalla que está viendo y, al pulsarlo otra vez, recupera las demás.
- **Usted decide:** un dispositivo nuevo muestra el mismo código de 6 cifras en ambas pantallas. Después, el PC compartido pregunta cada vez, salvo que marque que confía en ese dispositivo.
- **Siempre a la vista:** mientras alguien mira, un pequeño indicador arriba dice quién es y un icono junto al reloj termina la sesión. Sin indicador no hay sesión.
- **Bloquéelo cuando quiera:** al bloquear el PC compartido o al aparecer un aviso de UAC se detienen la imagen y la entrada, y se explica el motivo a quien mira.
- **Sonido, portapapeles y archivos:** el sonido de ese PC suena aquí, el texto y las imágenes se copian en ambos sentidos y los archivos que suelte van a la carpeta del Explorador bajo el puntero (o al escritorio, o a Descargas). Para traer archivos, arrástrelos fuera de la ventana o pulse Ctrl+C allí y Ctrl+V aquí. Los archivos recibidos nunca se abren ni sobrescriben otros, y el PC compartido puede desactivarlo.

Abrir un PC con Windows desde el Mac está previsto.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Todo en una ventana

<p align="center"><img src="assets/readme/ayarlar.png" width="860" alt="La ventana de Ayna: este PC a un lado del espejo, el Mac al otro"></p>

- **Resumen:** este PC a un lado del espejo y el Mac al otro. La línea que los separa se ilumina mientras están conectados; sus ordenadores están justo debajo, a un clic.
- **Escenas:** *Trabajo*, *Fluido*, *Presentación* y *Silencio* cambian varios ajustes a la vez. Pulse la misma otra vez y vuelven los suyos. Ninguna escena activa el micrófono, las notificaciones ni nada privado.
- **Solo escriba:** al escribir en la ventana se buscan ajustes, herramientas y ordenadores; Intro selecciona el primer resultado y otra vez Intro lo ejecuta. Tab, Intro y Ctrl+1–7 funcionan en todas partes.
- **Los atajos** aparecen sobre un teclado: las teclas iluminadas funcionan con Ctrl+Alt y también se pueden pulsar con el ratón.
- **Oscuro, claro** o como Windows.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Seguridad

- Funciona solo en su red local. Sin servidor, sin cuenta, sin telemetría.
- En cada sesión: **ECDH P-256** efímero, **HKDF-SHA256** y **AES-256-GCM** en cada dirección.
- El primer emparejamiento se confirma en las dos pantallas con un código de 6 dígitos; después, los dispositivos demuestran quiénes son con la clave de emparejamiento.
- Actualizaciones: cada versión incluye un manifiesto firmado con la clave RSA del proyecto; las aplicaciones rechazan todo lo que no coincida con él y nunca instalan una versión más antigua.

Los detalles del protocolo están al principio de [`src/mac.rs`](src/mac.rs) y de [`mac-agent/Sources/main.swift`](mac-agent/Sources/main.swift).

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Idiomas

Windows: Configuración → General → Idioma (English, 中文, हिन्दी, Español, Français, Türkçe). Por defecto sigue el idioma de visualización de Windows. El asistente del Mac sigue el idioma de macOS.

Las traducciones están en [`src/i18n_data.rs`](src/i18n_data.rs); una prueba falla si a algún texto de la interfaz le falta la traducción. Las correcciones son muy bienvenidas.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Compílelo usted mismo

```
cargo build --release
copy target\release\iphone-ayna.exe iPhoneAyna.exe
```

- **Aplicación de Windows:** Rust + el crate `windows`. El vídeo se decodifica con GStreamer desde la carpeta incluida `bin\uxplay`.
- **Asistente del Mac:** Swift (`mac-agent/`); `build.sh` genera una aplicación universal, un `.zip` y un `.dmg`.
- **Logotipo:** `tools/make_icon.py` dibuja `assets/logo.png`, `icon.ico` e `icon.res`.
- **Instalador:** `installer/AynaMerkezi.iss` (Inno Setup 6).
- **CI:** cada push a `main` compila las dos aplicaciones, prueba el instalador, firma el manifiesto y publica `vN` ([`build.yml`](.github/workflows/build.yml)).

Registros: `%TEMP%\iPhoneAyna.log` en Windows. Los nombres de archivo y las rutas conservan el nombre anterior del proyecto para que las copias instaladas sigan actualizándose.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Créditos

La decodificación de vídeo usa GStreamer de [leapbtw/uxplay-windows](https://github.com/leapbtw/uxplay-windows) (incluido como `bin\uxplay`, versión 2.0.0.1736; UxPlay es GPL-3.0, consulte `bin\uxplay\LICENSE.rtf`).
