# Marlow

**Audiobooks for the long way home.**

A free, open-source audiobook player for Nintendo Switch homebrew, written
almost entirely in Rust.

![The player: a car drives a night road past a post for each chapter, toward a lit house](docs/player.png)

**[Download](https://github.com/Red-Swingline/Marlow/releases/latest)**: put
`marlow.nro` in `/switch/` on the SD card. You need a Switch that runs homebrew.

> **Young.** It has been tested on one Switch so far. If something goes
> wrong, please [open an issue](https://github.com/Red-Swingline/Marlow/issues).

## What it does

- Plays M4B and M4A (AAC-LC, mono or stereo), with chapters and covers
- Plays MP3s too, with chapters and covers if the file has them. An MP3 with a
  varying bitrate is read through once before it appears.
- Takes a folder of MP3s as one book, with a chapter for each file. Folders
  called CD1, Disc 2 and so on are parts of the book they are in.
- Plays such a book from a zip as well, without unpacking it to a folder
- Remembers your place in every book
- The progress bar is the drive home: a post for each chapter, and the house at
  the end of the book
- Add books over Wi-Fi: scan the code with your phone, or use any browser. A
  dropped upload carries on where it left off. A folder of MP3s is sent as one
  book.
- Finds narrators, series and descriptions in Audible's catalog. If it finds
  nothing, search yourself or type an Audible ID.
- Speed from 0.5 to 3 times without changing the voice's pitch
- A sleep timer that fades out, or stops at the end of the chapter
- A sleep timer that starts itself at night, if you want one
- Volume boost for quiet recordings, without crackling on the loud parts
- Bookmarks
- Goes on with the next book of a series, and offers to delete the one you
  finished
- Keeps playing with the screen off
- Sorts your books by recent, title, author or series, and searches them
- Deletes books you've finished with, after asking
- Buttons or touch, and the buttons on Bluetooth headphones (see below)
- In English, Spanish, Brazilian Portuguese, French, German and Italian

![The library](docs/library.png)

![Adding books over Wi-Fi: a code to scan, and three books arriving](docs/upload.png)

| | |
|---|---|
| ![Books in their series](docs/series.png) | ![The end of a book, and a countdown to the next in the series](docs/next.png) |
| ![Bookmarks](docs/bookmarks.png) | ![Options](docs/options.png) |

The books in these pictures are public-domain classics. Their covers were drawn
for the pictures.

## What it won't do

Marlow only plays books without copy protection, and has no tools for removing
it. There are no accounts and no tracking, and your books stay on your SD card.

To find book details, Marlow sends titles and authors to Audible (Amazon). You
can turn that off on the Add books screen. The catalog isn't an official public
service, so it may stop working one day; everything else would carry on.

If lookups fail, check the date in System Settings first. A Switch that can't
reach Nintendo's servers doesn't set its own clock, and secure connections fail
when the date is wrong. The Add books screen shows what went wrong, and
`/switch/marlow/internet.log` on the SD card has the details.

## Using it

Start it from the homebrew menu. Add books over Wi-Fi, or copy them to
`/audiobooks/` on the SD card.

The buttons are shown along the bottom of each screen, and can be tapped. In the
player:

| | |
|---|---|
| A | Play or pause |
| Left / Right | 30 seconds back or on |
| L / R | Chapter back or on |
| ZL / ZR | Slower or faster |
| Y | Sleep timer |
| X | Screen off; any button wakes it |
| − | Chapters; L / R there for bookmarks |
| Up | Options: volume boost, night timer, next in series, language, about this book |
| Down | Bookmark this place; just after a jump, go back to where you were |
| B | Library |

Drag the car to go anywhere in the book; slide your finger up for finer steps.

In the library:

| | |
|---|---|
| A | Listen |
| L / R | Recent, title, author or series |
| ZL / ZR | Skip to the next letter, author or series |
| − | Search |
| X | Details, and delete |
| Y | Add books |
| B | Back to the book |
| + | Quit |

Uploads are not encrypted, so use them at home and not on public Wi-Fi. The
server runs only while the Add books screen is open, needs the PIN shown there,
and can only add books to the audiobook folder.

If you start the homebrew menu from the Album, pressing HOME closes Marlow.

### Languages

Marlow speaks the Switch's language if it is one of the six above, and English
otherwise. To pick another, press Up while listening and change Language. The
upload page follows along. No native speaker has checked the translations yet;
if something reads badly, please open an issue or fix the line in
[`core/src/tongue.rs`](core/src/tongue.rs).

### Buttons on Bluetooth headphones

Play or pause works on any screen, also with the screen off; next and previous
go 30 seconds. The Switch ignores these buttons unless a system setting is on.
With Atmosphere, Marlow offers to turn it on the first time it sees Bluetooth
headphones. It asks only once; you can also do it later under Options, or put
this in `/atmosphere/config/system_settings.ini` on the SD card yourself.
Restart the Switch afterwards.

```ini
[bluetooth_debug]
is_av_rc_tg = u8!0x1
```

It applies to the whole Switch. Take it out again to undo it.

## Building

You need Rust and Docker. devkitPro runs inside the container.

    ./build-switch.sh     # marlow.nro
    cargo test            # the parts that run anywhere

- `core/`: the whole app as `no_std` Rust: screens, M4B reader, player, uploads
- `aac/`: the sound decoder
- `ffi/` + `switch/`: the Switch app, with one C file to set the hardware up
- `mp3/`: Symphonia's MP3 decoder, cut down the same way (MPL-2.0)
- `pc/`: the same app in a window (needs SDL2), and tools to test it. `marlow
  FOLDER` runs it, `marlow check BOOK.m4b` compares our sound with ffmpeg's.

## Credits and license

The decoders in `aac/` and `mp3/` are from [Symphonia](https://github.com/pdeljanov/Symphonia)
by Philip Deljanov and Kostya Shishkov, changed to run without an operating
system. They stay under the [MPL 2.0](aac/LICENSE). Everything else is
[GPLv3](LICENSE). The fonts are [Barlow](core/fonts/OFL-Barlow.txt) and
[Literata](core/fonts/OFL-Literata.txt), under the Open Font License.

Book details and covers belong to their publishers. Marlow isn't connected to
Audible, Amazon or Nintendo.

The code was written with Claude.
