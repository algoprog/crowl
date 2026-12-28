"""Draws Crowler's icons: the eyes in the menu bar, and the app's own. Run it after changing them: python3 tools/icons/make.py"""
import pathlib
from PIL import Image, ImageDraw, ImageFilter

HERE = pathlib.Path(__file__).resolve().parents[2] / 'app' / 'build'
S = 16  # drawn large, then made small


def eyes(w, h, k, colour):
    """The owl's eyes on a grid of 50 by 36, `k` pixels for each step."""
    im = Image.new('RGBA', (int(w), int(h)), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    ox, oy = (w - 50 * k) / 2, (h - 35 * k) / 2
    disc = lambda x, y, r, c: d.ellipse([ox + (x - r) * k, oy + (y - r) * k, ox + (x + r) * k, oy + (y + r) * k], fill=c)
    if colour:
        for x in (13.5, 36.5): disc(x, 16, 12.5, '#f5b83d')
        for x in (14.8, 35.2): disc(x, 16, 6.6, '#1b1405')
        for x in (17, 37.4): disc(x, 13.6, 2, '#ffffff')
        d.polygon([(ox + x * k, oy + y * k) for x, y in ((21.4, 25.5), (28.6, 25.5), (25, 34))], fill='#e08a1c')
    else:
        for x in (13.2, 36.8): disc(x, 16, 12.4, 'black')
        for x in (15, 35): disc(x, 16, 6.8, (0, 0, 0, 0))
        for x in (16.4, 33.6): disc(x, 16, 3, 'black')
        d.polygon([(ox + x * k, oy + y * k) for x, y in ((21.6, 27.5), (28.4, 27.5), (25, 35))], fill='black')
    return im


(HERE / 'tray').mkdir(parents=True, exist_ok=True)
for scale, end in ((1, ''), (2, '@2x'), (3, '@3x')):
    w, h = 22 * scale, 18 * scale
    for name, colour in (('eyesTemplate', False), ('eyes', True)):
        eyes(w * S, h * S, w * S / 54, colour).resize((w, h), Image.LANCZOS).save(HERE / 'tray' / f'{name}{end}.png')

# the app: the eyes looking out of the dark
N = 2048


def app(edge, corner, k):
    """The app's icon on a rounded square that keeps `edge` free all round, the eyes drawn with `k`."""
    card = Image.new('L', (N, N), 0)
    ImageDraw.Draw(card).rounded_rectangle([edge, edge, N - edge, N - edge], corner, fill=255)
    night = Image.new('RGB', (N, N))
    for y in range(N):
        t = y / N
        ImageDraw.Draw(night).line([(0, y), (N, y)], fill=tuple(round(a + (b - a) * t) for a, b in zip((44, 66, 70), (13, 20, 23))))
    glow = Image.new('RGB', (N, N), (0, 0, 0))
    ImageDraw.Draw(glow).ellipse([480, 560, N - 480, N - 480], fill=(120, 84, 22))
    night = Image.blend(night, Image.composite(glow, night, glow.convert('L').filter(ImageFilter.GaussianBlur(170))), .55)
    night = night.convert('RGBA')
    e = eyes(N, N, k, True)
    soft = Image.new('RGBA', (N, N), (0, 0, 0, 0))
    soft.paste((0, 0, 0, 120), (0, 26), e.split()[3])
    night.alpha_composite(soft.filter(ImageFilter.GaussianBlur(26)))
    night.alpha_composite(e)
    out = Image.new('RGBA', (N, N), (0, 0, 0, 0))
    if edge:
        drop = Image.new('RGBA', (N, N), (0, 0, 0, 0))
        drop.paste((0, 0, 0, 90), (0, 22), card)
        out.alpha_composite(drop.filter(ImageFilter.GaussianBlur(24)))
    out.paste(night, (0, 0), card)
    return out


# the square every Mac app has, with the room around it that macOS wants
app(200, 372, 26).resize((1024, 1024), Image.LANCZOS).save(HERE / 'icon.png')

# Windows and Linux: as wide as it goes, and small ones with larger eyes, since these are looked at in lists
(HERE / 'icons').mkdir(exist_ok=True)
large, small = app(0, 420, 33), app(0, 380, 37)
made = {n: (small if n < 64 else large).resize((n, n), Image.LANCZOS) for n in (16, 24, 32, 48, 64, 128, 256, 512)}
for n, im in made.items(): im.save(HERE / 'icons' / f'{n}x{n}.png', optimize=True)
made.pop(512)
made[256].save(HERE / 'icon.ico', sizes=[(n, n) for n in made], append_images=list(made.values()))
