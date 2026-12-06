#!/usr/bin/env python3
"""Record the README demo GIF by running the real `fmn` in a scripted terminal.

Usage:
    pip install pyte pillow
    python3 scripts/record-demo.py [--fmn target/release/fmn] [--out docs/assets/demo.gif]

Each command is typed out, then run in a pseudo-terminal in a fresh temporary
directory, so the output and the timings are real. A `pyte` screen emulates the
terminal and Pillow draws each frame. Pauses longer than MAX_WAIT seconds are
shortened so the GIF stays short; the first command that loads a model is
the one most likely to be shortened.
"""

import argparse
import fcntl
import os
import pty
import random
import select
import shutil
import struct
import subprocess
import termios
import tempfile
import time
from pathlib import Path

import pyte
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]

COLS, ROWS = 88, 17
FONT_SIZE = 15
PAD = 18
TITLE_BAR = 30
MAX_WAIT = 1.2
TYPE_DELAY = (0.025, 0.06)

# Scenes: each is a list of commands. The screen is cleared between scenes.
SCENES = [
    [
        'fmn remember "The user doesn\'t like busy cafés, we should only recommend quiet ones"',
        'fmn remember "Deploys go out on Tuesdays after the 10am standup"',
        'fmn remember "Sam is allergic to peanuts, check menus before booking"',
        'fmn remember "The staging database is reset every Sunday night"',
        "fmn recall \"Where should we go for a quiet coffee?\" | jq '.[0]'",
    ],
    [
        "fmn recall --rerank \"what should I avoid when cooking for Sam?\" | jq -r '.[:3][].text'",
        "fmn recall \"when can I ship to production?\" | jq -r '.[0].text'",
    ],
]

FONT_DIR = Path("/usr/share/fonts/truetype/jetbrains-mono")
FONT_FALLBACK = Path("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf")

BG = (24, 25, 33)
FG = (220, 223, 228)
CHROME = (36, 38, 48)
PROMPT = (126, 200, 160)
COLORS = {
    "black": (60, 63, 76),
    "red": (240, 113, 120),
    "green": (166, 218, 149),
    "brown": (238, 212, 159),
    "yellow": (238, 212, 159),
    "blue": (138, 173, 244),
    "magenta": (198, 160, 246),
    "cyan": (139, 213, 202),
    "white": (220, 223, 228),
    "brightblack": (110, 115, 141),
    "brightred": (240, 113, 120),
    "brightgreen": (166, 218, 149),
    "brightyellow": (238, 212, 159),
    "brightblue": (138, 173, 244),
    "brightmagenta": (198, 160, 246),
    "brightcyan": (139, 213, 202),
    "brightwhite": (255, 255, 255),
}


def load_fonts():
    regular = FONT_DIR / "JetBrainsMono-Regular.ttf"
    bold = FONT_DIR / "JetBrainsMono-Bold.ttf"
    if not regular.exists():
        regular = bold = FONT_FALLBACK
    return ImageFont.truetype(str(regular), FONT_SIZE), ImageFont.truetype(str(bold), FONT_SIZE)


class Recorder:
    def __init__(self, workdir, env):
        self.screen = pyte.Screen(COLS, ROWS)
        self.stream = pyte.ByteStream(self.screen)
        self.workdir = workdir
        self.env = env
        self.frames = []  # (image, seconds)
        self.font, self.bold = load_fonts()
        box = self.font.getbbox("M")
        self.cell_w = round(self.font.getlength("M"))
        self.cell_h = round((box[3] - box[1]) * 1.75)
        self.width = PAD * 2 + COLS * self.cell_w
        self.height = TITLE_BAR + PAD * 2 + ROWS * self.cell_h
        self.last = None

    def feed(self, data):
        self.stream.feed(data)

    def snap(self, hold):
        """Add the current screen as a frame shown for `hold` seconds."""
        image = self.render()
        if self.last is not None and image.tobytes() == self.last.tobytes():
            frame, seconds = self.frames[-1]
            self.frames[-1] = (frame, seconds + hold)
            return
        self.frames.append((image, hold))
        self.last = image

    def color(self, name, default):
        if name == "default":
            return default
        if name in COLORS:
            return COLORS[name]
        try:
            return tuple(int(name[i : i + 2], 16) for i in (0, 2, 4))
        except ValueError:
            return default

    def render(self, cursor=True):
        image = Image.new("RGB", (self.width, self.height), BG)
        draw = ImageDraw.Draw(image)
        draw.rectangle([0, 0, self.width, TITLE_BAR], fill=CHROME)
        for i, dot in enumerate([(237, 106, 94), (245, 191, 79), (98, 197, 84)]):
            x, y = 16 + i * 20, TITLE_BAR // 2
            draw.ellipse([x - 6, y - 6, x + 6, y + 6], fill=dot)
        title = "fmn — forgetmenot"
        draw.text(
            ((self.width - self.font.getlength(title)) / 2, TITLE_BAR / 2),
            title,
            fill=COLORS["brightblack"],
            font=self.font,
            anchor="lm",
        )
        top = TITLE_BAR + PAD
        for row in range(ROWS):
            line = self.screen.buffer[row]
            y = top + row * self.cell_h + self.cell_h // 2
            for col in range(COLS):
                char = line[col]
                if char.data in ("", " ") and char.bg == "default":
                    continue
                x = PAD + col * self.cell_w
                fg = self.color(char.fg, FG)
                bg = self.color(char.bg, BG)
                if char.reverse:
                    fg, bg = bg, fg
                if bg != BG:
                    draw.rectangle(
                        [x, y - self.cell_h // 2, x + self.cell_w, y + self.cell_h // 2], fill=bg
                    )
                draw.text(
                    (x, y), char.data, fill=fg, font=self.bold if char.bold else self.font, anchor="lm"
                )
        if cursor and not self.screen.cursor.hidden:
            x = PAD + self.screen.cursor.x * self.cell_w
            y = top + self.screen.cursor.y * self.cell_h
            draw.rectangle([x, y + 2, x + self.cell_w - 1, y + self.cell_h - 2], fill=FG)
        return image

    def prompt(self):
        self.feed(b"\x1b[1;32m$\x1b[0m ")

    def type(self, text):
        for ch in text:
            self.feed(ch.encode())
            self.snap(random.uniform(*TYPE_DELAY))

    def run(self, command):
        """Run `command` in a pseudo-terminal and record its output as it arrives."""
        pid, fd = pty.fork()
        if pid == 0:
            os.chdir(self.workdir)
            os.execve("/bin/sh", ["/bin/sh", "-c", command], self.env)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
        os.set_blocking(fd, False)
        started = last = time.monotonic()
        while True:
            ready, _, _ = select.select([fd], [], [], 0.05)
            chunk = b""
            if ready:
                try:
                    chunk = os.read(fd, 65536)
                except OSError:
                    chunk = None
                if not chunk:
                    break
            now = time.monotonic()
            if chunk:
                self.snap(min(now - last, MAX_WAIT))
                self.feed(chunk)
                last = now
        _, status = os.waitpid(pid, 0)
        if os.waitstatus_to_exitcode(status) != 0:
            raise SystemExit(f"command failed: {command}")
        self.snap(min(time.monotonic() - last, MAX_WAIT))
        print(f"{time.monotonic() - started:5.2f}s  {command}")


def save_gif(frames, path):
    palette_source = frames[-1][0]
    palette = palette_source.quantize(colors=64, method=Image.Quantize.MEDIANCUT)
    images, durations = [], []
    for image, seconds in frames:
        images.append(image.quantize(palette=palette, dither=Image.Dither.NONE))
        durations.append(max(20, round(seconds * 1000 / 10) * 10))
    images[0].save(
        path,
        save_all=True,
        append_images=images[1:],
        duration=durations,
        loop=0,
        optimize=True,
        disposal=1,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--fmn", default=ROOT / "target/release/fmn", type=Path)
    parser.add_argument("--out", default=ROOT / "docs/assets/demo.gif", type=Path)
    parser.add_argument("--seed", default=7, type=int)
    args = parser.parse_args()
    random.seed(args.seed)

    if not shutil.which("jq"):
        raise SystemExit("jq is required")
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        (tmp / "bin").mkdir()
        shutil.copy(args.fmn.resolve(), tmp / "bin/fmn")
        work = tmp / "work"
        work.mkdir()
        env = {
            "PATH": f"{tmp / 'bin'}:/usr/local/bin:/usr/bin:/bin",
            "HOME": str(tmp),
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "COLUMNS": str(COLS),
            "LINES": str(ROWS),
        }
        rec = Recorder(work, env)
        # Load the models once so the page cache is warm, as it is after first use.
        subprocess.run(["fmn", "--db", str(tmp / "warm"), "recall", "warm up"], env=env,
                       cwd=work, check=True, capture_output=True)

        for index, scene in enumerate(SCENES):
            if index:
                rec.feed(b"\x1b[2J\x1b[H")
            for command in scene:
                rec.prompt()
                rec.snap(0.6)
                rec.type(command)
                rec.snap(0.35)
                rec.feed(b"\r\n")
                rec.run(command)
            rec.prompt()
            rec.snap(3.0)

        args.out.parent.mkdir(parents=True, exist_ok=True)
        save_gif(rec.frames, args.out)
        size = args.out.stat().st_size / 1024
        print(f"wrote {args.out} ({len(rec.frames)} frames, {size:.0f} KiB, {rec.width}x{rec.height})")


if __name__ == "__main__":
    main()
