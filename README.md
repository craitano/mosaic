# Mosaic

An Alt+Tab replacement for Windows. It groups windows by app, shows which monitor each one is on, and lets you move windows between virtual desktops.

## Install

Download the zip from [Releases](https://github.com/craitano/mosaic/releases) and run `mosaic.exe`

Right-click the tray icon for options, or to quit.

## Keyboard Shortcuts

While holding Alt:

| Key | What it does |
| --- | --- |
| Tab / Shift+Tab | Next / previous window |
| ` | Next window of the current app |
| Arrow keys | Select window |
| Q | Next app |
| 1-9 | Jump to app by number |
| Shift+Up / Shift+Down | Move the window to another desktop |
| Enter, or release Alt | Switch to selected window |
| Esc | Cancel |



## Settings

Edit `%APPDATA%\Mosaic\settings.ini`. Changes apply the next time the switcher opens.

```ini
# Keep an app out of the switcher, by name or exe
hide = Calculator

# Selection outline color (default: Windows accent color)
accent = #FF8A30

# Only show windows on the current virtual desktop
CurrentDesktopOnly = true

# Ignore Alt+Tab while a full-screen app is in front
IgnoreAltTabInFullScreen = true
```

## License

[MIT](LICENSE)
