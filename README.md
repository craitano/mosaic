# Mosaic

An Alt+Tab replacement for Windows. It groups windows by app, shows which monitor each one is on, and lets you move windows between virtual desktops.

![Mosaic switching between windows](images/demo.gif)

## Install

Download the zip from [Releases](https://github.com/craitano/mosaic/releases) and run `mosaic.exe`

Right-click the tray icon for options, or to quit.

## Features

- Groups windows by app
- Shows which monitor each window is on
- Shows windows from your other virtual desktops
- Move a window to another desktop: drag it, right-click it, or Shift+Up / Shift+Down
- Alt+` cycles through the current app's windows
- Q or 1-9 jumps between apps
- Close windows right from the switcher
- Stay on a window for a moment to peek at it full size
- Marks windows that are minimized, not responding, running as admin, playing audio, or flashing in the taskbar
- Shows when each window was last used
- Can ignore Alt+Tab while a game is full screen

![The switcher, with windows grouped by app and a second desktop below](images/switcher.png)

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
