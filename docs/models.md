# Your own models

Yaad comes without models and works without them. A model you add can name what is in your
photos, write captions and read text. What it says goes into search, the Details panel and
Things and Text.

## Using one

Open Preferences → Models. There are three jobs: Things (tags), Text in Photos and Captions. Press
Change… beside a job and choose one of these:

- A model you added. Press Add… and choose its folder. Yaad copies it to
  `~/.local/share/yaad/models/`.
- Local Server: a vision model in Ollama, LM Studio, llama.cpp or another app that answers on
  `/v1/chat/completions`. Give its address and, if it has more than one model, the model's name.
  The address has to be on this computer, so your photos stay here.
- Off.

The model looks at your photos in the background, newest first. One model can do several jobs.
Yaad keeps what each model said, so changing back is quick. Remove also deletes what that model
said, and Smart Features → What Yaad Has Learned clears all of it. Your photos are never changed.

A model that is a program can do everything you can do on this computer. Only add one you trust.
None is started until you choose it for a job.

`examples/read-text` is one to start from: it reads text with Tesseract.

## People

Finding and knowing faces takes two networks that work together, so it isn't one of the jobs above.
The People page offers the download, and Preferences → Models → People has the choices:

| | Download | Licence |
| --- | --- | --- |
| [YuNet](https://huggingface.co/opencv/face_detection_yunet) finds the faces | 0.2 MB | MIT |
| [SFace](https://huggingface.co/opencv/face_recognition_sface) knows them apart. Quick on every computer | 39 MB | Apache 2.0 |
| [AuraFace](https://huggingface.co/fal/AuraFace-v1) does the same. Larger and much slower | 261 MB | Apache 2.0 |

Yaad asks huggingface.co for these files only, after you press the button, and checks the SHA-256 sum
of each. They go to `~/.local/share/yaad/faces/`. Nothing about your photos is sent.

Which faces belong together is a guess. When Yaad isn't sure, the People page asks. If a photo shows
somebody else, open the person, select the photo and press "Not …": that face won't go back there.
Faces, names and answers are in `~/.local/share/yaad/library.db`, and Smart Features → What Yaad Has
Learned deletes all of them.

## Search in your own words

"Dog in the snow" can find a photo that nobody described. One network looks at each photo once, in
the background, and another one reads what you type. The search page offers the download, and
Preferences → Models → Search has the choices:

| | Download | Licence |
| --- | --- | --- |
| [SigLIP 2 Base](https://huggingface.co/onnx-community/siglip2-base-patch32-256-ONNX) | 358 MB | Apache 2.0 |
| [SigLIP 2 Base, Fine](https://huggingface.co/onnx-community/siglip2-base-patch16-256-ONNX) sees smaller things, with about four times the work for each photo | 351 MB | Apache 2.0 |

They need ONNX Runtime (see below). The files come from huggingface.co after you press the button, are
checked in the same way, and go to `~/.local/share/yaad/search/`. Photos and searches stay on this
computer.

- Dates, people and places still have to be right: "Bruno at the beach 2025" shows only photos of
  Bruno from 2025.
- Photos where a name, tag or caption has the word come first, then those that look like it.
- Match, on the same page in Preferences, sets how close a photo must be.
- It understands English best.

Yaad keeps 768 bytes for each photo in `library.db`. What Yaad Has Learned deletes them.

## Making one

A folder with letters, digits, `-` and `_` in its name (at most 64), holding `model.json`:

| Key | |
| --- | --- |
| `protocol` | `1` |
| `name` | What people see |
| `about` | One line about it |
| `does` | Any of `tags`, `caption`, `text` |
| `run` *or* `onnx` | How to run it, see below |

Files and folders only, no links. Try it without the app:

```sh
yaad-brick model check my-model            # reads model.json, runs nothing
yaad-brick model try my-model photo.jpg    # what it says about a photo
```

### An ONNX file

For an image classifier. It runs inside Yaad, on the processor, and is only numbers: it can't
read files or use the internet.

[ONNX Runtime](https://onnxruntime.ai) runs it. When you build Yaad yourself,
`scripts/get-onnxruntime.sh` fetches it. If it isn't there, Yaad looks for version 1.17 or later in
the system's folders, and without any it uses its own engine, which takes more than twice the time.
To use another copy, set `ORT_DYLIB_PATH` to its `libonnxruntime.so`.
`yaad-brick model try` says which one did the work.

```json
{
  "protocol": 1,
  "name": "Scenes",
  "about": "365 kinds of place.",
  "does": ["tags"],
  "onnx": {
    "file": "scenes.onnx",
    "labels": "labels.txt",
    "size": 224,
    "mean": [0.485, 0.456, 0.406],
    "std": [0.229, 0.224, 0.225],
    "layout": "nchw",
    "output": "softmax",
    "threshold": 0.5
  }
}
```

- `labels` has one label per line, in the order of the output. Leave a line empty to never use
  that label.
- The photo is cropped to a `size` × `size` square, scaled to 0…1, then `(value - mean) / std`.
- `layout` is `nchw` (the default) or `nhwc`.
- `output` says what the numbers are: `softmax` (raw scores, one is right; the default),
  `sigmoid` (raw scores, any number are right) or `ready` (already 0…1).

### A program

Any language, any engine. `run` is a file in the folder, and executable. Yaad starts it when
there are photos to see, and closes its standard input when it's done. One JSON object per line:

```
→ {"id": 1, "cmd": "look", "arg": {"path": "/…/for-models.jpg"}}
← {"id": 1, "ok": true, "data": {"tags": ["Dog", "Beach"], "caption": "A dog on a beach", "text": ""}}
← {"id": 1, "ok": false, "error": "what went wrong, for a person to read"}
```

- The path is an upright JPEG copy, at most 1600 pixels on its longest side. It's overwritten for
  the next photo.
- Leave out what you don't know. At most 20 tags are kept.
- Answer in order, one line each, and flush. Standard error is for your own messages.
- There are five minutes for a photo. After three failures in a row, Yaad stops the model until
  there are new photos.
