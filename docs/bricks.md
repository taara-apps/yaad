# The bricks

Yaad is built like Lego. Each brick does one job and knows nothing of the others. The app and the
command-line tool put them together.

| Brick | Job | Works alone |
| --- | --- | --- |
| `scan` | Finds photos and videos; reads date, place, camera, length | `yaad-brick scan ~/Pictures` |
| `thumb` | Small upright copies, and their cache | `yaad-brick thumb a.jpg 512 small.jpg` |
| `library` | Remembers photos, favourites, albums, Trash, people, what was learned | SQLite file |
| `query` | Understands a search | `yaad-brick query beach in summer` |
| `layout` | Places photos of any shape so that they fill the width | `yaad-brick layout 1000 1.5 0.67 1.5` |
| `faces` | Finds faces, lines them up, and puts one person's together; `models` runs the networks | `yaad-brick faces yunet.onnx sface.onnx 0.45 *.jpg` |
| `fetch` | Downloads a file of which the size and SHA-256 sum are known | `yaad-brick fetch URL SIZE SUM FILE` |
| `choose` | Looks at the computer: how hard models may work, and if it's too hot for them | `yaad-brick computer` |
| `edit` | Changes a copy of a photo: light, colours, crop, turns, marks, and the best crop | `yaad-brick edit a.jpg b.jpg light=20 ratio=1` |
| `objects` | Finds things in a photo, and makes the hole where one was; `models` runs the networks | `yaad-brick remove SEG.onnx MIGAN.onnx dog a.jpg b.jpg` |
| `copy` | Writes the date, camera and place into a copy, or takes the place out of a photo or video | `yaad-brick safe a.jpg b.jpg` |
| `import` | Copies photos from a card or a folder, without those that are there already | `yaad-brick import /media/card ~/Pictures` |
| `labels` | Writes names, tags and places to an XMP file, and knows the files that others made | `cargo test -p yaad-labels` |
| `vault` | Keeps files behind a password, in the [age](https://age-encryption.org) format, so other programs can open them too | `cargo test -p yaad-vault` |
| `film` | Takes a picture out of a video, or makes a new video from a part of it, with GStreamer | `yaad-brick film a.mp4 512 a.jpg` |
| `raw` | Makes a picture from what the sensor of a camera saw | `yaad-brick develop a.nef 2560 a.jpg` |
| `place` | What a place is called, and the outlines of the world, without the internet | `yaad-brick place 45.42 -75.70` |
| `streets` | Pieces of the street map from openstreetmap.org, kept for a month | A folder of pictures |
| `memory` | Finds trips, full days, birthdays and what happened this week in other years | `yaad-brick memory ~/Pictures` |
| `tidy` | Colours, sharpness, blur, likeness, without a model | `yaad-brick look a.jpg` |
| `update` | Asks github.com for a newer version, when told to | `yaad-brick update` |
| `meaning` | Turns words and photos into numbers and compares them; `models` runs the networks | `yaad-brick find SEE.onnx READ.onnx tokenizer.model "red boat" *.jpg` |
| `models` | Runs the models people add | `yaad-brick model try my-model a.jpg` |

## Rules

1. A brick never depends on another brick, nor on GTK. `scripts/check.sh` fails if one does.
2. A brick takes and gives plain values. It has no settings, and shows nothing.
3. If a brick can't do its job, the rest goes on: no models, no tags; no watcher, no new photos
   until the next start.
4. Photos are only ever read. Files leave the folder in one way: from Yaad's Trash, after 30
   days or when a person empties it, to the computer's own Trash.

## A new brick

Make `bricks/<name>` with its own tests, give it a command in `cli/src/main.rs`, and join it to the
app in `app/src/work.rs` (background) or `app/src/ui.rs` (window).
