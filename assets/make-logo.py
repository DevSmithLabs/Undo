#!/usr/bin/env python3
"""Draws the animated name in the README: putback-hero-dark.svg and -light.svg.

The letters shatter when `rm` is typed, and `putback` puts them back.
Run it again after changing anything here:
    python3 assets/make-logo.py
"""

import math
import random
from pathlib import Path

HERE = Path(__file__).parent
LOOP = 9.0  # seconds
BLUE, SKY, RED = "#2F74FF", "#5CC8FF", "#F0524B"
INK = {"dark": ("#F4F1EC", "#9AA3AF"), "light": ("#14171C", "#59636E")}

# When things happen, in seconds.
TYPE_RM, BREAK, TYPE_PUTBACK, RETURN, END = 0.5, 1.9, 3.8, 5.1, 8.6

# Each letter is drawn with a 40-wide pen. Lines are lists of points; the
# number is how far to move along for the next letter.
PEN = 40
LETTERS = {
    "p": ([[(0, 84), (0, 276)], [(0, 104), (62, 104), (96, 138), (96, 164), (62, 198), (0, 198)]], 106),
    "t": ([[(34, 44), (34, 164), (68, 198), (100, 198)], [(-8, 104), (100, 104)]], 142),
    "b": ([[(0, 44), (0, 218)], [(0, 104), (62, 104), (96, 138), (96, 164), (62, 198), (0, 198)]], 156),
    "a": ([[(96, 84), (96, 218)], [(96, 104), (34, 104), (0, 138), (0, 164), (34, 198), (96, 198)]], 156),
    "c": ([[(96, 104), (34, 104), (0, 138), (0, 164), (34, 198), (96, 198)]], 140),
    "k": ([[(0, 44), (0, 218)], [(0, 151), (40, 151), (86, 105), (86, 84)], [(40, 151), (86, 197), (86, 218)]], 120),
}
CELL = 14


def distance(px, py, a, b):
    """How far a point is from a line."""
    (ax, ay), (bx, by) = a, b
    dx, dy = bx - ax, by - ay
    t = ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)
    if not -0.02 <= t <= 1.02:
        t = min(max(t, 0), 1)
        # Square ends, like the pen's.
        return max(abs(px - ax - t * dx), abs(py - ay - t * dy))
    return math.hypot(px - ax - t * dx, py - ay - t * dy)


def pct(t):
    return f"{100 * min(max(t, 0), LOOP) / LOOP:.2f}%"


def draw(theme):
    ink, dim = INK[theme]
    rng = random.Random(4)
    css = []

    def frames(name, *steps):
        steps = [(0, steps[0][1]), *steps, (LOOP, steps[-1][1])]
        css.append(f"@keyframes {name}{{" + "".join(f"{pct(t)}{{{c}}}" for t, c in steps) + f"}}.{name}{{animation-name:{name}}}")

    solid, bits, arrow = [], [], ""
    x = 20
    for letter in "putback":
        if letter == "u":
            # The logo: a U that turns back.
            at = x + 12
            arrow = (
                f'<g transform="translate({at - 24} 0)"><g class="hop">'
                f'<path d="M180 104V164L146 198H110L76 164V84" fill="none" stroke="{BLUE}" stroke-width="{PEN}"/>'
                f'<path d="M76 26L128 88H24Z" fill="{BLUE}"/></g>'
                f'<rect class="spark" x="160" y="44" width="40" height="40" fill="{SKY}"/></g>'
            )
            x += 224
            continue
        lines, advance = LETTERS[letter]
        for line in lines:
            solid.append("M" + "L".join(f"{x + a} {b}" for a, b in line))
        left, columns = x - 28, math.ceil(156 / CELL)
        for row in range(math.ceil(260 / CELL)):
            for column in range(columns):
                cx, cy = left + (column + 0.5) * CELL, 24 + (row + 0.5) * CELL
                if any(
                    distance(cx - x, cy, a, b) < PEN / 2
                    for line in lines
                    for a, b in zip(line, line[1:])
                ):
                    bits.append((cx - CELL / 2, cy - CELL / 2))
        x += advance
    width = x - 6

    kinds = 16
    for k in range(kinds):
        dx, dy, turn = rng.randint(-60, 60), rng.randint(60, 150), rng.choice([-1, 1]) * rng.randint(50, 180)
        away = f"transform:translate({dx}px,{dy}px) rotate({turn}deg) scale(.6);opacity:0"
        frames(
            f"f{k}",
            (BREAK, "transform:none;opacity:1;animation-timing-function:cubic-bezier(.5,0,.9,.6)"),
            (BREAK + 1.0, away),
            (RETURN, away + ";animation-timing-function:cubic-bezier(.15,.85,.25,1)"),
            (RETURN + 1.0, "transform:none;opacity:1"),
        )
    # The whole letters hide the seams between the pieces.
    frames("whole", (BREAK, "opacity:1"), (BREAK + 0.01, "opacity:0"), (RETURN + 1.9, "opacity:0"), (RETURN + 1.91, "opacity:1"))
    frames("bits", (BREAK, "opacity:0"), (BREAK + 0.01, "opacity:1"), (RETURN + 1.9, "opacity:1"), (RETURN + 1.91, "opacity:0"))
    frames("spark", (BREAK + 0.6, "transform:none;opacity:1;animation-timing-function:cubic-bezier(.5,0,.9,.6)"),
           (BREAK + 1.5, "transform:translate(-14px,120px) rotate(90deg);opacity:0"),
           (RETURN + 0.3, "transform:translate(-14px,120px) rotate(90deg);opacity:0;animation-timing-function:cubic-bezier(.15,.85,.25,1)"),
           (RETURN + 1.3, "transform:none;opacity:1"))
    frames("hop", (RETURN - 0.3, "transform:none"), (RETURN, "transform:translateY(10px)"), (RETURN + 0.35, "transform:translateY(-12px)"), (RETURN + 0.9, "transform:none"))

    pieces = "".join(
        f'<rect class="f{rng.randrange(kinds)}" x="{px:g}" y="{py:g}" width="{CELL + 0.3}" height="{CELL + 0.3}" '
        f'style="animation-delay:{px / width * 0.5 + rng.random() * 0.2:.2f}s"/>'
        for px, py in bits
    )

    # The command line, below.
    step, base = 20.4, 350
    longest = len("$ putback")
    start = width / 2 - (longest + 1) * step / 2
    text, cursor, n = [], [(0, 2)], 0

    def typed(word, at, until, colour, off=""):
        nonlocal n
        for i, letter in enumerate(word):
            t = at + i * 0.09
            cursor.append((t, i + 3))
            if letter != " ":
                n += 1
                frames(f"k{n}", (t, "opacity:0"), (t + 0.01, "opacity:1"), (until, "opacity:1"), (until + 0.01, "opacity:0"))
                text.append(
                    f'<text class="k{n}{off}" x="{start + (i + 2) * step:.1f}" y="{base}" textLength="{step:g}" '
                    f'lengthAdjust="spacingAndGlyphs" fill="{colour}">{letter}</text>'
                )

    typed("rm -rf *", TYPE_RM, TYPE_PUTBACK - 0.5, RED, " off")
    cursor.append((TYPE_PUTBACK - 0.5, 2))
    typed("putback", TYPE_PUTBACK, END, BLUE)
    cursor.append((END, 2))
    steps, last = [], 2
    for t, column in cursor:
        steps += [(t, f"transform:translateX({last * step:.1f}px)"), (t + 0.01, f"transform:translateX({column * step:.1f}px)")]
        last = column
    frames("cur", *steps)

    style = (
        "*{animation:0s linear infinite both}[class]{animation-duration:" + f"{LOOP:g}s}}"
        "text{font:34px ui-monospace,SFMono-Regular,Menlo,Consolas,'DejaVu Sans Mono',monospace}"
        ".bits rect,.spark{transform-box:fill-box;transform-origin:center}" + "".join(css)
        # Without motion, show the whole name with `putback` typed below it.
        + "@media (prefers-reduced-motion:reduce){*{animation:none!important}.off,.bits,.cur{display:none}}"
    )
    svg = (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="-6 12 {width + 12:g} 360" role="img" aria-labelledby="t d">'
        '<title id="t">Putback</title><desc id="d">The word putback shatters when rm -rf is typed, '
        "and comes back together when putback is typed.</desc>"
        f"<style>{style}</style>"
        f'<g class="bits" fill="{ink}">{pieces}</g>'
        f'<path class="whole" d="{"".join(solid)}" fill="none" stroke="{ink}" stroke-width="{PEN}"/>'
        f"{arrow}"
        f'<text x="{start:.1f}" y="{base}" fill="{dim}">$</text>{"".join(text)}'
        f'<rect class="cur" x="{start:.1f}" y="{base - 28}" width="18" height="36" fill="{BLUE}"/></svg>\n'
    )
    (HERE / f"putback-hero-{theme}.svg").write_text(svg)


for theme in INK:
    draw(theme)
