<div align="center">

<img src="data/icons/hicolor/scalable/apps/io.github.taara_apps.Yaad.svg" width="112" alt="">

# Yaad

**Keep your photos close.**

A photo library for Linux that works offline.

</div>

> [!WARNING]
> Yaad is in alpha. Parts of it are missing, it has bugs, and there are no packages yet, so you have
> to build it yourself. An update may not be able to read an older library, which means albums and
> favourites can be lost. Keep a backup of your photos, and don't make Yaad your only photo app.

![Yaad's photos, laid out in their own shapes](docs/images/timeline.webp)

The pictures are from NASA and the Library of Congress; the
[website](https://taara-apps.github.io/yaad/#credits) says who took them.

Yaad is written in Rust with GTK 4 and libadwaita. It reads the photos in `~/Pictures`, or a folder
you choose, and does not change them. When you delete a photo it goes to Yaad's Trash. After 30 days, or
when you empty it, the file moves to the computer's own Trash.

## What works

- A timeline by year, month or day added. Photos keep their shape, and similar ones are stacked
- Favourites, folders, albums, album groups, and smart albums that keep a search up to date
- Search by date, season, colour or file name, even with a typing mistake
- Search in your own words, such as "dog in the snow". It needs a download of 358 MB, which starts when
  you ask for it. Photos and searches stay on your computer. It understands English best
- A photo view with zoom and the camera's details
- Videos, in the timeline and on a page of their own. A Live Photo is one photo, and you can play it
- Places: a map with your photos, and what each place is called, without the internet. If you turn it
  on, the map also has streets, from OpenStreetMap
- You can correct the date and the place of a photo. Yaad remembers it, and the file stays as it is
- Memories: short stories of trips, full days, birthdays and this week in other years. You can play
  them. No model makes them, only dates, places and the names you gave
- Clean Up finds copies, similar shots, blurry photos and old screenshots. You decide what goes
- An editor for photos and videos: light, colours, crop, straighten, arrows and boxes, and solid covers
  for private parts. It saves a copy, and never changes the original
- Remove people and things from a photo, or copy the subject without its background. It needs a download
  of 61 MB, which starts when you ask for it
- Share a safe copy: without the place, with blurred faces, or smaller. Blurring faces needs a download
  of 233 kB, which starts when you ask for it
- Import from a folder, a card, a camera or a phone. Yaad skips what you already have, and changes
  nothing on the card. Phones have not been tested yet
- A locked album that is encrypted, for photos that only you should see. They leave the photo folder and
  show nowhere else. Nobody can reset the PIN: without it the photos are lost
- Names, tags and places can also go to XMP files beside the photos, for apps like darktable and
  digiKam. Yaad never changes a file that another app made. It is off until you turn it on
- A check for new versions, when you ask or once a day. It is off until you turn it on
- Light and dark styles, and layouts for phones and tablets
- People: Yaad groups the faces in your photos, and you give the names. It needs a download of 39 MB,
  which starts when you ask for it. Faces and names stay on your computer
- Tags, captions and text from a [model you add yourself](docs/models.md). Yaad comes with none.
  How much of the processor they use depends on your computer, and you can change it.
  They pause while the processor is hot

It opens JPEG, HEIC, AVIF, PNG, WebP, GIF, TIFF, BMP and camera RAW files. A RAW and its JPEG are one
photo, and you can look at each of them.

## What's missing

HDR photos and pets. Yaad tells you about a new version, but doesn't install it.

If something breaks, please [open an issue](https://github.com/taara-apps/yaad/issues).

## Build

You need GTK 4.14, libadwaita 1.5, GStreamer 1.24 and Rust 1.95, or later versions of them.

```sh
sudo apt install build-essential cmake nasm pkg-config libgtk-4-dev libadwaita-1-dev \
  libgstreamer-plugins-base1.0-dev libgtk-4-media-gstreamer gstreamer1.0-libav   # Ubuntu 24.04, Debian 13
sudo dnf install gcc cmake nasm gtk4-devel libadwaita-devel gstreamer1-plugins-base-devel   # Fedora
scripts/get-onnxruntime.sh   # 13 MB from GitHub, runs the models you add
cargo run --release
```

Videos play with the codecs that GStreamer finds on your computer. If one is missing, Yaad says so. On
Ubuntu and Debian most are in `gstreamer1.0-libav`; Fedora leaves some out.

HEIC photos use HEVC, which has patents in some countries. To build Yaad without it, add
`--no-default-features`.

The code is split into parts that work without each other; [docs/bricks.md](docs/bricks.md) says what
each one does. Run `scripts/check.sh` before you send a change.

## License

GPL-3.0-or-later, see [COPYING](COPYING). The Lexend typeface is under the SIL Open Font License
(`app/data/fonts/LICENSE-Lexend.txt`).

The names of places are from [GeoNames](https://www.geonames.org), under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/); we left out small places and parts of
cities. The outlines on the map are from [Natural Earth](https://www.naturalearthdata.com), in the
public domain, with the borders of India as on its official maps. The street map is © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright).
