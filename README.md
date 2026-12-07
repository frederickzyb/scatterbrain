# Scatterbrain

Small cards on your Windows desktop, one per thing you have going, each holding the next three steps and the last thing you finished.

![Three cards on the desktop](assets/cards.png)

## Install

Download the setup file from the [latest release](https://github.com/frederickzyb/scatterbrain/releases/latest) and run it. Windows shows a blue SmartScreen warning because the app is not signed yet. Click More info, then Run anyway. The app starts on its own after install and with Windows from then on.

## Update

Open Settings from the tray icon, go to About, click Check for updates and then Update. Scatterbrain downloads the new version from GitHub, checks it against the checksum GitHub publishes, closes, installs it and opens again. You can also run a newer setup file over the old one at any time, with the app open or closed. Either way your cards and notes are kept. The app only goes online when you click one of these buttons.

## Use

Type a step into a card and press Enter. A card holds three steps, no more.
Hover a step to read its detail. Add a detail with Shift+Enter or the plus.
Swipe a step left or right to finish it, and a glockenspiel note plays. Each card has its own chord, drawn afresh after a few quiet minutes. Undo appears for a few seconds. The sound and the finishing effects can be turned down or off under Behaviour in Settings.
Click the pen in a card's corner for a free note. Hover the pen to read it.
Right click the tray icon for settings, more cards, and what you finished this week.

## Uninstall

Use Add or remove programs in Windows. The app and your data live in `%LOCALAPPDATA%\Scatterbrain`. Your cards and notes are the file `scatterbrain.json` there, with the five previous versions next to it, and uninstalling leaves them in place. Delete that folder to remove everything.

## License

MIT, see LICENSE. The bundled Atkinson Hyperlegible font is under the SIL Open Font License.
