#!/usr/bin/env python3
"""How good is Yaad with a large library? Three marks, each from 0 to 100:

    Speed   do I have to wait?
    Load    does my computer notice it?
    Trust   does it show the right thing, and keep my photos safe?

In Speed and Load, 50 is good, and 100 is so little that nobody can notice it.
Trust is the part of the checks that it passes. The score is the lowest of
the three: being quick doesn't make up for being wrong.

    cargo build --release
    scripts/bench.py FOLDER        # makes test photos there the first time

Starts the app by itself in a hidden window (needs Xvfb, openbox, xdotool,
ImageMagick and Python's Pillow, piexif and pillow-heif) with a home of its
own: your photos and settings are not touched. The marks are for a computer
with four cores and no graphics card.
"""
import io, math, os, random, re, shutil, signal, sqlite3, struct, subprocess as sp, sys, time
from datetime import datetime, timedelta
from pathlib import Path

import piexif
import pillow_heif
from PIL import Image, ImageDraw, ImageFilter

PHOTOS = 20_000
MARKS = {  #  what it is                                          unit   100    50
    "Speed": {
        "start":  ("start until the photos are there",            "s",  0.15,    1),
        "scroll": ("work for a frame while scrolling, p95",       "ms",    4, 16.7),
        "resize": ("longest wait while the window is resized",    "ms", 16.7,  100),
        "search": ("longest wait while typing a search",          "ms", 16.7,  100),
        "mark":   ("longest wait after making a favourite",       "ms", 16.7,  100),
        "jump":   ("from a click on a year to its photos",        "ms",  100,  700),
        "jpeg":   ("a JPEG of 24 megapixels is sharp",            "ms",   50,  500),
        "heic":   ("a HEIC of 24 megapixels is sharp",            "ms",   50,  500),
        "raw":    ("a RAW of 24 megapixels is developed",         "ms",  200, 2000),
    },
    "Load": {
        "work":   ("processor time for 20,000 new photos",        "s",    10,  100),
        "idle":   ("processor use when nothing happens",          "%",  0.05,  0.5),
        "rest":   ("memory in use after browsing",                "MB",  100,  300),
        "peak":   ("most memory ever used",                       "MB",  150,  500),
        "disk":   ("what it keeps on the disk",                   "MB",   20,  200),
        "size":   ("the program itself",                          "MB",   15,  100),
    },
}
RED, BLUE = (200, 40, 40), (40, 40, 200)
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


def make_special(folder):
    """One photo of 24 megapixels in each kind of file, red on the left and
    blue on the right, and some files that are broken."""
    exif = lambda day: piexif.dump({"Exif": {36867: f"2027:01:{day:02} 12:00:00".encode()}})
    folder.mkdir(parents=True, exist_ok=True)
    big = Image.effect_noise((750, 500), 60).convert("RGB").resize((6000, 4000)).convert("RGB").resize((6000, 4000))
    big = Image.blend(big, Image.new("RGB", (6000, 4000), RED), 0.7)
    big.paste(Image.blend(big.crop((3000, 0, 6000, 4000)), Image.new("RGB", (3000, 4000), BLUE), 0.9), (3000, 0))
    big.save(folder / "large.jpg", quality=92, exif=exif(3))
    pillow_heif.from_pillow(big).save(folder / "phone.heic", quality=80, exif=exif(2))
    big.save(folder / "camera.jpg", quality=92, exif=exif(1))
    (folder / "camera.dng").write_bytes(dng(6000, 4000))
    (folder / "broken.jpg").write_bytes(b"\xff\xd8\xff" + bytes(5000))
    (folder / "broken.heic").write_bytes((folder / "phone.heic").read_bytes()[:300])
    (folder / "broken.nef").write_bytes(b"II*\0" + b"\xff" * 5000)
    (folder / "words.png").write_text("not a picture")


def dng(w, h):
    """What a sensor saw: red on the left, blue on the right."""
    def row(y):
        left, right = ([40000, 4000], [4000, 4000]) if y == 0 else ([4000, 4000], [4000, 40000])
        return struct.pack("<2H", *left) * (w // 4) + struct.pack("<2H", *right) * (w // 4)
    pixels = (row(0) + row(1)) * (h // 2)
    matrix = [3240454, -1537139, -498531, -969266, 1876011, 41556, 55643, -204026, 1057225]
    L, S, A, B, Q, I = 4, 3, 2, 1, 5, 10
    tags = [(254, L, [0]), (256, L, [w]), (257, L, [h]), (258, S, [16]), (259, S, [1]), (262, S, [32803]),
            (271, A, b"Yaad\0"), (272, A, b"Test\0"), (273, L, [0]), (274, S, [1]), (277, S, [1]), (278, L, [h]),
            (279, L, [len(pixels)]), (33421, S, [2, 2]), (33422, B, bytes([0, 1, 1, 2])), (50706, B, bytes([1, 4, 0, 0])),
            (50708, A, b"Yaad Test\0"), (50714, S, [0]), (50717, L, [65535]),
            (50721, I, [n for m in matrix for n in (m, 1000000)]), (50728, Q, [1] * 6), (50778, S, [21])]
    form = {L: "I", S: "H", Q: "I", I: "i"}
    data = [d if isinstance(d, bytes) else struct.pack(f"<{len(d)}{form[k]}", *d) for _, k, d in tags]
    more = 8 + 2 + len(tags) * 12 + 4
    start = more + sum(len(d) + len(d) % 2 for d in data if len(d) > 4)
    data[8] = struct.pack("<I", start)
    head, tail = struct.pack("<2sHIH", b"II", 42, 8, len(tags)), b""
    for (tag, kind, d), raw in zip(tags, data):
        many = len(d) // 2 if kind in (Q, I) else len(d)
        head += struct.pack("<HHI", tag, kind, many)
        if len(raw) > 4:
            head += struct.pack("<I", more + len(tail))
            tail += raw + bytes(len(raw) % 2)
        else:
            head += raw.ljust(4, b"\0")
    return head + bytes(4) + tail + pixels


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

    def memory(self, what):
        return int(re.search(what + r":\s+(\d+)", Path(f"/proc/{self.p.pid}/status").read_text())[1]) / 1024

    def with_children(self, seconds):
        """The most memory that it and the programs it started had at one time."""
        most, until = 0, time.time() + seconds
        while time.time() < until:
            ids = [self.p.pid, *map(int, Path(f"/proc/{self.p.pid}/task/{self.p.pid}/children").read_text().split())]
            now = 0
            for i in ids:
                try:
                    now += int(re.search(r"VmRSS:\s+(\d+)", Path(f"/proc/{i}/status").read_text())[1]) / 1024
                except (OSError, TypeError):
                    pass  # it's gone
            most = max(most, now)
            time.sleep(0.02)
        return most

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


def red_and_blue(app):
    """Does the photo that is open have the right colours in the right places?"""
    img = app.shot()
    a, b = img.getpixel((250, 430)), img.getpixel((720, 430))
    return a[0] > a[2] + 60 and b[2] > b[0] + 60


def all_files(folder):
    return sorted((str(f), f.stat().st_size, f.stat().st_mtime_ns) for f in folder.rglob("*") if f.is_file())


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


def still(app, seconds, *how):
    """Milliseconds from this click until the picture is the final one, with
    no photo missing."""
    began, shots = time.time(), []
    app.x(*how)
    while time.time() - began < seconds:
        now = time.time()
        shots.append((now, app.shot().crop((290, 80, W - 70, H - 20)).tobytes()))
    done = next(t for t, s in shots if s == shots[-1][1])
    return (done - began) * 1000


def measure(base):
    got, right = {}, {}
    photos, home = base / "photos", base / "home"
    if not (base / "made").exists():
        print("Making test photos…", flush=True)
        make(photos)
        (base / "made").touch()
    if not (photos / "special").exists():
        (photos / "large.jpg").unlink(missing_ok=True)
        make_special(photos / "special")
    shutil.rmtree(home, ignore_errors=True)
    home.mkdir()
    before = all_files(photos)
    app = App(home, photos)

    app.start()
    time.sleep(3)
    app.window()
    app.quiet()
    got["work"] = app.cpu()
    peak = app.memory("VmHWM")
    app.stop()
    db = sqlite3.connect(home / ".local/share/yaad/library.db")
    there = db.execute("SELECT count(*), count(hash) FROM photos WHERE NOT missing").fetchone()
    right["finds every photo, and no broken file"] = there[0] == PHOTOS + 4
    right["looks at each photo once, a RAW and its JPEG as one"] = there[1] == PHOTOS + 3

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
    right["no empty places half a second after a fast scroll"] = max(empty) == 0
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

    # A year on the right.
    got["jump"] = still(app, 3, "mousemove", "--window", app.w, W - 32, 480, "click", 1)
    app.shot().save(base / "jump.png")

    app.x("mousemove", "--window", app.w, 420, 350, "click", 1)
    time.sleep(1)
    since = time.time()
    app.x("key", "f")
    time.sleep(1)
    got["mark"] = max(t for _, k, t in app.times(since) if k in ("change", "reload", "draw", "frame"))
    app.x("key", "Escape")
    time.sleep(1)
    got["rest"] = app.memory("VmRSS")
    peak = max(peak, app.memory("VmHWM"))
    app.p.kill()  # as if the power went
    app.p.wait()
    kept = db.execute("SELECT count(*) FROM photos WHERE favourite").fetchone()[0]
    right["a favourite is kept when the power goes"] = kept == 1

    app.start()
    photos_there(app)
    app.window()
    for name, how in [
        ("jpeg", ("mousemove", "--window", app.w, 420, 250, "click", 1)),
        ("heic", ("key", "Right")),
        ("camera", ("key", "Right")),
        ("raw", ("mousemove", "--window", app.w, 110, 763, "click", 1)),
    ]:
        since = time.time()
        app.x(*how)
        peak = max(peak, app.with_children(3))
        opened = [t for _, k, t in app.times(since) if k == "open"]
        app.shot().save(base / f"{name}.png")
        if name != "camera":
            got[name] = max(opened, default=9999)
            right[f"a {name.upper()} photo has the right colours"] = bool(opened) and red_and_blue(app)
    right["still runs after all of this"] = app.p.poll() is None
    peak = max(peak, app.memory("VmHWM"))
    app.stop()
    right["the photos are as they were"] = all_files(photos) == before
    got["peak"] = peak
    kept = [f for part in (".cache", ".local") for f in (home / part).rglob("*") if f.is_file()]
    got["disk"] = sum(f.stat().st_size for f in kept) / 1e6
    got["size"] = Path(APP).stat().st_size / 1e6
    return got, right


def mark(value, best, good):
    """50 for good, 100 for best; half as much is always worth the same."""
    part = math.log(good / max(value, best)) / math.log(good / best)
    return max(0, 50 + 50 * part)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    base = Path(sys.argv[1]).resolve()
    base.mkdir(parents=True, exist_ok=True)
    x = sp.Popen(["Xvfb", DISPLAY, "-screen", "0", "1700x1000x24"], stderr=sp.DEVNULL)
    time.sleep(1)
    wm = sp.Popen(["openbox"], env={**os.environ, "DISPLAY": DISPLAY}, stderr=sp.DEVNULL)
    try:
        got, right = measure(base)
    finally:
        wm.send_signal(signal.SIGTERM)
        x.send_signal(signal.SIGTERM)
    totals = {}
    for kind, all_of_it in MARKS.items():
        print(f"\n{kind}")
        marks = []
        for key, (name, unit, best, good) in all_of_it.items():
            marks.append(mark(got[key], best, good))
            print(f"  {name:52} {got[key]:7.1f} {unit:3} {marks[-1]:4.0f}")
        totals[kind] = sum(marks) / len(marks)
    print("\nTrust")
    for name, good in right.items():
        print(f"  {name:52} {'yes' if good else 'NO':>7}")
    totals["Trust"] = 100 * sum(right.values()) / len(right)
    print("\n" + "   ".join(f"{kind} {n:.0f}" for kind, n in totals.items()))
    print(f"Score {min(totals.values()):.0f} of 100, for {min(totals, key=totals.get)}")


main()
