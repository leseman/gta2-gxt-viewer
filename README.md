# GXT-FXT Editor

[![ci](https://github.com/leseman/gta2-gxt-viewer/actions/workflows/ci.yml/badge.svg)](https://github.com/leseman/gta2-gxt-viewer/actions/workflows/ci.yml)

A small, standalone viewer and editor for GTA2 `.gxt`/PlayStation `.fxt` and
GTA1/GTA London `.FXT` game text files. It lists every key in a file, decodes
the text, and shows GTA2 dialogue speaker codes and formatting markers. Two
GTA2 `.gxt` files can also be loaded side by side to compare languages. Editing
is locked by default; the file is only written when you explicitly unlock
editing and press **Save**.

> **No game data is included in this repository.** You must own a copy of the
> game and point the viewer at your own `.gxt`/`.fxt` file. The `.gitignore`
> deliberately excludes `.gxt`, `.fxt`, `.sty`, `.gmp`, `.scr`, audio, movie and
> other game assets.

## Features

- load a `.gxt` or `.fxt` file from the command line, a path field, a native
  file browser, or drag-and-drop;
- reopen the last successfully loaded file automatically;
- list all entries with virtualised scrolling, so large files such as
  stay responsive;
- filter entries by all, dialogue lines, numeric keys, or named keys;
- search keys and decoded text;
- show the decoded text with GTA2's `#` highlight toggles and `&` menu
  accelerators rendered inline;
- render the credits screen with its `#W`/`#B`/`#C`/`#G` colour codes and `*`
  line breaks;
- toggle a raw view that keeps the formatting markers visible;
- show the key, TDAT offset, code-unit count, byte size and speaker for the
  selected entry;
- show a hex dump of the raw 16-bit code units;
- copy the decoded text or the key to the clipboard;
- export all entries to plain text (`.txt`) or CSV (`.csv`) via a native save
  dialog;
- edit individual texts after unlocking editing;
- warn before unlocking, offer to back up the source file, and only write to
  the source when you press **Save**;
- revert unsaved edits or warn before opening another file;
- navigate entries with the keyboard and use common shortcuts;
- open and edit GTA2 PlayStation `.fxt` text files, rebuilding their phrase
  table on save (see below);
- decode the Japanese GTA2 release's Shift-JIS `.gxt` text and the widely
  circulated Russian fan translation (see below);
- compare two GTA2 PC `.gxt` files side by side, aligned by key, with differing
  entries marked (see below);
- open and edit GTA1/GTA London `.FXT` files, preserving record names, untouched
  records and the file footer (see below), including the Japanese release's
  Shift-JIS text;
- render Japanese text with a bundled Noto Sans JP fallback, including inside
  the monospace editor;
- show a file overview and speaker counts side by side, including language,
  version, TKEY/TDAT block sizes and per-speaker counts.

## Requirements

- Rust (stable)
- macOS, Linux or Windows with a working `eframe`/`egui` backend

The project is being developed and tested on macOS.

## Build and run

```sh
git clone https://github.com/leseman/gta2-gxt-viewer.git
cd gta2-gxt-viewer
```

Then:

```sh
cargo run --release -- "/path/to/GTA2/data/e.gxt"

# or use the convenience wrapper
./view-gxt "/path/to/GTA2/data/e.gxt"
```

Or build the binary and run it directly:

```sh
cargo build --release
./target/release/gxt-viewer "/path/to/GTA2/data/e.gxt"
```

Install it once into `~/.cargo/bin`:

```sh
cargo install --path . --locked
gxt-viewer "/path/to/GTA2/data/e.gxt"
```

If `~/.cargo/bin` is not on your `PATH`, use the full path:

```sh
~/.cargo/bin/gxt-viewer "/path/to/GTA2/data/e.gxt"

# or, for the current shell:
export PATH="$HOME/.cargo/bin:$PATH"
```

You can also launch it without an argument, type a path into the field at the
top, choose **Browse…**, or drag a `.gxt` file onto the window. If a local
`data/e.gxt` exists, the viewer loads it automatically when no argument is
given.

The viewer remembers the last file it loaded successfully and opens it again on
the next launch. The remembered path is stored in the platform configuration
directory:

- macOS: `~/Library/Application Support/gxt-viewer/last-file`
- Linux: `$XDG_CONFIG_HOME/gxt-viewer/last-file`, or `~/.config/...`
- Windows: `%APPDATA%\gxt-viewer\last-file`

Set `GXT_VIEWER_CONFIG` to a file path to override that location. A command-line
argument always takes priority over the remembered file.

## Exporting

With a file loaded, choose **Export… → Plain text (.txt)** or **Export…
→ CSV (.csv)**. A native save dialog opens in the source file's folder with a
filename based on the source file (for example, `e.txt` or `e.csv`).

The plain-text export has a short comment header plus one tab-separated line
per entry: `key`, `speaker`, then the decoded text. GTA2 formatting markers
(`#`, `&` and the credits colour codes) are preserved, and control characters
such as newlines are escaped as `\n` so every entry stays on one line.

The CSV export has a header row and these columns:

```text
key,speaker,speaker_code,text,decoded_text,offset,code_units,bytes
```

`text` keeps the GTA2 formatting markers; `decoded_text` is the readable form
with markers removed. Fields containing commas, quotes or newlines are quoted
as standard CSV. Fields whose first non-space character is a spreadsheet
formula character (`=`, `+`, `-`, `@`), or that begin with a tab/CR, get an
apostrophe prefix so opening the CSV in Excel or LibreOffice treats GXT text as
data rather than a formula. Both exports are UTF-8 and contain every entry in
the file, regardless of the current list filter or search query.

Exporting never changes the source file.

## Comparing two files

Choose **Compare…** in the toolbar to load a second file — for example `e.gxt`
next to `j.gxt` to see what the Japanese translation changed, or the English
`AMERICAN.FXT` next to a translated GTA1/London `.FXT`. All three formats the
viewer opens can be compared, but only against the same format: a `.gxt` pairs
with a `.gxt`, a PS1 `.fxt` with another PS1 `.fxt`, and a GTA1 `.FXT` with
another GTA1 `.FXT` (keys from different games' formats do not correspond).
PS1 `.fxt` files do not store key names — entries are aligned by position, so
comparing files from different game versions can silently misalign.

The **Compare** tab lists every key that appears in either file, aligned by key
rather than by position where keys exist, so a key missing from one file still
lines up with its counterpart in the other. Each row shows both texts and marks
the entries that differ with `≠` (identical pairs show `=`). Selecting a row
shows both files' versions side by side, including each file's format/language,
speaker codes and raw code units.

Comparison is read-only on the comparison file; the **Compare…** button is
disabled until a file is loaded. After you unlock editing, the comparison
view's **Primary** column offers the same editor as the Entries tab, so the
primary file can be corrected while looking at the other language — the
comparison file itself is never edited or written to. **Close comparison** in
the toolbar unloads the second file.

## Editing text

Editing is **locked by default**. Choose **Unlock editing…** in the toolbar or
below the text. A warning explains that a bad edit can make the file unreadable
and offers these choices:

- **Back up and unlock** — copies the source file into `backups/` in the folder
  you launched the app from (the project folder when using `./view-gxt`), then
  unlocks editing;
- **Unlock without backup** — unlocks editing without making a copy;
- **Cancel** — keeps editing locked.

`backups/` is git-ignored, so backups are never committed. Set
`GXT_VIEWER_BACKUP_DIR` to store them somewhere else.

While unlocked, the selected entry has an editable multiline text box. GTA2
formatting markers (`#`, `&`, and the credits colour codes) are edited as
literal text, and newlines are allowed. A live check warns if the text cannot
be stored in the loaded format.

Press **Save** to write the file. The save is validated first. For `.gxt`
files, unmodified entries keep their original code units and changed strings
are re-encoded with GTA2's character table. For GTA2 `.fxt` files, the phrase
table and bit streams are rebuilt while the character table and key order are
preserved. For GTA1/GTA London `.FXT` files, only edited records are rewritten;
record names, untouched records and the footer keep their original bytes. In
every case the file is replaced through a uniquely created
temporary file in the same directory, so a partial write cannot leave a
half-written file and a pre-existing symlink cannot redirect the write.
**Revert…** discards unsaved changes. Opening another file while edits are
unsaved also asks for confirmation.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `Cmd/Ctrl+O` | Open a `.gxt` or `.fxt` file |
| `Cmd/Ctrl+S` | Save unsaved edits while editing is unlocked |
| `Cmd/Ctrl+F` | Focus the entry search box |
| `↑` / `↓` | Previous / next entry |
| `Page Up` / `Page Down` | Move ten entries |
| `Home` / `End` | First / last entry |

Arrow-key navigation is disabled while a text field has focus, so you can still
move the caret normally.

## GXT format notes

A GTA2 GXT file is a small dictionary:

```text
"GBL" + language byte + u16 version (100)
"TKEY" + u32 byte size + entries of (u32 text offset, 8-byte key)
"TDAT" + u32 byte size + null-terminated UTF-16LE strings
```

- The language byte is `E`, `F`, `G`, `I`, `S` or `J` in the official releases.
  The Russian fan translation uses `R`.
- TKEY entries are 12 bytes each; the size must be a multiple of 12.
- TDAT offsets are relative to the first byte after the TDAT header.
- Keys are stored alphabetically.
- Text is not plain UTF-16: codes below `0x100` use GTA2's EFIGS character
  table. Some strings also use direct Unicode/Latin-1 accented characters.
- The first 16-bit value of a dialogue string can be a gang speaker/icon code
  (`0x216B`–`0x217A`). The viewer extracts it and shows the speaker name.
- `#` toggles the light-blue highlight colour in mission and menu text.
- `&` marks the next character as a keyboard accelerator in a menu entry.
- The `credits` entry is special: `#W`, `#B`, `#C` and `#G` select white, blue,
  cyan and green, and `*` starts a new line. The viewer detects that key and
  renders the colours instead of treating `#` as a toggle.
- Codes `0x40`, `0x5F`, `0x7B` and `0x7C` are not ASCII `@`, `_`, `{` and `|`
  in GTA2's table: they display as `™`, `°`, `❤` and `◯`. The viewer decodes
  and re-encodes them using those glyphs.

### Japanese and Russian text

The Japanese release (`GBLJ`) stores each kanji or kana as its 16-bit
Shift-JIS (CP932) code instead of using a font index. The viewer decodes those
units with Windows-31J and writes edited text back as CP932 pairs, so Japanese
`.gxt` files display and save correctly. A bundled Noto Sans JP fallback makes
the text visible even when no Japanese system font is installed.

The Russian fan translation (`GBLR`) does not use an official code page. Its
dialogue strings contain bytes `0xB2`–`0xF3`, which the patch's font maps to
Cyrillic letters in Russian keyboard (JCUKEN) order. Its menu strings (keys
starting with `netui`, plus `credits`) are plain Windows-1251 bytes instead.
The viewer recognises both cases per entry, decodes them to Unicode, and
re-encodes edited entries with the same scheme. This is a best-effort decode of
a community patch rather than a documented GTA2 format.

To keep malformed or hostile files from exhausting memory, the viewer refuses
files larger than 64 MiB, more than 100,000 entries, strings longer than 64K
code units, or more than 32 million total code units.

The parser itself only reads the file. Saving is a separate, explicit step:
the serializer keeps each unmodified entry's original code units, rebuilds the
TDAT block so edited strings can change length, and writes fresh offsets for
every entry. Unmodified keys are preserved byte-for-byte.

## PS1 FXT files

The PlayStation release of GTA2 stores its game text in `.FXT` files
(`BIL.FXT`, `STE.FXT`, `WIL.FXT`, `GENERIC.FXT` and the bonus-stage files).
They are text files, but in a completely different container from the PC
format: the whole text is compressed with a two-level phrase dictionary. The
viewer decodes them, and can also save edits by rebuilding that dictionary.

When saving an FXT file the viewer:

- keeps the original character table, so unused speaker codes survive, and
  appends any characters the edit introduced;
- rebuilds the sorted phrase table and both bit streams from the edited text;
- writes the TKEY offsets back in their original key order, so every game key
  still points at the string slot it pointed at before the edit;
- re-parses the result before writing it, exactly as it does for `.gxt` saves.

Each string is stored as words separated by single spaces, so edited text
cannot contain leading, trailing or repeated spaces. A string without a
speaker also cannot begin with one of the faction letters, because the format
would decode it as dialogue.

The layout, reverse-engineered from the shipped files (all integers
little-endian, chunks tiled back to back):

```text
"TKEY" + u32 byte size + u32 byte offsets, in key order (the key names are
                          not stored in the file)
"CTRN" + u32 byte size + u16 code units; index 0 is the terminator
"PHRZ" + u32 bits per symbol + u32 phrase count + MSB-first bitstream of
          CTRN indices; symbol 0 terminates a phrase. Phrase 0 is empty and
          the phrases are stored alphabetically.
"STRN" + u32 bits per symbol + u32 string count + MSB-first bitstream of
          phrase indices; symbol 0 terminates a string. A string is the
          phrases it references, joined with single spaces.
```

TKEY holds byte offsets into the decompressed text (2 bytes per code unit,
NUL-terminated), one per string in key order. Because the key names live in
the game code rather than in the file, the viewer numbers entries by position
(`0000`, `0001`, …). A leading lowercase letter from `k l m n r s y z` names
the faction speaking the line (`k` Krishna, `l` Loony, `m` Kovski, `n`
Neutral, `r` Redneck, `s` Scientist, `y` Yakuza, `z` Zaibatsu) and is shown
as the speaker, matching the PC format's `0x216x` speaker codes. `#` and `&`
markers keep their GXT meaning.

The same resource limits as for GXT files apply, plus an integrity check:
the decoded strings must match the TKEY offset table exactly.

## GTA1 and GTA London FXT files

GTA1 and GTA London use a `.FXT` extension too, but the format is unrelated to
GTA2's PlayStation container. A GTA1 FXT file is a plain sequence of
`[name]text` records, one per line, ending with an empty `[]` record. The record
name is stored in the file, so entries keep their real names (`1001`, `MENU`,
and so on) and are never renumbered.

The text is Windows-1252 with a light obfuscation:

- ordinary bytes are stored as `byte + 1`;
- a line break is stored as `0x01`, and carriage returns are not stored;
- accented bytes use a two-byte escape: `0x84` (GTA London style) or `0xC4`
  (GTA1 style) followed by the character minus a fixed base;
- the French `œ` is stored with the original `C3 9D` escape;
- the first eight bytes are masked with a fixed linear-congruential key;
- the file ends with the `[]` terminator and may carry a short trailing footer.

The viewer recognises this format when a loaded file is neither a GTA2 GXT
(`GBL…`) nor a GTA2 PS1 FXT (`TKEY…`). When saving, it re-encodes only the
entries you edited, restores every other record's original encoded values,
keeps the names in place, and writes the original footer back. Text that the
EFIGS character set cannot represent, including `[` and control characters, is
rejected with an error before anything is written.

Japanese GTA1 files use the same record layout, but the text is Shift-JIS:

- every kanji or kana becomes the three bytes `0xEz _b0_ _b1_`, a compact
  encoding of the character's Shift-JIS code;
- the decoded bytes are Windows-31J (Shift-JIS with the Windows extensions),
  and the viewer converts them to Unicode for display and editing;
- on save, edited records are converted back to Shift-JIS and re-escaped;
- characters that would break the game's record parsing (such as `\` and `¥`,
  which Shift-JIS stores as the byte before `[`) or that have no Shift-JIS
  code are rejected with an error before anything is written.

Because a Shift-JIS trail byte can equal `[` or `]`, record boundaries are only
recognised where a decoded character begins, mirroring how the game reads the
escape stream.

## Japanese text rendering

egui's built-in fonts contain no CJK glyphs, so the app bundles Noto Sans JP
(Regular) and registers it as a fallback for both proportional and monospace
text. Japanese text in GTA2 `.gxt` files and Shift-JIS text typed into the
editor therefore render correctly on every platform, even where no Japanese
system fonts are installed. The editor uses monospace text, which is why the
fallback is added to both families.

The font adds about 4.5 MB to the binary. It is licensed under the SIL Open Font
License 1.1; the license text is in `assets/LICENSE-NotoSansJP.txt`.

## Credits

The GXT parser was developed for research and preservation purposes. It handles
the standard `e.gxt`/`f.gxt`/`g.gxt`/`i.gxt`/`s.gxt` files as well as the
smaller `bob_*.gxt` menu files, which share the same binary layout but use a
different set of keys.

GTA2 is a trademark of Take-Two Interactive. This is an unofficial
reverse-engineering and preservation tool and is not affiliated with Rockstar
Games or DMA Design.

## License

MIT. See `LICENSE`.

The bundled Noto Sans JP font is licensed under the SIL Open Font License 1.1;
see `assets/LICENSE-NotoSansJP.txt`.
