<p align="center">
  <a href="README.md"><img src="assets/readme/flags/gb.svg" width="30" alt="English" title="English"></a>&nbsp;
  <a href="README.zh.md"><img src="assets/readme/flags/cn.svg" width="30" alt="中文" title="中文"></a>&nbsp;
  <a href="README.hi.md"><img src="assets/readme/flags/in.svg" width="30" alt="हिन्दी" title="हिन्दी"></a>&nbsp;
  <a href="README.es.md"><img src="assets/readme/flags/es.svg" width="30" alt="Español" title="Español"></a>&nbsp;
  <a href="README.fr.md"><img src="assets/readme/flags/fr.svg" width="30" alt="Français" title="Français"></a>&nbsp;
  <a href="README.tr.md"><img src="assets/readme/flags/tr.svg" width="30" alt="Türkçe" title="Türkçe"></a>
</p>

<p align="center"><a href="https://knutolof06.github.io/ayna-merkezi/"><img src="assets/readme/hero.svg" width="100%" alt="Ayna : Windows au-dessus de la ligne du miroir, son reflet est le Mac"></a></p>

<h1 align="center">Ayna</h1>

<p align="center">
  <b>Chaque écran de votre bureau, à un clic depuis la barre des tâches Windows.</b><br>
  Voyez et contrôlez un Mac de votre réseau comme s'il s'agissait d'une fenêtre, et ouvrez vos PC en Bureau à distance sans chercher leurs adresses.
</p>

<p align="center">
  <a href="https://knutolof06.github.io/ayna-merkezi/"><b>Site web</b></a> &nbsp;·&nbsp; <a href="https://youtu.be/WSmlyFI1zSM"><b>Film de 30 secondes</b></a> &nbsp;·&nbsp; <a href="../../releases/latest/download/AynaMerkezi-Setup.exe"><b>Télécharger pour Windows</b></a> &nbsp;·&nbsp; <a href="../../releases/latest/download/AynaAjan.dmg"><b>Assistant Mac</b></a>
</p>

<p align="center">
  <a href="../../releases/latest"><img alt="Dernière version" src="https://img.shields.io/github/v/release/knutolof06/ayna-merkezi?label=download&color=ffe8ba&labelColor=0f1517"></a>
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-6aaeff?labelColor=0f1517">
  <img alt="macOS 13+" src="https://img.shields.io/badge/macOS-13%2B-ffb169?labelColor=0f1517">
  <img alt="Langues" src="https://img.shields.io/badge/languages-6-d5dedf?labelColor=0f1517">
</p>

> **Ayna** veut dire *miroir* en turc, et *āīnā* (आईना) veut dire la même chose en hindi et en ourdou. Un petit mot, partagé par deux de nos six langues.

<p align="center">
  <a href="https://youtu.be/WSmlyFI1zSM"><img src="assets/readme/film.webp" width="100%" alt="Un bureau Windows : l'icône de la barre des tâches ouvre le Mac, un texte copié sous Windows y est collé et un fichier y est déposé"></a><br>
  <a href="https://youtu.be/WSmlyFI1zSM"><b>▶ Regardez le film de 30 secondes avec le son (en anglais)</b></a>
</p>

## Ce qu'il fait

| | | |
|---|---|---|
| <img src="assets/readme/simge/mac.svg" width="40" alt=""> | **Le Mac dans une fenêtre** | L'écran de votre Mac arrive sur Windows en temps réel (H.264, ou HEVC en 4K pour environ 100 fps). Souris, clavier, presse-papiers, fichiers et son passent dans les deux sens. Aucun serveur de bureau à distance sur le Mac, juste un petit assistant dans la barre des menus. |
| <img src="assets/readme/simge/uzak.svg" width="40" alt=""> | **Le Bureau à distance, bien rangé** | Vos comptes RDP avec un point qui indique en direct si les machines sont en ligne, une analyse du réseau qui les trouve pour vous et le Wake-on-LAN. Les sessions s'ouvrent dans la fenêtre d'Ayna, comme le Mac. Chaque compte garde son propre mot de passe dans le Gestionnaire d'identification de Windows. |
| <img src="assets/readme/simge/cubuk.svg" width="40" alt=""> | **Il vit dans la barre des tâches** | Chaque type de connexion a sa propre icône à gauche du bouton Démarrer, sur chaque écran. Un clic pour ouvrir, un autre pour masquer. |
| <img src="assets/readme/simge/dil.svg" width="40" alt=""> | **Six langues** | English, 中文, हिन्दी, Español, Français, Türkçe. Il prend par défaut la langue de Windows. |
| <img src="assets/readme/simge/sir.svg" width="40" alt=""> | **Privé par conception** | Réseau local uniquement : pas de cloud, pas de compte. Chaque session utilise des clés neuves (ECDH P-256 + AES-256-GCM) ; les nouveaux appareils sont approuvés sur les deux écrans. |
| <img src="assets/readme/simge/yeni.svg" width="40" alt=""> | **Il se met à jour tout seul** | Chaque version est signée ; les applications vérifient la signature avant de se remplacer. |

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Pour commencer

1. **Windows :** téléchargez **`AynaMerkezi-Setup.exe`** depuis la [dernière version](../../releases/latest) et lancez-le. Aucun droit administrateur n'est nécessaire. *(SmartScreen peut afficher un avertissement, car l'installateur n'a pas de signature de code : Informations complémentaires → Exécuter quand même.)*
2. **Mac :** installez **Ayna** à partir de `AynaAjan.dmg`, dans la même version. Dans Réglages Système → Confidentialité et sécurité, autorisez **Enregistrement de l'écran** et **Accessibilité**. L'icône de la barre des menus affiche le code à 9 chiffres du Mac.
3. **Connexion :** cliquez sur l'icône **Mac** de la barre des tâches Windows, saisissez le code, appuyez sur **Connecter**. La première fois, les deux écrans affichent le même code de vérification à 6 chiffres : approuvez-le des deux côtés. Ensuite, ils se retrouvent tout seuls.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## La fenêtre du Mac

<details open>
<summary><b>Voir et contrôler</b></summary>

- La connexion ne se fait que lorsque vous appuyez sur **Connecter**. Pour qu'elle se fasse au démarrage et à l'ouverture de la fenêtre, activez *Se connecter au Mac automatiquement* dans les fonctionnalités.
- Elle s'ouvre en **bas au milieu de l'écran**, juste au-dessus de la barre des tâches ; faites glisser le curseur de taille (clic droit sur l'icône du Mac) : elle grandit vers le haut et des deux côtés jusqu'à **remplir l'écran à 100 %**.
- **Plein écran** (Ctrl+Alt+F) et une **mini-fenêtre** qui reste au premier plan (Ctrl+Alt+K).
- **Qualité d'image :** Normal (1080p), 2K, 4K, et un mode **120 FPS** en option. En 4K, le Mac passe automatiquement au HEVC quand ce PC sait le décoder (un Apple M4 atteint environ 100 images par seconde en 4K).
- **Un seul pointeur :** le curseur Windows prend la forme du curseur du Mac, sans aucun décalage. Les jeux qui capturent la souris (Minecraft et consorts) reçoivent le mouvement relatif brut, la caméra tourne donc librement.
- **Les touches comme sous Windows :** Ctrl fait office de Command, Alt d'Option. Dans le Finder, Delete place dans la Corbeille, Enter ouvre, F2 renomme ; dans le texte, Home/End et Ctrl+←/→ fonctionnent comme prévu.
- **Bascule au clavier** (en option) : la souris ne part plus sur le Mac par accident. Appuyez une fois sur Right Ctrl pour passer au Mac, encore une fois (ou maintenez 5 s, au choix) pour revenir.
- **Plusieurs écrans :** une seule fenêtre, le même écran sur chaque moniteur, ou chaque moniteur comme un écran distinct du Mac.
</details>

<details>
<summary><b>Faire passer des choses de l'un à l'autre</b></summary>

- **Plusieurs PC :** jusqu'à quatre PC peuvent se connecter au Mac en même temps. Ils voient le même écran et partagent souris et clavier ; les écrans Mac supplémentaires servent à un PC à la fois.
- **Presse-papiers** dans les deux sens : texte, images et fichiers copiés (Ctrl+C d'un côté, Ctrl+V de l'autre).
- **Glissez-déposez** des fichiers sur la fenêtre du Mac, ou faites-les glisser hors de la fenêtre vers Windows.
- **Son :** le Mac joue à travers ce PC ; vous pouvez couper le haut-parleur du Mac lui-même.
- **Micro :** envoyez le micro de ce PC au Mac (nécessite [BlackHole](https://github.com/ExistentialAudio/BlackHole)).
</details>

<details>
<summary><b>En plus</b></summary>

- **Lanceur d'applications** (Ctrl+Alt+L) : ouvrez des applications Mac, des commandes, des adresses web, et cherchez dans les fichiers du Mac.
- **Capture d'écran** (Ctrl+Alt+P), **enregistrement** (Ctrl+Alt+R), les **30 dernières secondes** gardées en mémoire (Ctrl+Alt+B).
- **Texte à l'écran** (Ctrl+Alt+C) : sélectionnez n'importe quelle zone pour en copier le texte, hors ligne.
- **Historique du Presse-papiers** (Ctrl+Alt+V), **mode jeu** (Ctrl+Alt+O).
- **Alimentation :** suspendre, réveiller, verrouiller, redémarrer, éteindre ; suspension programmée ; verrouillage et suspension en même temps que ce PC.
- **Une application Mac dans sa propre fenêtre** (expérimental), notifications du Mac sous Windows (expérimental).
</details>

| Raccourci | Action |
|---|---|
| Ctrl+Alt+M | Afficher / masquer la fenêtre du Mac |
| Ctrl+Alt+F | Plein écran |
| Ctrl+Alt+K | Mini-fenêtre |
| Ctrl+Alt+P | Capture d'écran |
| Ctrl+Alt+R | Démarrer / arrêter l'enregistrement |
| Ctrl+Alt+L | Lanceur d'applications et recherche de fichiers |
| Ctrl+Alt+B | Enregistrer les 30 dernières secondes |
| Ctrl+Alt+C | Copier le texte de l'écran |
| Ctrl+Alt+V | Historique du Presse-papiers |
| Ctrl+Alt+O | Mode jeu |

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Bureau à distance

L'icône **Bureau à distance** ouvre la liste de vos machines RDP.

- **Ajoutez** un compte : le nom ou l'adresse d'un PC, un nom d'utilisateur et, si vous voulez, son mot de passe. Plusieurs comptes sur le même PC restent distincts : chaque mot de passe est enregistré pour ce compte seulement, dans le Gestionnaire d'identification de Windows, jamais dans les réglages, les fichiers ni le journal d'Ayna.
- **Analyser le réseau :** Ayna cherche dans votre réseau local les machines qui répondent sur le port Bureau à distance et vous propose de les ajouter.
- **État en direct :** un point vert quand une machine répond, gris quand elle ne répond pas.
- **La réveiller :** dès qu'Ayna a vu une machine en ligne, il retient son adresse réseau et peut la réveiller par Wake-on-LAN.
- **Connectez-vous :** la session s'ouvre dans la fenêtre d'Ayna, en bas au milieu de l'écran comme la fenêtre du Mac, et suit le même réglage de taille. Trois boutons ronds (masquer, plein écran, fermer) attendent, invisibles, juste à l'extérieur de son coin supérieur droit : approchez le pointeur et il les éclaire comme une lampe de poche. En plein écran, ils s'éclairent à l'intérieur. Un clic droit sur l'icône du compte ouvre le même panneau que celui du Mac : taille, son, plein écran, mini-fenêtre. La fenêtre Bureau à distance de Windows reste là en secours.
- **L'image comme vous voulez :** le même panneau propose *Affichage et fonctions* : adapter à la fenêtre ou une résolution fixe jusqu'à la 4K, échelle, profondeur de couleur, vitesse de connexion, sortie du son, micro et presse-papiers. Avec plusieurs moniteurs, dupliquez le même écran sur chacun ou étendez le bureau distant sur tous.
- **Fichiers :** déposez des fichiers sur la fenêtre et Ayna les colle là où vous les avez déposés, en y cliquant puis en appuyant sur Ctrl+V. Pour rapporter des fichiers, faites-les passer par la porte qui apparaît à côté de la fenêtre et déposez-les dans un dossier, ou appuyez sur Ctrl+C là-bas et sur Ctrl+V ici.
- **Capture, enregistrement et 30 dernières secondes**, plein écran et mini-fenêtre avec les mêmes raccourcis Ctrl+Alt que le Mac : ils agissent sur l'écran au premier plan.
- **Touche de bascule :** donnez une touche à chaque écran Bureau à distance ou Windows. La souris reste sur ce PC tant que vous n'appuyez pas, et la même touche vous ramène.

Le PC cible doit avoir le Bureau à distance activé (Windows Professionnel, Entreprise ou Server).

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## De Windows à Windows

Ouvrez un autre PC Windows du même réseau comme vous ouvrez le Mac. Windows Famille convient aussi, et l'écran du PC que vous regardez reste allumé.

- **Partagez :** sur ce PC, activez *Paramètres → Partage* (désactivé par défaut) et lisez son code à 9 chiffres.
- **Connectez-vous :** ici, ajoutez-le dans *Paramètres → Ordinateurs*. Il a sa propre icône dans la barre des tâches, sa fenêtre, sa taille et sa mini-fenêtre. S'il a plusieurs écrans, le bouton d'écran numéroté au-dessus de la fenêtre passe au suivant. Les écrans branchés mais éteints du PC partagé sont ignorés pendant la connexion : aucune fenêtre ne se cache sur un écran invisible ; la disposition revient ensuite (désactivable dans les paramètres). Certains écrans se disent allumés même éteints : le bouton à côté du bouton numéroté ne garde que l'écran que vous regardez, puis ramène les autres.
- **Vous gardez la main :** un nouvel appareil affiche le même code à 6 chiffres sur les deux écrans. Ensuite, le PC partagé demande à chaque fois, sauf si vous cochez que vous faites confiance à l'appareil.
- **Toujours visible :** quand quelqu'un regarde, une petite pastille en haut indique qui, et une icône près de l'horloge met fin à la session. Pas de pastille, pas de session.
- **Verrouillez quand vous voulez :** verrouiller le PC partagé ou une demande UAC suspend l'image et toute saisie ; la raison est indiquée à l'observateur.
- **Son, presse-papiers et fichiers :** le son de ce PC est lu ici, le texte et les images se copient dans les deux sens, et les fichiers déposés vont dans le dossier de l'Explorateur sous le pointeur (sinon sur le bureau ou dans Téléchargements). Pour rapporter des fichiers, faites-les glisser hors de la fenêtre, ou Ctrl+C là-bas puis Ctrl+V ici. Les fichiers reçus ne sont jamais ouverts et n'écrasent rien ; le PC partagé peut désactiver cette fonction.

Ouvrir un PC Windows depuis le Mac est prévu.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Tout dans une seule fenêtre

<p align="center"><img src="assets/readme/ayarlar.png" width="860" alt="La fenêtre d'Ayna : ce PC d'un côté du miroir, le Mac de l'autre"></p>

- **Vue d'ensemble :** ce PC d'un côté du miroir, le Mac de l'autre. La ligne qui les sépare s'allume tant qu'ils sont connectés ; vos ordinateurs sont juste en dessous, à un clic.
- **Scènes :** *Travail*, *Fluide*, *Présentation* et *Silence* changent plusieurs réglages à la fois. Cliquez à nouveau sur la même et vos réglages reviennent. Aucune scène n'active le micro, les notifications ni quoi que ce soit de privé.
- **Il suffit d'écrire :** taper dans la fenêtre cherche parmi les réglages, les outils et les ordinateurs ; Entrée sélectionne le premier résultat, Entrée à nouveau le lance. Tab, Entrée et Ctrl+1–7 fonctionnent partout.
- **Les raccourcis** sont dessinés sur un clavier : les touches éclairées fonctionnent avec Ctrl+Alt et sont cliquables.
- **Sombre, clair** ou comme Windows.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Sécurité

- Fonctionne uniquement sur votre réseau local. Pas de serveur, pas de compte, pas de télémétrie.
- À chaque session : **ECDH P-256** éphémère, **HKDF-SHA256**, **AES-256-GCM** dans chaque sens.
- Le premier appairage est confirmé sur les deux écrans avec un code à 6 chiffres ; ensuite, les appareils prouvent leur identité avec la clé d'appairage.
- Mises à jour : chaque version contient un manifeste signé avec la clé RSA du projet ; les applications refusent tout ce qui ne lui correspond pas et n'installent jamais une version plus ancienne.

Les détails du protocole se trouvent en tête de [`src/mac.rs`](src/mac.rs) et de [`mac-agent/Sources/main.swift`](mac-agent/Sources/main.swift).

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Langues

Windows : Paramètres → Général → Langue (English, 中文, हिन्दी, Español, Français, Türkçe). Par défaut, elle suit la langue d'affichage de Windows. L'assistant Mac suit la langue de macOS.

Les traductions se trouvent dans [`src/i18n_data.rs`](src/i18n_data.rs) ; un test échoue s'il manque la traduction d'un texte de l'interface. Les corrections sont les bienvenues.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Le compiler vous-même

```
cargo build --release
copy target\release\iphone-ayna.exe iPhoneAyna.exe
```

- **Application Windows :** Rust + la crate `windows`. La vidéo est décodée avec GStreamer depuis le dossier fourni `bin\uxplay`.
- **Assistant Mac :** Swift (`mac-agent/`) ; `build.sh` produit une application universelle, un `.zip` et un `.dmg`.
- **Logo :** `tools/make_icon.py` dessine `assets/logo.png`, `icon.ico` et `icon.res`.
- **Installateur :** `installer/AynaMerkezi.iss` (Inno Setup 6).
- **CI :** chaque push sur `main` compile les deux applications, teste l'installateur, signe le manifeste et publie `vN` ([`build.yml`](.github/workflows/build.yml)).

Journaux : `%TEMP%\iPhoneAyna.log` sous Windows. Les noms de fichiers et les chemins gardent l'ancien nom du projet pour que les copies installées continuent de se mettre à jour.

<p align="center"><img src="assets/readme/cizgi.svg" width="100%" alt=""></p>

## Remerciements

Le décodage vidéo utilise GStreamer de [leapbtw/uxplay-windows](https://github.com/leapbtw/uxplay-windows) (fourni sous la forme `bin\uxplay`, version 2.0.0.1736 ; UxPlay est sous GPL-3.0, voir `bin\uxplay\LICENSE.rtf`).
