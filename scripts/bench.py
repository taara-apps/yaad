#!/usr/bin/env python3
"""How fast is Yaad with a large library, and how much does it ask of the computer?

    cargo build --release
    scripts/bench.py FOLDER        # makes test photos there the first time

Starts the app by itself in a hidden window (needs Xvfb, openbox, xdotool,
ImageMagick and Python's Pillow and piexif) with a home of its own: your photos
and settings are not touched. The goals below are for a computer with four
cores and no graphics card. Each result between "full" and "none" counts in part.
"""
import io, os, random, re, shutil, signal, sqlite3, subprocess as sp, sys, time
from datetime import datetime, timedelta
from pathlib import Path

import piexif
from PIL import Image, ImageDraw, ImageFilter

PHOTOS = 20_000
#        name                                              unit  full   none  points
GOALS = {
    "first":  ("20,000 new photos: found and looked at",   "s",    90,   240,  10),
    "start":  ("start until the photos are there",         "s",   1.0,   4.0,  10),
    "idle":   ("processor use when nothing happens",       "%",   0.2,   3.0,  10),
    "memory": ("most memory ever used, after all of this",  "MB",  350,   900,  15),
    "scroll": ("work for a frame while scrolling, p95",    "ms", 16.7,  50.0,  10),
    "empty":  ("empty places 0.5 s after a fast scroll",   "%",     0,    20,  10),
    "resize": ("longest wait while the window is resized", "ms",  100,   600,  10),
    "search": ("longest wait while typing a search",       "ms",  100,   600,  10),
    "mark":   ("longest wait after making a favourite",    "ms",  100,   600,   5),
    "jump":   ("from a click on a year to its photos",     "ms",  700,  2500,   5),
    "open":   ("a 24 megapixel photo is sharp",            "ms",  500,  2000,   5),
}
PAGE, MISSING = bytes((241, 243, 245)), bytes((228, 232, 235))
DISPLAY, W, H = ":87", 1280, 860
APP = os.environ.get("YAAD", Path(__file__).resolve().parent.parent / "target/release/yaad")


def make(folder):
    """Photos of coloured shapes in all formats, with dates over 16 years."""
    random.seed(1)
    pictures = []
    for n in range(60):
        w, h = random.choice([(1200, 800), (800, 1200), (1200, 900), (900, 1200), (1200, 675), (1000, 1000), (1600, 640)])
        img = Image.new("RGB", (w, h), tuple(random.randrange(40, 220) for _ in "rgb"))
        d = ImageDraw.Draw(img)
        for _ in range(30):
            x, y, r = random.randrange(w), random.randrange(h), random.randrange(30, 300)
            d.ellipse((x - r, y - r, x + r, y + r), fill=tuple(random.randrange(256) for _ in "rgb"))
        out = io.BytesIO()
        img.filter(ImageFilter.GaussianBlur(3)).save(out, "JPEG", quality=70)
        pictures.append(out.getvalue())
    t = datetime(2010, 1, 1)
    for n in range(PHOTOS):
        t += timedelta(minutes=random.expovariate(1 / 420))
        to = folder / f"{t.year}/{t.month:02}"
        to.mkdir(parents=True, exist_ok=True)
        when = piexif.dump({"Exif": {36867: f"{t:%Y:%m:%d %H:%M:%S}".encode()}})
        piexif.insert(when, pictures[n % 60], str(to / f"{n}.jpg"))
    big = Image.effect_noise((750, 500), 60).convert("RGB").resize((6000, 4000))
    big.save(folder / "large.jpg", quality=92, exif=piexif.dump({"Exif": {36867: b"2027:01:01 12:00:00"}}))


def share(img, *colours):
    """How much of a picture has one of these colours."""
    px = img.tobytes()
    return sum(px[i:i + 3] in colours for i in range(0, len(px), 3)) * 3 / len(px)


class App:
    def __init__(self, home, photos):
        self.home, self.log = home, home / "log"
        config = home / ".config/yaad/settings.json"
        config.parent.mkdir(parents=True, exist_ok=True)
        config.write_text('{"folder":"%s","style":"light","updates":false}' % photos)
        self.env = {**os.environ, "HOME": str(home), "DISPLAY": DISPLAY, "XDG_RUNTIME_DIR": str(home), "YAAD_TIMES": "1",
                    "GDK_BACKEND": "x11", "GSK_RENDERER": "cairo", "GTK_A11Y": "none", "DBUS_SESSION_BUS_ADDRESS": "disabled:"}
        for k in ("XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"):
            self.env.pop(k, None)

    def start(self):
        self.began = time.time()
        self.p = sp.Popen([APP], env=self.env, stdout=sp.DEVNULL, stderr=self.log.open("w"))

    def stop(self):
        self.p.terminate()
        self.p.wait()
        time.sleep(0.3)

    def x(self, *a):
        return sp.run(["xdotool", *map(str, a)], env=self.env, capture_output=True, text=True).stdout.split()

    def window(self):
        self.w = self.x("search", "--sync", "--onlyvisible", "--name", "Yaad")[-1]
        self.x("windowsize", self.w, W, H)
        time.sleep(1)

    def cpu(self):
        f = Path(f"/proc/{self.p.pid}/stat").read_text().rsplit(")", 1)[1].split()
        return (int(f[11]) + int(f[12])) / os.sysconf("SC_CLK_TCK")

    def quiet(self):
        """Wait until it has nothing to do."""
        while True:
            a = self.cpu()
            time.sleep(1)
            if self.cpu() - a < 0.02:
                return

    def times(self, since=0.0):
        """What the app said about itself: (when, what, milliseconds)."""
        found = re.findall(r"^time (\S+) (\w+) (\S+)$", self.log.read_text(), re.M)
        return [(float(a), b, float(c)) for a, b, c in found if float(a) >= since]

    def shot(self):
        raw = sp.run(["import", "-window", self.w, "png:-"], env=self.env, capture_output=True).stdout
        return Image.open(io.BytesIO(raw)).convert("RGB")

    def empty(self):
        """How much of the photos' part of the window has the colour of a missing photo."""
        return 100 * share(self.shot().crop((340, 80, W - 70, H - 20)), MISSING)


def photos_there(app):
    """Seconds from the start until no place for a photo is empty."""
    while time.time() - app.began < 30:
        try:
            app.w = app.x("search", "--onlyvisible", "--name", "Yaad")[-1]
            now = time.time()
            img = app.shot()
            view = img.crop((340, 160, img.width - 80, img.height - 40))
            if share(view, PAGE) < 0.9 and share(view, MISSING) < 0.01:
                return now - app.began
        except (IndexError, OSError):
            pass
        time.sleep(0.05)
    return 30


def still(app, seconds):
    """Milliseconds until the picture is the final one, with no photo missing."""
    began, shots = time.time(), []
    while time.time() - began < seconds:
        now = time.time()
        shots.append((now, app.shot().crop((290, 80, W - 70, H - 20)).tobytes()))
    done = next(t for t, s in shots if s == shots[-1][1])
    return (done - began) * 1000


def measure(base):
    got = {}
    photos, home = base / "photos", base / "home"
    if not (base / "made").exists():
        print("Making test photos…", flush=True)
        make(photos)
        (base / "made").touch()
    shutil.rmtree(home, ignore_errors=True)
    home.mkdir()
    app = App(home, photos)

    app.start()
    time.sleep(3)
    app.window()
    app.quiet()
    got["first"] = time.time() - app.began - 1
    app.stop()
    db = sqlite3.connect(home / ".local/share/yaad/library.db")
    there = db.execute("SELECT count(*), count(hash) FROM photos WHERE NOT missing").fetchone()
    if there != (PHOTOS + 1, PHOTOS + 1):
        sys.exit(f"Only {there} of {PHOTOS + 1} photos were found and looked at")

    starts = []
    for _ in range(3):
        app.start()
        starts.append(photos_there(app))
        app.window()
        app.quiet()
        if len(starts) < 3:
            app.stop()
    got["start"] = sorted(starts)[1]

    a = app.cpu()
    time.sleep(5)
    got["idle"] = (app.cpu() - a) / 5 * 100

    app.x("mousemove", "--window", app.w, 700, 500)
    since, empty = time.time(), []
    for _ in range(4):
        for _ in range(60):
            app.x("click", 5)
        time.sleep(0.5)
        empty.append(app.empty())
    app.x("click", 1)  # opens a photo: decoding shows in "memory" too
    time.sleep(1)
    app.x("key", "Escape")
    time.sleep(0.5)
    frames = sorted(t for w, k, t in app.times(since) if k == "frame")
    got["scroll"] = frames[int(len(frames) * 0.95)]
    got["empty"] = max(empty)
    since = time.time()
    for i in range(30):
        app.x("windowsize", app.w, W + i * 8, H)
        time.sleep(0.03)
    time.sleep(1)
    app.x("windowsize", app.w, W, H)
    time.sleep(1)
    got["resize"] = max(t for _, k, t in app.times(since) if k in ("resize", "draw", "frame"))

    since = time.time()
    app.x("key", "ctrl+f")
    time.sleep(0.5)
    app.x("type", "--delay", 90, "march 2019")
    time.sleep(1)
    got["search"] = max(t for _, k, t in app.times(since) if k in ("draw", "frame"))
    app.shot().save(base / "search.png")
    app.x("key", "Escape")
    time.sleep(1)

    app.x("mousemove", "--window", app.w, W - 32, 480, "click", 1)  # a year on the right
    got["jump"] = still(app, 3)
    app.shot().save(base / "jump.png")

    app.x("mousemove", "--window", app.w, 420, 350, "click", 1)
    time.sleep(1)
    since = time.time()
    app.x("key", "f")
    time.sleep(1)
    app.x("key", "f")
    time.sleep(1)
    got["mark"] = max(t for _, k, t in app.times(since) if k in ("change", "reload", "draw", "frame"))
    got["memory"] = int(re.search(r"VmHWM:\s+(\d+)", Path(f"/proc/{app.p.pid}/status").read_text())[1]) / 1024
    app.stop()

    app.start()
    photos_there(app)
    app.window()
    since = time.time()
    app.x("mousemove", "--window", app.w, 420, 250, "click", 1)
    time.sleep(3)
    got["open"] = max((t for _, k, t in app.times(since) if k == "open"), default=9999)
    app.shot().save(base / "open.png")
    app.stop()
    return got


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    base = Path(sys.argv[1]).resolve()
    base.mkdir(parents=True, exist_ok=True)
    x = sp.Popen(["Xvfb", DISPLAY, "-screen", "0", "1700x1000x24"], stderr=sp.DEVNULL)
    time.sleep(1)
    wm = sp.Popen(["openbox"], env={**os.environ, "DISPLAY": DISPLAY}, stderr=sp.DEVNULL)
    try:
        got = measure(base)
    finally:
        wm.send_signal(signal.SIGTERM)
        x.send_signal(signal.SIGTERM)
    total = 0
    for key, (name, unit, full, none, points) in GOALS.items():
        part = min(1, max(0, (none - got[key]) / (none - full)))
        total += part * points
        print(f"{name:42} {got[key]:7.1f} {unit:2}  goal {full:g}  {part * points:5.1f} of {points}")
    print(f"{'Score':42} {total:.0f} of 100")


main()
