# GlassShell

Un escritorio de cristal para Windows 10/11, escrito en Rust: barra superior, dock, cuadrícula de apps, búsqueda rápida y una isla flotante para música y avisos.
Funciona encima del Explorador de Windows (no lo reemplaza) y se quita cerrándolo.

*A glass desktop for Windows 10/11, written in Rust: top bar, dock, app grid, quick search and a floating island for music and alerts. It runs on top of Windows Explorer (it doesn't replace it) and goes away when you close it. [English below](#english).*

![Barra superior](docs/topbar.jpg)

<p align="center"><img src="docs/island-panel.jpg" width="49%" alt="Panel de la isla"> <img src="docs/island-volume.jpg" width="49%" alt="Volumen y EarTrumpet en la isla"></p>

<p align="center"><img src="docs/dock.jpg" width="80%" alt="Dock"></p>

<p align="center"><img src="docs/search.jpg" width="56%" alt="Búsqueda"> <img src="docs/control-center.jpg" width="30%" alt="Centro de control"></p>

<p align="center"><img src="docs/apps.jpg" width="100%" alt="Cuadrícula de apps"></p>

<p align="center"><img src="docs/settings.jpg" width="60%" alt="Ajustes"></p>

## Instalar

1. Descarga `GlassShell.exe` de la [última versión](https://github.com/Zargch/glassshell/releases/latest).
2. Ponlo en una carpeta donde se quedará, por ejemplo `C:\Programas\GlassShell\`, y ábrelo.
3. La primera vez aparece la ventana de bienvenida para elegir qué partes usar. Puedes volver a ella desde el menú del logo → **Ajustes de GlassShell**.

No necesita instalador ni permisos de administrador. La configuración se guarda en `%APPDATA%\GlassShell\config.ini`.

## Qué trae

| Parte | Qué hace |
|---|---|
| **Barra superior** | Menú del sistema, nombre de la app activa, apps en segundo plano, Wi-Fi, batería, reloj y Centro de control. |
| **Dock** | Apps ancladas y abiertas, lupa al pasar el mouse, arrastrar para reordenar o sacar, Descargas, Papelera y ocultado automático. |
| **Apps** | Todas tus apps en páginas, con búsqueda. |
| **Búsqueda** | Apps, archivos, calculadora, comandos (apagar, bloquear…) y búsqueda web. |
| **Isla** | Muestra la canción que suena, el volumen y Bloq Mayús. Al hacer clic se abre un panel con música, clima, calendario, uso del sistema y volumen por app. Si tienes [EarTrumpet](https://github.com/File-New-Project/EarTrumpet) instalado, la pestaña Volumen abre su mezclador con un clic. |
| **Centro de control** | Wi-Fi, Bluetooth, modo oscuro, no molestar, volumen y música. |

## Atajos

| Atajo | Acción |
|---|---|
| `Alt+Espacio` | Búsqueda |
| `Alt+F1` | Cuadrícula de apps |
| `Ctrl+Alt+Shift+Q` | Cerrar GlassShell |

Los dos primeros se pueden cambiar en Ajustes.

## Actualizaciones

GlassShell revisa GitHub una vez al día. Cuando hay versión nueva muestra el número de versión y lo que cambia; puedes actualizar con un clic, saltar esa versión o dejarlo para después. También puedes buscar a mano en Ajustes → **Buscar actualizaciones**.

<p align="center"><img src="docs/update.jpg" width="55%" alt="Ventana de actualización"></p>

## Compilar

```powershell
cargo build --release
```

El ejecutable queda en `target\release\GlassShell.exe`.

### Publicar una versión

1. Sube `version` en `Cargo.toml`.
2. Escribe las novedades en `CHANGELOG/vX.Y.Z.md` (es lo que verán los usuarios).
3. `git tag vX.Y.Z` y `git push --tags`. GitHub Actions compila y crea la release.

## Créditos

- Datos del clima: [Open-Meteo.com](https://open-meteo.com/) (CC BY 4.0).
- Licencia: [MIT](LICENSE).

---

## English

**Install:** download `GlassShell.exe` from the [latest release](https://github.com/Zargch/glassshell/releases/latest), put it in a folder where it will stay and run it. No installer or admin rights needed. Settings live in `%APPDATA%\GlassShell\config.ini`. The interface follows your Windows language (Spanish or English).

**What's inside:** top bar with menus, clock, Wi-Fi and battery; a dock with magnification, drag to reorder, Downloads, Trash and autohide; an app grid with search; quick search for apps, files, math and the web; a floating island for music, volume and Caps Lock that opens into a panel with weather, calendar, system stats and per-app volume (with a one-click shortcut to the [EarTrumpet](https://github.com/File-New-Project/EarTrumpet) mixer if it is installed); and a Control Center.

**Shortcuts:** `Alt+Space` search, `Alt+F1` apps, `Ctrl+Alt+Shift+Q` quit. The first two can be changed in Settings.

**Updates:** GlassShell checks GitHub once a day and shows the new version with its release notes. You can update in one click, skip that version or be reminded later.

**Build:** `cargo build --release`. To release, bump `version` in `Cargo.toml`, write `CHANGELOG/vX.Y.Z.md`, then push a `vX.Y.Z` tag; GitHub Actions builds the exe and creates the release.

Weather data by [Open-Meteo.com](https://open-meteo.com/) (CC BY 4.0). Licensed under [MIT](LICENSE).
