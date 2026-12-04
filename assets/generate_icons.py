"""Render the original folder art as multi-resolution Windows icons."""
from pathlib import Path
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent
SIZES = [(size, size) for size in (16, 24, 32, 48, 64, 128, 256)]
SCALE = 4


def render(back, front, shade, mark=None, app=False):
    image = Image.new("RGBA", (64 * SCALE, 64 * SCALE))
    draw = ImageDraw.Draw(image)

    def coords(values):
        return tuple(int(v * SCALE) for v in values)

    def rounded(box, radius, fill):
        draw.rounded_rectangle(coords(box), radius * SCALE, fill)

    def line(points, fill, width=2):
        draw.line([coords(point) for point in points], fill=fill, width=width*SCALE, joint="curve")

    def circle(box, fill):
        draw.ellipse(coords(box), fill)

    def polygon(points, fill):
        draw.polygon([coords(point) for point in points], fill)

    if app:
        rounded((1, 1, 63, 63), 16, "#19244a")
        rounded((3, 3, 61, 61), 14, "#263766")

    rounded((6, 18, 59, 54), 8, "#12265720")
    rounded((6, 14, 58, 49), 7, back)
    rounded((6, 11, 33, 29), 6, back)
    rounded((9, 20, 55, 33), 4, "#ffffffc9")
    rounded((6, 24, 58, 52), 7, shade)
    rounded((6, 23, 58, 50), 7, front)
    if mark:
        rounded((31, 28, 51, 45), 5, shade)
        ink = "#ffffff"
        if mark == "photo":
            circle((36, 31, 39, 34), ink)
            line([(35, 41), (40, 36), (43, 39), (47, 35)], ink)
        elif mark == "paper":
            rounded((37, 30, 46, 43), 2, ink)
            line([(39, 34), (44, 34)], shade, 1)
            line([(39, 37), (44, 37)], shade, 1)
            line([(39, 40), (43, 40)], shade, 1)
        elif mark == "code":
            line([(38, 33), (35, 36), (38, 40)], ink)
            line([(45, 33), (48, 36), (45, 40)], ink)
            line([(43, 32), (40, 41)], ink, 1)
        elif mark == "music":
            line([(41, 39), (41, 32), (47, 31), (47, 37)], ink)
            circle((37, 37, 42, 42), ink)
            circle((43, 35, 48, 40), ink)
        elif mark == "archive":
            rounded((35, 32, 47, 42), 2, ink)
            line([(35, 35), (47, 35)], shade, 1)
            line([(40, 38), (43, 38)], shade, 1)
        elif mark == "star":
            polygon([(41, 29), (43, 34), (49, 34), (45, 38), (46, 44),
                     (41, 41), (36, 44), (37, 38), (33, 34), (39, 34)], ink)
    return image


colors = {
    "Xanh dương": ("#4267cb", "#6995f5", "#4672d7"),
    "Xanh ngọc": ("#178477", "#5abdb0", "#28887e"),
    "Tím": ("#7450b4", "#a783e4", "#805fbc"),
    "Hồng": ("#b24d7e", "#e88fb8", "#bd5e8a"),
    "Cam": ("#bc6e28", "#efa35d", "#c27839"),
    "Vàng": ("#b38927", "#edc969", "#b28b32"),
}
themes = {
    "Ảnh": ("Xanh ngọc", "photo"),
    "Tài liệu": ("Xanh dương", "paper"),
    "Mã nguồn": ("Tím", "code"),
    "Âm nhạc": ("Hồng", "music"),
    "Lưu trữ": ("Cam", "archive"),
    "Yêu thích": ("Vàng", "star"),
}
for name, palette in colors.items():
    (ROOT/"icons").mkdir(exist_ok=True)
    render(*palette).save(ROOT/"icons"/f"{name}.ico", sizes=SIZES)
for name, (color, mark) in themes.items():
    render(*colors[color], mark).save(ROOT/"icons"/f"{name}.ico", sizes=SIZES)
render("#4b65bc", "#83a5ff", "#425bb0", "star", app=True).save(ROOT/"app.ico", sizes=SIZES)
