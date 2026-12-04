"""Render ExtraIconFolder's artwork at multiple Windows icon sizes."""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter, ImageColor

ROOT = Path(__file__).resolve().parent
SIZES = [(n, n) for n in (16, 24, 32, 48, 64, 128, 256)]
S = 4

PALETTE = {
    "Hổ phách": ("#b46621", "#d88c2d", "#ffd66f"),
    "Xanh ngọc": ("#176457", "#188e80", "#84e0c2"),
    "Xanh dương": ("#234f97", "#3d76c9", "#96c9ff"),
    "Tím": ("#5f3c9c", "#7954ba", "#ccacfa"),
    "Hồng": ("#a74663", "#ca668a", "#ffc0ce"),
    "Cam": ("#b34b31", "#e0714e", "#ffab7a"),
    "Xám lam": ("#415b74", "#587b99", "#a8cbd8"),
    "Xanh lá": ("#437738", "#5d9c47", "#b9df8a"),
}


def xy(points):
    return [(int(x*S), int(y*S)) for x, y in points]


def box(a, b, c, d):
    return tuple(int(v*S) for v in (a, b, c, d))


def line(draw, points, fill, width=2):
    draw.line(xy(points), fill=fill, width=max(1, int(width*S)), joint="curve")


def rounded(draw, bounds, radius, fill, outline=None):
    draw.rounded_rectangle(box(*bounds), radius*S, fill=fill, outline=outline, width=S)


def glyph(kind, ink="#ffffff"):
    canvas = Image.new("RGBA", (64*S, 64*S))
    d = ImageDraw.Draw(canvas)
    if kind == "check":
        line(d, [(17, 32), (27, 42), (48, 20)], ink, 5)
    elif kind in ("arrow", "refresh", "restore"):
        if kind == "arrow":
            line(d, [(32, 15), (32, 41)], ink, 4)
            line(d, [(20, 29), (32, 42), (44, 29)], ink, 4)
            line(d, [(17, 49), (47, 49)], ink, 3)
        else:
            d.arc(box(15, 16, 49, 50), 33 if kind == "restore" else 37, 329, fill=ink, width=4*S)
            line(d, [(37, 20), (48, 20), (48, 9)], ink, 4)
    elif kind in ("paper", "calendar", "picture", "video"):
        rounded(d, (15, 17, 49, 47), 4, None, ink)
        if kind == "paper":
            for y in (26, 32, 38):
                line(d, [(23,y),(42,y)], ink, 2)
        elif kind == "calendar":
            line(d, [(16,26),(48,26)], ink, 2)
            for x in (25, 39):
                line(d, [(x,13),(x,21)], ink, 3)
            for x in (24,32,40):
                d.ellipse(box(x-1,32,x+1,34), fill=ink)
        elif kind == "picture":
            d.ellipse(box(22,22,28,28), fill=ink)
            line(d, [(18,41),(29,31),(37,37),(44,28),(48,32)], ink, 2)
        else:
            d.polygon(xy([(27,24),(40,32),(27,41)]), fill=ink)
    elif kind in ("code", "music", "lock", "box", "briefcase", "book", "cloud", "flag", "coin"):
        if kind == "code":
            line(d, [(23,23),(14,32),(23,41)], ink, 3)
            line(d, [(41,23),(50,32),(41,41)], ink, 3)
            line(d, [(37,18),(27,46)], ink, 3)
        elif kind == "music":
            line(d, [(25,40),(25,20),(44,15),(44,35)], ink, 4)
            d.ellipse(box(16,37,28,47), fill=ink)
            d.ellipse(box(35,32,47,42), fill=ink)
        elif kind == "lock":
            d.arc(box(23,13,41,36), 180, 359, fill=ink, width=3*S)
            line(d, [(23,24),(23,29)], ink, 3)
            line(d, [(41,24),(41,29)], ink, 3)
            rounded(d, (17,27,47,48), 4, ink)
            line(d, [(32,34),(32,40)], "#304052", 3)
        elif kind in ("box", "briefcase"):
            rounded(d, (15,23,49,46), 3, None, ink)
            line(d, [(16,30),(48,30)], ink, 2)
            line(d, [(28,36),(36,36)], ink, 3)
            if kind == "briefcase":
                line(d, [(26,22),(26,17),(38,17),(38,22)], ink, 2)
        elif kind == "book":
            line(d, [(32,22),(23,17),(15,17),(15,43),(23,43),(32,48),(41,43),(49,43),(49,17),(41,17),(32,22),(32,48)], ink, 2)
        elif kind == "cloud":
            for bounds in [(15,29,36,47),(22,19,45,45),(35,27,51,46)]:
                d.ellipse(box(*bounds), fill=ink)
            d.rectangle(box(26,35,41,45), fill=ink)
        elif kind == "flag":
            line(d, [(21,47),(21,16)], ink, 4)
            d.polygon(xy([(23,17),(45,18),(39,26),(45,34),(23,32)]), fill=ink)
        else:
            d.ellipse(box(16,16,48,48), outline=ink, width=3*S)
            line(d, [(32,22),(32,42)], ink, 2)
            line(d, [(38,26),(27,26),(25,30),(37,34),(37,38),(25,38)], ink, 2)
    else:
        d.polygon(xy([(32,13),(37,26),(51,27),(40,36),(44,50),(32,42),(20,50),(24,36),(13,27),(27,26)]), fill=ink)
    return canvas


def sticker(kind, tint):
    image = Image.new("RGBA", (64*S, 64*S))
    d = ImageDraw.Draw(image)
    rounded(d, (6, 8, 58, 59), 14, "#13263a40")
    rounded(d, (6, 5, 58, 56), 14, tint)
    image.alpha_composite(glyph(kind))
    return image


def folder(palette, mark=None):
    shadow, mid, light = palette
    image = Image.new("RGBA", (64*S, 64*S))
    cast = Image.new("RGBA", image.size)
    rounded(ImageDraw.Draw(cast), (7,16,59,56), 8, "#14233072")
    image.alpha_composite(cast.filter(ImageFilter.GaussianBlur(2*S)))
    d = ImageDraw.Draw(image)
    rounded(d, (4,18,60,51), 5, shadow)
    d.polygon(xy([(6,20),(6,15),(9,12),(23,12),(28,14),(34,19),(56,19),(59,21),(59,25),(6,25)]), fill=mid)
    line(d, [(9,14),(23,14),(28,16),(33,21),(55,21)], light, 0.7)
    rounded(d, (8,20,55,34), 3, "#edf7fb")
    rounded(d, (5,24,59,52), 5, shadow)
    mask = Image.new("L", image.size)
    rounded(ImageDraw.Draw(mask), (5,24,59,50), 5, 255)
    fill = Image.new("RGBA", image.size)
    fd = ImageDraw.Draw(fill)
    a, b = ImageColor.getrgb(light), ImageColor.getrgb(mid)
    for y in range(24*S, 50*S+1):
        t = (y-24*S)/(26*S)*0.52
        rgb = tuple(round((1-t)*x+t*z) for x,z in zip(a,b))
        fd.line([(0,y),(64*S,y)],fill=rgb)
    image.paste(fill, (0,0), mask)
    d = ImageDraw.Draw(image)
    line(d, [(10,26),(54,26)], "#ffffff80", .75)
    if mark:
        badge=sticker(mark, shadow).resize((32*S,32*S), Image.Resampling.LANCZOS)
        image.alpha_composite(badge,(28*S,23*S))
    return image


THEMES = {
    "Công việc": ("Hổ phách","briefcase"), "Tài liệu": ("Xanh dương","paper"),
    "Học tập": ("Tím","book"), "Mã nguồn": ("Xanh ngọc","code"),
    "Ảnh": ("Xanh lá","picture"), "Video": ("Cam","video"),
    "Âm nhạc": ("Hồng","music"), "Lịch": ("Hồng","calendar"),
    "Lưu trữ": ("Xám lam","box"), "Bảo mật": ("Xanh ngọc","lock"),
    "Tải xuống": ("Xanh dương","arrow"), "Yêu thích": ("Hổ phách","star"),
    "Hoàn tất": ("Xanh lá","check"), "Ưu tiên": ("Cam","flag"),
    "Đám mây": ("Xám lam","cloud"), "Tài chính": ("Tím","coin"),
}
STICKERS = {
    "check": "#248262", "star": "#a86820", "arrow": "#335da2",
    "lock": "#505187", "flag": "#b44e3b", "code": "#195c78",
    "picture": "#548038", "book": "#70409e", "music": "#a1446a",
}
(ROOT/"icons").mkdir(exist_ok=True)
(ROOT/"stickers").mkdir(exist_ok=True)
for name, palette in PALETTE.items():
    folder(palette).save(ROOT/"icons"/f"{name}.ico", sizes=SIZES)
for name, (color, mark) in THEMES.items():
    folder(PALETTE[color], mark).save(ROOT/"icons"/f"{name}.ico", sizes=SIZES)
for mark, tint in STICKERS.items():
    sticker(mark,tint).save(ROOT/"stickers"/f"{mark}.png")
for key, name in (("refresh","refresh"),("restore","restore")):
    sticker(key,"#16695d").save(ROOT/f"{name}.ico", sizes=SIZES)
with Image.open(ROOT / "app.png") as logo:
    logo.save(ROOT / "app.ico", sizes=[(n, n) for n in (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)])
    packaging = ROOT.parent / "installer" / "modern" / "Assets"
    for name, side in (("StoreLogo", 50), ("Square44", 44), ("Square150", 150)):
        logo.resize((side, side), Image.Resampling.LANCZOS).save(packaging / f"{name}.png", optimize=True)
