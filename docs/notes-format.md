# Notes file format

This is the format of `notes.json`, the one file that holds every note and setting. It is
frozen for Tack 1.x: every later 1.x version reads every file described here. The current
format version is **3**.

## Location

| Mode     | Path                                                     |
|----------|----------------------------------------------------------|
| Windows  | `%APPDATA%\tack\notes.json`                              |
| Linux    | `$XDG_DATA_HOME/tack/notes.json` (`~/.local/share/tack`) |
| Portable | `tack_data/notes.json` next to the executable            |

Other files in the same folder:

| File                               | Purpose                                                    |
|------------------------------------|------------------------------------------------------------|
| `notes.json.tmp`                   | The next version while it is being written; renamed over `notes.json` once flushed to disk |
| `notes.json.corrupt`               | A `notes.json` that could not be parsed, moved aside at startup |
| `tack.lock`                        | Held while Tack runs, so a second copy refuses to start    |
| `tack.log`, `tack.log.old`         | Error log (never note text); set aside as `.old` at 64 KB |
| `backups/notes-YYYY-MM-DD.json`    | Daily copies (UTC dates), the newest 7 kept                |
| `backups/notes-before-restore.json`| The notes replaced by the last restore from a backup       |

## Encoding

UTF-8 JSON. Tack writes it compact, with fields in the order listed below, but reads any valid
JSON: whitespace and field order do not matter. Fields Tack does not know are ignored when
reading, and are not written back.

## Top level

| Field     | Type    | Default       | Meaning                                                    |
|-----------|---------|---------------|------------------------------------------------------------|
| `version` | integer | `0`           | Format version; see [Versions](#versions)                  |
| `theme`   | string  | `"Dark"`      | `"Dark"`, `"Light"`, `"DarkBlue"` or `"Gray"`              |
| `zoom`    | number  | `1.0`         | UI zoom factor; clamped to 0.5 to 3.0 when applied         |
| `sort`    | string  | `"LastEdited"`| List order: `"LastEdited"`, `"Title"`, `"Color"` or `"Created"` |
| `check_updates` | boolean | `false` | Whether Tack looks for a newer release on GitHub once a day |
| `next_id` | integer | `0`           | Id for the next new note; ids already in use are skipped   |
| `notes`   | array   | `[]`          | The notes, in creation order                               |

A missing field takes its default. An unknown `theme`, `sort` or `color` value makes the
whole file unreadable (it is then moved to `notes.json.corrupt`), so hand edits must use
the values listed.

## Note

| Field           | Type            | Default    | Meaning                                              |
|-----------------|-----------------|------------|------------------------------------------------------|
| `id`            | integer         | (required) | Unique, never reused; also keys the note's window    |
| `text`          | string          | `""`       | The note in Tack's markup (see the README's Formatting section) |
| `color`         | string          | `"Yellow"` | `"Yellow"`, `"Green"`, `"Pink"`, `"Purple"`, `"Blue"`, `"Gray"`, `"Charcoal"` or `"Midnight"` |
| `open`          | boolean         | `false`    | Whether the note's window is open                    |
| `always_on_top` | boolean         | `false`    | Whether the window stays above others (the Pin button) |
| `rect`          | object or null  | `null`     | Last window placement, see below; `null` lets Tack place it |
| `modified`      | integer or null | `null`     | When the text last changed; `null` if never changed since version 2 |
| `starred`       | boolean         | `false`    | Listed above unstarred notes                         |
| `trashed`       | integer or null | `null`     | When it was moved to the trash; `null` if not in the trash |

Times are whole seconds since 1970-01-01 UTC. A note in the trash is deleted for good 30 days
after `trashed`, when Tack next starts.

`rect` is in egui points (pixels divided by the display scale):

| Field    | Type   | Meaning                             |
|----------|--------|-------------------------------------|
| `x`, `y` | number | Top-left corner of the window frame |
| `width`  | number | Width of the content area           |
| `height` | number | Height of the content area          |

## Example

```json
{
  "version": 3,
  "theme": "Dark",
  "zoom": 1.0,
  "sort": "LastEdited",
  "check_updates": false,
  "next_id": 2,
  "notes": [
    {
      "id": 0,
      "text": "# Shopping\n• milk\n[x] eggs",
      "color": "Green",
      "open": true,
      "always_on_top": false,
      "rect": { "x": 100.0, "y": 80.0, "width": 260.0, "height": 240.0 },
      "modified": 1798761600,
      "starred": true,
      "trashed": null
    },
    {
      "id": 1,
      "text": "Old idea",
      "color": "Purple",
      "open": false,
      "always_on_top": false,
      "rect": null,
      "modified": 1798000000,
      "starred": false,
      "trashed": 1798700000
    }
  ]
}
```

## Versions

| Version | Written by   | Change                                                       |
|---------|--------------|--------------------------------------------------------------|
| 0       | Tack 0.1.0   | No `version` field                                           |
| 1       | Tack 0.1.1, 0.2 | Added `version`                                           |
| 2       | Tack 0.3     | Added `sort`, and `modified`, `starred` and `trashed` on notes |
| 3       | Tack 1.0     | Added `check_updates`, and the colors `"Charcoal"` and `"Midnight"` |

Reading an older version upgrades it in memory, and the next save writes the current version.
Versions 0 to 2 need no conversion beyond that: every field added since has a default that
keeps the old behavior.

A file with a newer version than the running Tack understands is refused at startup with a
message, rather than loaded. Saving it would drop the fields that version added.

## Changing the format

Any change to the fields, even adding an optional one, needs a new version: an older Tack would
otherwise read the file, ignore the new field and drop it on its next save. To change it:

1. Raise `FORMAT_VERSION` in `src/note.rs`.
2. Convert older files in `NoteStore::upgrade_format` if defaults are not enough.
3. Keep every existing file in `tests/fixtures/` and add `notes_v<N>.json` for the new
   version, using every field.
4. Update this document.

The tests enforce steps 1 and 3. Every fixture from version 0 up must load. The fixture for the
current version must also come out unchanged when it is saved again, so changing a field
without raising the version fails a test.
