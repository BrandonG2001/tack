# Release test checklist

CI runs the unit, GUI, property and format tests on every push, but it cannot see a real
desktop: trays, installers, sign-in, graphics drivers and fonts. This checklist covers those by
hand. Run it on the packages of the commit you are about to tag, for every release candidate
and every release. Copy it into a GitHub issue for the release and tick it off there.

A release goes out when every platform passes, or when a failure is fixed or listed under
**Known issues** in the changelog.

## Before testing

- [ ] CI is green on the commit, and `Cargo.toml` and `CHANGELOG.md` have the new version.
- [ ] The performance budgets pass ([performance.md](performance.md)).
- [ ] Download the packages that CI built for the commit:
      `gh run download <run id> --dir tack-test` (the run id is in `gh run list`). They are
      built without link-time optimization, but are otherwise the release's packages.

## Platforms

Each package is installed on at least one platform, and each Linux session type is covered.

| Platform                         | Session         | Install                        | Tray                         |
|----------------------------------|-----------------|--------------------------------|------------------------------|
| Windows 11 x64                   |                 | `.msi`                         | Notification area            |
| Windows 10 x64                   |                 | `.zip` (portable)              | Notification area            |
| Ubuntu LTS, GNOME                | X11             | `.deb` (x64)                   | Ubuntu's AppIndicator extension |
| Ubuntu LTS, GNOME                | Wayland         | `.AppImage` (x64)              | Ubuntu's AppIndicator extension |
| Kubuntu or Fedora KDE, Plasma 6  | Wayland         | `.deb` or `.tar.gz` (x64)      | Built in                     |
| Xubuntu, Xfce                    | X11             | `.AppImage` (x64)              | Built in (status tray plugin) |
| Raspberry Pi OS 64-bit           | Wayland (labwc) | `.deb` and `.AppImage` (ARM64) | Panel tray, if shown         |

Known differences, which are not failures:

- On Wayland, minimizing the list window leaves it in the taskbar instead of the tray.
- Without a tray (GNOME without the AppIndicator extension), closing the list window quits.

## On every platform

### Installing

- [ ] The package installs without errors and without administrator rights where it should
      (the `.msi` installs for the current user only).
- [ ] Tack is in the Start menu or application menu with its icon (`.msi`, `.deb`), or starts
      from the file (`.zip`, `.tar.gz`, `.AppImage`).
- [ ] Settings shows the version being released.
- [ ] Notes from the previous release are all there after installing over it, or after
      pointing the new version at the same notes folder.

### Notes

- [ ] **+ New note** and Ctrl+N open a new note window, ready for typing.
- [ ] Every toolbar button and its shortcut formats the selection; the markers are hidden off
      the cursor line, and bold text is really bold (on Linux this tests the font lookup).
- [ ] Enter continues a list, Tab and Shift+Tab indent and outdent, and clicking a checklist
      box checks it.
- [ ] Ctrl+click on a link opens it in the browser.
- [ ] Every color, Charcoal and Midnight included, has readable toolbar text in every theme.
- [ ] **Pin** keeps the note above another application's window.
- [ ] Ctrl+scroll and Ctrl+Plus / Ctrl+Minus zoom every window; Ctrl+0 resets it.
- [ ] Typing in a long note (paste a few pages) has no visible delay.
- [ ] After moving and resizing a note, **Quit** and start again: the note opens in the same
      place with the same text.

### List window

- [ ] Search filters the list; each sort order works; **Star** keeps a note at the top.
- [ ] **Delete** then **Undo** brings the note back; **Trash** restores a note and deletes one
      for good after **Confirm**.
- [ ] From the keyboard alone: Tab to the search box, Down into the list, Enter opens a note,
      Delete trashes it, Escape leaves Trash and Settings.
- [ ] **Gather** brings every open note next to the list window.
- [ ] **Export** writes a `Tack export` folder in Documents; dropping one of its files on a
      Tack window imports it as a note.
- [ ] In Settings, **Open** shows the notes folder in the file manager.

### Tray and sign-in

- [ ] The tray icon shows; **New note**, **Show notes**, **Hide notes** and **Quit** work, and
      clicking the icon shows the notes.
- [ ] Closing the list window keeps Tack in the tray; minimizing it hides it in the tray
      (except on Wayland).
- [ ] With **Start with computer** ticked, signing out and in starts Tack hidden in the tray.
      Untick it, sign out and in: Tack does not start. (For an AppImage, the entry names the
      `.AppImage` file.)
- [ ] With **Check for updates** ticked, restarting shows no **Download** link (this is the
      newest release) and `tack.log` has no update error.

### Safety

- [ ] Starting a second copy shows "Tack is already running" and leaves the first one alone.
- [ ] Uninstalling removes Tack and its menu entry, and leaves the notes folder in place.

## Once per release

- [ ] Windows at 150% display scaling: text is sharp and windows open at a sensible size.
- [ ] Two monitors: unplug the one holding a note, start Tack, and **Gather** brings it back.
- [ ] On the Raspberry Pi, `scripts/measure-app.sh` with the installed program
      (`scripts/measure-app.sh /usr/bin/tack`) passes its budgets.
