#!/usr/bin/env python3
"""Draws the animated demo in the README: putback-demo-dark.svg and -light.svg.

Run it again after changing anything here, such as the text:
    python3 assets/make-demo.py
The terminal text is what the real commands print.
"""

import base64
import random
from pathlib import Path
from xml.sax.saxutils import escape

HERE = Path(__file__).parent
LOOP = 15.0  # seconds
BLUE, SKY, RED = "#2F74FF", "#5CC8FF", "#F0524B"
THEMES = {
    "dark": dict(panel="#10161F", line="#2A3442", text="#F4F1EC", dim="#8B96A5", slot="#1A2330"),
    "light": dict(panel="#FFFFFF", line="#D0D7DE", text="#14171C", dim="#59636E", slot="#EEF2F7"),
}

# When things happen, in seconds.
TYPE_RM, SAVE, GONE, TYPE_CD, TYPE_PUTBACK, BACK, TYPE_LS, END = 0.8, 2.4, 4.3, 6.0, 8.2, 9.6, 11.6, 14.6

PHOTOS = ["cat", "hills", "home", "moon", "sea", "tree"]

# ---------- Helpers

CSS = []


def pct(t):
    return f"{100 * min(max(t, 0), LOOP) / LOOP:.2f}%"


def frames(name, *steps):
    """Keyframes from (seconds, css) pairs. The last one holds until the end."""
    steps = [(0, steps[0][1]), *steps, (LOOP, steps[-1][1])]
    CSS.append(f"@keyframes {name}{{" + "".join(f"{pct(t)}{{{css}}}" for t, css in steps) + "}")
    CSS.append(f".{name}{{animation-name:{name}}}")


def visible(name, start, end, fade=0.01):
    """Shown only from `start` to `end`."""
    frames(name, (start, "opacity:0"), (start + fade, "opacity:1"), (end, "opacity:1"), (end + fade, "opacity:0"))


def mono(x, y, text, fill, size=14, step=8.4, extra=""):
    return (
        f'<text x="{x}" y="{y}" fill="{fill}" font-size="{size}" textLength="{len(text) * step:.1f}" '
        f'xml:space="preserve" {extra}>{escape(text)}</text>'
    )


# ---------- Drawing

PX = 9
TILE_W, TILE_H = 12 * PX, 9 * PX
COLUMNS, ROWS = 12, 9  # pieces each photo breaks into
HOME = [(480 + c * 132, 92 + r * 91) for r in range(2) for c in range(3)]
STORE = [(487 + i * 62, 331) for i in range(6)]


def definitions():
    """Each photo twice: whole, and as a pattern to cut the pieces from.

    They are inside the SVG because GitHub does not load images it links to.
    """
    out = []
    for n, (name, (x, y)) in enumerate(zip(PHOTOS, HOME)):
        data = base64.b64encode((HERE / "demo-photos" / f"{name}.jpg").read_bytes()).decode()
        out.append(f'<image id="p{n}" width="{TILE_W}" height="{TILE_H}" href="data:image/jpeg;base64,{data}"/>')
        out.append(
            f'<pattern id="c{n}" patternUnits="userSpaceOnUse" x="{x}" y="{y}" width="{TILE_W}" height="{TILE_H}">'
            f'<use href="#p{n}"/></pattern>'
        )
    return "<defs>" + "".join(out) + "</defs>"


def shards():
    """The same photos in loose pieces, which fall when `rm` runs."""
    rng = random.Random(7)
    kinds = 12
    for k in range(kinds):
        dx, dy, turn = rng.randint(-46, 46), rng.randint(50, 130), rng.choice([-1, 1]) * rng.randint(60, 200)
        frames(
            f"f{k}",
            (GONE, "transform:none;opacity:1;animation-timing-function:cubic-bezier(.45,0,.9,.55)"),
            (GONE + 0.9, f"transform:translate({dx}px,{dy}px) rotate({turn}deg) scale(.5);opacity:0"),
            (LOOP - 0.02, f"transform:translate({dx}px,{dy}px) rotate({turn}deg) scale(.5);opacity:0"),
            (LOOP - 0.01, "transform:none;opacity:1"),
        )
    out = []
    for n, (hx, hy) in enumerate(HOME):
        pieces = []
        for y in range(ROWS):
            x = 0
            while x < COLUMNS:
                w = 2 if x < COLUMNS - 1 and rng.random() < 0.4 else 1
                delay = (n % 3) * 0.1 + x * 0.015 + rng.random() * 0.12
                pieces.append(
                    f'<rect class="f{rng.randrange(kinds)}" x="{hx + x * PX}" y="{hy + y * PX}" '
                    f'width="{w * PX}" height="{PX}" style="animation-delay:{delay:.2f}s"/>'
                )
                x += w
        out.append(f'<g fill="url(#c{n})">{"".join(pieces)}</g>')
    # Loose pieces show faint seams, so cover them until they start to fall.
    frames("whole", (GONE, "opacity:1"), (GONE + 0.01, "opacity:0"), (LOOP - 0.02, "opacity:0"), (LOOP - 0.01, "opacity:1"))
    whole = "".join(f'<use href="#p{n}" x="{x}" y="{y}"/>' for n, (x, y) in enumerate(HOME))
    return f'<g class="bits">{"".join(out)}</g><g class="whole">{whole}</g>'


def travellers(colours):
    """The saved photos, on their way to the store and back."""
    out = []
    for n, ((hx, hy), (sx, sy)) in enumerate(zip(HOME, STORE)):
        away = f"transform:translate({sx - hx}px,{sy - hy}px) scale(.444)"
        go, back = SAVE + n * 0.14, BACK + n * 0.14
        frames(
            f"t{n}",
            (go - 0.02, "transform:none;opacity:0"),
            (go, "transform:none;opacity:1;animation-timing-function:cubic-bezier(.6,0,.2,1)"),
            (go + 0.8, away + ";opacity:1"),
            (back, away + ";opacity:1;animation-timing-function:cubic-bezier(.2,.9,.3,1.12)"),
            (back + 0.75, "transform:none;opacity:1"),
        )
        out.append(
            f'<g transform="translate({hx} {hy})"><g class="t{n}"><use href="#p{n}"/>'
            f'<rect class="ring" x="-1.5" y="-1.5" width="{TILE_W + 3}" height="{TILE_H + 3}" fill="none" '
            f'stroke="{BLUE}" stroke-width="3"/></g></g>'
        )
    return "".join(out)


class Terminal:
    def __init__(self, x, y, colours):
        self.x, self.y, self.c = x, y, colours
        self.out, self.cursor, self.row, self.count = [], [], 0, 0
        self.prompt(0)

    def _class(self, start):
        self.count += 1
        visible(f"k{self.count}", start, END)
        return f'class="k{self.count}"'

    def prompt(self, at):
        """The command is done, and the terminal waits for the next one."""
        y = self.y + self.row * 22
        self.out.append(mono(self.x, y, "$", self.c["dim"], extra=self._class(at - 0.02)))
        self.cursor.append((at, self.x + 16.8, y))

    def command(self, text, start, colour=None):
        y = self.y + self.row * 22
        for i, letter in enumerate(text):
            at = start + i * 0.085
            if letter != " ":
                self.out.append(
                    mono(round(self.x + (i + 2) * 8.4, 1), y, letter, colour or self.c["text"],
                         extra=self._class(at) + ' font-weight="700"')
                )
            self.cursor.append((at, self.x + (i + 3) * 8.4, y))
        self.row += 1

    def output(self, text, start, colour):
        self.out.append(mono(self.x, self.y + self.row * 22, text, colour, extra=self._class(start)))
        self.row += 1

    def draw(self):
        x0, y0 = self.cursor[0][1:]
        steps, last = [], f"transform:translate(0px,0px)"
        for at, x, y in self.cursor:
            here = f"transform:translate({x - x0:.1f}px,{y - y0:.1f}px)"
            steps += [(at, last), (at + 0.01, here)]
            last = here
        steps += [(END, last), (END + 0.01, "transform:translate(0px,0px)")]
        frames("cur", *steps)
        box = f'<rect class="cur" x="{x0:.1f}" y="{y0 - 13}" width="8.4" height="17" fill="{BLUE}"/>'
        return "".join(self.out) + box


def draw(name, c):
    CSS.clear()

    term = Terminal(22, 108, c)
    term.command("rm -rf photos", TYPE_RM, RED)
    term.prompt(GONE + 1.1)
    term.command("cd photos", TYPE_CD)
    term.output("cd: no such file or directory: photos", TYPE_CD + 0.95, c["dim"])
    term.prompt(TYPE_CD + 0.95)
    term.command("putback", TYPE_PUTBACK, BLUE)
    term.output("Undid: rm -rf photos", BACK, c["text"])
    term.output("  restored /home/you/photos", BACK, c["text"])
    term.prompt(BACK)
    term.command("ls photos", TYPE_LS)
    term.output("cat.jpg    home.jpg  sea.jpg", TYPE_LS + 0.95, c["text"])
    term.output("hills.jpg  moon.jpg  tree.jpg", TYPE_LS + 0.95, c["text"])
    term.prompt(TYPE_LS + 0.95)

    # The three steps along the top, each lit while it happens.
    steps = [
        ("1", "Putback saves the files first", SAVE - 0.3, GONE - 0.2),
        ("2", "Your command runs", GONE - 0.2, TYPE_PUTBACK),
        ("3", "Type putback to get them back", TYPE_PUTBACK, END),
    ]
    head = []
    for i, (number, label, start, end) in enumerate(steps):
        x = 6 + i * 290
        visible(f"s{i}", start, end, 0.25)
        for layer, (ink, box, digit) in enumerate([(c["dim"], c["slot"], c["dim"]), (c["text"], BLUE, "#FFFFFF")]):
            head.append(
                f'<g {"class=" + chr(34) + f"s{i}" + chr(34) if layer else ""}>'
                f'<rect x="{x}" y="9" width="24" height="24" fill="{box}"/>'
                f'<text class="ui" x="{x + 12}" y="26" text-anchor="middle" font-weight="700" fill="{digit}">{number}</text>'
                f'<text class="ui" x="{x + 34}" y="26" font-weight="600" fill="{ink}">{label}</text></g>'
            )

    visible("gone", GONE + 0.5, BACK + 0.3, 0.2)
    frames("here", (GONE + 0.3, "opacity:1"), (GONE + 0.5, "opacity:0"), (BACK + 0.4, "opacity:0"), (BACK + 0.7, "opacity:1"))
    # Saved photos are outlined while they are away from home.
    frames("ring", (SAVE, "opacity:1"), (BACK + 1.4, "opacity:1"), (BACK + 1.9, "opacity:0"))
    frames("bits", (GONE + 1.8, "opacity:1"), (GONE + 1.81, "opacity:0"), (LOOP - 0.02, "opacity:0"), (LOOP - 0.01, "opacity:1"))
    frames("pulse", (SAVE, f"stroke:{c['line']}"), (SAVE + 0.4, f"stroke:{BLUE}"), (BACK + 1.2, f"stroke:{BLUE}"), (BACK + 1.6, f"stroke:{c['line']}"))

    def panel(x, y, w, h, cls=""):
        return f'<rect {cls} x="{x}" y="{y}" width="{w}" height="{h}" fill="{c["panel"]}" stroke="{c["line"]}" stroke-width="2"/>'

    slots = "".join(f'<rect x="{x}" y="{y}" width="48" height="36" fill="{c["slot"]}"/>' for x, y in STORE)
    homes = "".join(f'<rect x="{x}" y="{y}" width="{TILE_W}" height="{TILE_H}" fill="{c["slot"]}"/>' for x, y in HOME)
    body = [
        definitions(),
        "".join(head),
        panel(6, 50, 438, 334),
        f'<text class="ui" x="22" y="76" fill="{c["dim"]}">Terminal</text>',
        term.draw(),
        panel(458, 50, 416, 234),
        f'<text class="ui here" x="474" y="76" font-weight="600" fill="{c["text"]}">photos</text>',
        f'<text class="ui gone off" x="474" y="76" font-weight="600" fill="{RED}">photos is gone</text>',
        homes,
        panel(458, 296, 416, 88, 'class="pulse"'),
        f'<text class="ui" x="474" y="319" fill="{c["dim"]}">Putback’s private store</text>',
        slots,
        shards(),
        travellers(c),
    ]
    css = (
        f"*{{animation:0s linear infinite both}}text{{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,'DejaVu Sans Mono',monospace}}"
        ".ui{font-family:-apple-system,'Segoe UI','Noto Sans',Helvetica,Arial,sans-serif;font-size:14px}"
        "[class]{animation-duration:" + f"{LOOP:g}s" + "}.bits rect{transform-box:fill-box;transform-origin:center}"
        + "".join(CSS)
        # Without motion, show the end: everything typed and every photo back.
        + "@media (prefers-reduced-motion:reduce){*{animation:none!important}.off,.ring,.bits,.cur{display:none}}"
    )
    svg = (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 880 390" role="img" aria-labelledby="t d">'
        "<title id=\"t\">How Putback works</title><desc id=\"d\">Six photos are in a folder. When rm -rf photos is typed, "
        "Putback first saves them to its private store. The photos are then deleted. When putback is typed, they come back.</desc>"
        f"<style>{css}</style>{''.join(body)}</svg>\n"
    )
    (HERE / f"putback-demo-{name}.svg").write_text(svg)


for theme, colours in THEMES.items():
    draw(theme, colours)
