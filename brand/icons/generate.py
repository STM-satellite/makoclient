import math
import re
import xml.etree.ElementTree as ET
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).parent
SIZES = (24, 48, 96, 256, 512)
COLOR = (238, 244, 250)
VIEW = 16

ICONS = {
    "fly-boost": (
        """
        ......##......
        .....#..#.....
        ....#....#....
        ....#.##.#....
        ....#.##.#....
        ....#....#....
        ..###....###..
        .##.#....#.##.
        .#..######..#.
        .#..........#.
        .....#..#.....
        ....#.##.#....
        ......##......
        """,
        "",
    ),
    "block-info": (
        """
        ##############
        #............#
        #.####.......#
        #.#..#.#####.#
        #.#..#.......#
        #.####.###...#
        #............#
        ##############
        .....#..#.....
        ....#....#....
        .....####.....
        """,
        "",
    ),
    "pack-display": (
        """
        ......##......
        ....##..##....
        ..##......##..
        ##..........##
        ..##......##..
        ....##..##....
        ##....##....##
        ..##......##..
        ....##..##....
        ##....##....##
        ..##......##..
        ....##..##....
        ......##......
        """,
        "",
    ),
    "hurt-cam": (
        """
        ..####........
        ..#..#........
        ##############
        #............#
        #...##..##...#
        #..########..#
        #..########..#
        #...######...#
        #....####....#
        #.....##.....#
        ##############
        """,
        "",
    ),
    "block-outline": (
        """
        ###.##..##.###
        #............#
        #..########..#
        ...#......#...
        #..#......#..#
        #..#......#..#
        ...#......#...
        #..#......#..#
        #..#......#..#
        ...########...
        #............#
        ###.##..##.###
        """,
        "",
    ),
    "fov-changer": (
        """
        ....######....
        ..##......##..
        ##..........##
        .#..........#.
        ..#........#..
        ..#........#..
        ...#......#...
        ...#......#...
        ....#....#....
        ....#....#....
        .....####.....
        .....#..#.....
        .....####.....
        """,
        '<path d="M4.6 5H9.4M5.8 3.8L4.6 5L5.8 6.2M8.2 3.8L9.4 5L8.2 6.2" stroke-width="0.6"/>',
    ),
    "hit-colour": (
        """
        ......##......
        ......##......
        .....#..#.....
        ....#....#....
        ...#......#...
        ..#........#..
        ..#........#..
        ..#......#.#..
        ..#.....##.#..
        ...#...##.#...
        ....#....#....
        .....####.....
        """,
        '<path d="M1.4 1.4L2.9 2.9M12.6 1.4L11.1 2.9M0 6H1.4M14 6H12.6"/>',
    ),
    "nick-hider": (
        """
        ............##
        .....####..##.
        ...##....###..
        ..#.....##.#..
        .#..##.##...#.
        #...#.##.....#
        #....##..#...#
        .#..##..#...#.
        ..#.#......#..
        ..###....##...
        .##..####.....
        ##............
        """,
        "",
    ),
    "glint-color": (
        """
        ...########...
        ..#........#..
        .#..........#.
        ##############
        .#...#..#...#.
        ..#..#..#..#..
        ...#.#..#.#...
        ....##..##....
        .....#..#.....
        ......##......
        """,
        '<path d="M3 3.4L4.6 1.6M5.4 3.2L6.2 2.3"/>',
    ),
    "motion-blur": (
        """
        ........####..
        ......##....#.
        .....#.......#
        .....#..##...#
        .....#..##...#
        .....#.......#
        ......#.....#.
        .......#####..
        """,
        '<path d="M0.4 1.5H5M-0.2 3.5H3.6M0.8 5.5H3.6M-0.2 7.5H4.6"/>',
    ),
    "particle-changer": (
        """
        ....#.........
        ....#.........
        ...###.....#..
        .#######..###.
        ...###.....#..
        ....#.........
        ....#....#....
        .........#....
        ..##...#####..
        ..##.....#....
        .........#....
        """,
        "",
    ),
    "menu-blur": (
        """
        ##############
        #............#
        ##############
        #............#
        #.#.#.#.#.#..#
        #..#.#.#.#.#.#
        #.#.#.#.#.#..#
        #..#.#.#.#.#.#
        #.#.#.#.#.#..#
        #............#
        ##############
        """,
        "",
    ),
    "old-animations": (
        """
        ##############
        #.#..#..#..#.#
        ##############
        #............#
        #.....#......#
        #.....###....#
        #.....#####..#
        #.....###....#
        #.....#......#
        #............#
        ##############
        #.#..#..#..#.#
        ##############
        """,
        "",
    ),
    "smooth-swap": (
        """
        .........#....
        .........##...
        ..##########..
        ..###########.
        .........##...
        .........#....
        ....#.........
        ...##.........
        .###########..
        ..##########..
        ...##.........
        ....#.........
        """,
        "",
    ),
    "waypoints": (
        """
        ..##..........
        ..##########..
        ..#........#..
        ..#.......#...
        ..#......#....
        ..#.......#...
        ..#........#..
        ..##########..
        ..#...........
        ..#...........
        ..#...........
        ######........
        """,
        '<path d="M8 11.5H9M10.4 11.5H11.4M12.8 11.5H13.8" stroke-width="0.8"/>',
    ),
    "fullbright": (
        """
        ......##......
        ......##......
        .##........##.
        .##..####..##.
        ....#....#....
        ...#......#...
        ##.#......#.##
        ...#......#...
        ....#....#....
        .##..####..##.
        .##........##.
        ......##......
        ......##......
        """,
        "",
    ),
    "tnt-countdown": (
        """
        .........#.#..
        ..........#...
        .......##..#..
        ......#.......
        ....####......
        ..##....##....
        .#........#...
        .#........#...
        #..........#..
        #..........#..
        .#........#...
        ..##....##....
        ....####......
        """,
        '<path d="M3 8.4Q3.2 6.8 4.8 6.2" stroke-width="0.6"/>',
    ),
    "chunk-borders": (
        """
        ......##......
        ....##..##....
        ..##......##..
        ##..........##
        #.##......##.#
        #...##..##...#
        #..#..##..#..#
        #.....##.....#
        #..#..##..#..#
        ##....##....##
        ..##..##..##..
        ....######....
        ......##......
        """,
        "",
    ),
    "hitbox": (
        """
        ###..##..###..
        #..........#..
        #...####...#..
        ....#..#......
        ....####......
        #..######..#..
        #..#.##.#..#..
        .....##.......
        ....#..#......
        #...#..#...#..
        #..........#..
        ###..##..###..
        """,
        "",
    ),
    "scroll-tooltips": (
        """
        ##########....
        #........#..#.
        #.######.#.###
        #........#..#.
        #.####...#..#.
        #........#..#.
        #.#####..#..#.
        #........#..#.
        #.###....#.###
        #........#..#.
        ##########....
        """,
        "",
    ),
    "environment": (
        """
        .........###..
        ........#...#.
        ....####....#.
        ...#....#...#.
        .###.....###..
        #..........#..
        #...........#.
        #...........#.
        .###########..
        ..............
        ...#...#...#..
        ..#...#...#...
        """,
        "",
    ),
    "paper-doll": (
        """
        .....####.....
        .....#..#.....
        .....####.....
        ..##########..
        ..#.#....#.#..
        ..#.#....#.#..
        ..###....###..
        ....######....
        ....#.##.#....
        ....#.##.#....
        ....#.##.#....
        ....####.#....
        ....##..##....
        """,
        '<path d="M0.4 0.5H2.2M0.4 0.5V2.3M13.6 0.5H11.8M13.6 0.5V2.3M0.4 12.5H2.2M0.4 12.5V10.7M13.6 12.5H11.8M13.6 12.5V10.7"/>',
    ),
    "shaders": (
        """
        .....####.....
        ...##...###...
        ..#....#.#.#..
        .#......#.#.#.
        .#.....#.#.##.
        #.......#.#.##
        #......#.#.###
        #.......#.#.##
        #......#.#.###
        .#......#.#.#.
        .#.....#.#.##.
        ..#.....#.##..
        ...##..#.##...
        .....####.....
        """,
        "",
    ),
}


def write_svg(name, art, strokes):
    rows = [line.strip() for line in art.strip().splitlines()]
    assert all(len(row) == 14 for row in rows), name
    rects = "".join(
        f'<rect x="{x}" y="{y}" width="1" height="1"/>'
        for y, row in enumerate(rows)
        for x, cell in enumerate(row)
        if cell == "#"
    )
    top = (VIEW - len(rows)) // 2
    (ROOT / f"{name}.svg").write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">\n'
        f'  <g transform="translate(1 {top})">\n'
        f'    <g fill="#eef4fa" shape-rendering="crispEdges">{rects}</g>\n'
        f'    <g fill="none" stroke="#eef4fa" stroke-width="0.4" stroke-linecap="round" stroke-linejoin="round">\n'
        f"      {strokes}\n"
        f"    </g>\n  </g>\n</svg>\n",
        newline="\n",
    )


def whole_offsets(path):
    text = path.read_text()
    fixed = re.sub(
        r"translate\(([\d.]+) ([\d.]+)\)",
        lambda m: "translate({} {})".format(*(max(int(float(v)), 1) for v in m.groups())),
        text,
    )
    if fixed != text:
        path.write_text(fixed, newline="\n")


def arc(start, rx, ry, large, sweep, end):
    x1, y1 = (start[0] - end[0]) / 2, (start[1] - end[1]) / 2
    grow = max(1.0, math.sqrt((x1 / rx) ** 2 + (y1 / ry) ** 2))
    rx, ry = rx * grow, ry * grow
    num = (rx * ry) ** 2 - (rx * y1) ** 2 - (ry * x1) ** 2
    k = math.sqrt(max(0.0, num / ((rx * y1) ** 2 + (ry * x1) ** 2)))
    if large == sweep:
        k = -k
    cx, cy = k * rx * y1 / ry, -k * ry * x1 / rx
    a = math.atan2((y1 - cy) / ry, (x1 - cx) / rx)
    delta = math.atan2((-y1 - cy) / ry, (-x1 - cx) / rx) - a
    if sweep and delta < 0:
        delta += math.tau
    elif not sweep and delta > 0:
        delta -= math.tau
    mx, my = cx + (start[0] + end[0]) / 2, cy + (start[1] + end[1]) / 2
    return [(mx + rx * math.cos(a + delta * i / 48), my + ry * math.sin(a + delta * i / 48)) for i in range(1, 49)]


def quad(start, control, end):
    return [
        tuple((1 - t) ** 2 * start[i] + 2 * (1 - t) * t * control[i] + t**2 * end[i] for i in (0, 1))
        for t in (j / 16 for j in range(1, 17))
    ]


def lines(d):
    tokens = re.findall(r"[MLHVQTAZ]|-?\d*\.?\d+", d)
    out, at, control, command = [], (0.0, 0.0), None, None
    i = 0

    def take(n):
        nonlocal i
        values = [float(v) for v in tokens[i : i + n]]
        i += n
        return values

    while i < len(tokens):
        if tokens[i].isalpha():
            command = tokens[i]
            i += 1
        if command == "Z":
            out[-1].append(out[-1][0])
            at = out[-1][0]
            continue
        if command == "M":
            at = tuple(take(2))
            out.append([at])
            command = "L"
            continue
        previous, control = control, None
        if command == "L":
            points = [tuple(take(2))]
        elif command == "H":
            points = [(take(1)[0], at[1])]
        elif command == "V":
            points = [(at[0], take(1)[0])]
        elif command == "Q":
            x, y, ex, ey = take(4)
            control = (x, y)
            points = quad(at, control, (ex, ey))
        elif command == "T":
            end = tuple(take(2))
            control = tuple(2 * at[k] - (previous or at)[k] for k in (0, 1))
            points = quad(at, control, end)
        elif command == "A":
            rx, ry, _, large, sweep, ex, ey = take(7)
            points = arc(at, rx, ry, int(large), int(sweep), (ex, ey))
        else:
            raise ValueError(f"path command {command}")
        out[-1].extend(points)
        at = points[-1]
    return out


def stroke(draw, points, width, scale):
    points = [(x * scale, y * scale) for x, y in points]
    radius = width * scale / 2
    draw.line(points, fill=255, width=max(1, round(width * scale)))
    for x, y in points:
        draw.ellipse([x - radius, y - radius, x + radius, y + radius], fill=255)


def paint(draw, node, scale, origin, style):
    style = {**style, **node.attrib}
    move = re.match(r"translate\(([\d.]+) ([\d.]+)\)", node.get("transform", ""))
    if move:
        origin = (origin[0] + float(move[1]), origin[1] + float(move[2]))
    tag = node.tag.rsplit("}", 1)[-1]
    filled = style.get("fill") != "none"
    stroked = style.get("stroke", "none") != "none"
    width = float(style.get("stroke-width", 1))
    ox, oy = origin
    if tag == "rect":
        x, y = float(style["x"]) + ox, float(style["y"]) + oy
        w, h = float(style["width"]), float(style["height"])
        draw.rectangle(
            [round(x * scale), round(y * scale), round((x + w) * scale) - 1, round((y + h) * scale) - 1],
            fill=255,
        )
    elif tag == "circle":
        x, y, r = float(style["cx"]) + ox, float(style["cy"]) + oy, float(style["r"])
        if filled:
            draw.ellipse([(x - r) * scale, (y - r) * scale, (x + r) * scale, (y + r) * scale], fill=255)
        if stroked:
            ring = [(x + r * math.cos(i * math.tau / 64), y + r * math.sin(i * math.tau / 64)) for i in range(65)]
            stroke(draw, ring, width, scale)
    elif tag == "path":
        for line in lines(style["d"]):
            stroke(draw, [(x + ox, y + oy) for x, y in line], width, scale)
    for child in node:
        paint(draw, child, scale, origin, style)


def render(path):
    tree = ET.parse(path).getroot()
    for size in SIZES:
        big = size * 8
        mask = Image.new("L", (big, big), 0)
        paint(ImageDraw.Draw(mask), tree, big / VIEW, (0.0, 0.0), {})
        image = Image.new("RGBA", (size, size), COLOR + (0,))
        image.putalpha(mask.resize((size, size), Image.BOX))
        image.save(ROOT / f"{path.stem}-{size}.png", optimize=True)


for name, (art, strokes) in ICONS.items():
    write_svg(name, art, strokes)
for svg in sorted(ROOT.glob("*.svg")):
    whole_offsets(svg)
    render(svg)
