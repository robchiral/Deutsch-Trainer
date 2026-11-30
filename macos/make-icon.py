# /// script
# requires-python = ">=3.11"
# dependencies = ["pillow==13.0.0"]
# ///

"""App icon for Deutsch Trainer, in the macOS style: rounded square with the standard margin and a soft
shadow, blue gradient, a white speech bubble with "Ä" and a slim black-red-gold stripe.
Usage: make-icon.py AppIcon.icns [preview.png]"""
import os, subprocess, sys, tempfile
from PIL import Image, ImageDraw, ImageFilter, ImageFont

S = 2048  # drawn at 2x, scaled down for smooth edges
out = sys.argv[1]


def font(size):
    for path, index in [("/System/Library/Fonts/SFNS.ttf", 0), ("/System/Library/Fonts/Helvetica.ttc", 1)]:
        if os.path.exists(path):
            f = ImageFont.truetype(path, size, index=index)
            try:
                f.set_variation_by_name("Bold")
            except Exception:
                pass
            return f
    return ImageFont.load_default()


def rounded_mask(box, radius):
    m = Image.new("L", (S, S), 0)
    ImageDraw.Draw(m).rounded_rectangle(box, radius=radius, fill=255)
    return m


# Body: Apple's grid puts an 824/1024 shape in the middle with a ~185 radius.
pad = int(S * 100 / 1024)
body = (pad, pad, S - pad, S - pad)
radius = int(S * 185 / 1024)
mask = rounded_mask(body, radius)

icon = Image.new("RGBA", (S, S), (0, 0, 0, 0))
shadow = Image.new("RGBA", (S, S), (0, 0, 0, 0))
shadow.paste((0, 0, 0, 90), (0, int(S * 0.012)), rounded_mask(body, radius))
icon.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(S * 0.018)))

# Vertical gradient from a bright to a deep blue.
top, bottom = (88, 140, 255), (34, 72, 214)
grad = Image.new("RGBA", (S, S))
gd = ImageDraw.Draw(grad)
for y in range(S):
    t = y / (S - 1)
    gd.line([(0, y), (S, y)], fill=tuple(int(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,))
icon.paste(grad, (0, 0), mask)

# Slim black-red-gold stripe along the bottom edge, clipped to the rounded body.
stripe = Image.new("RGBA", (S, S), (0, 0, 0, 0))
sd = ImageDraw.Draw(stripe)
h = int(S * 0.026)
y0 = S - pad - int(S * 0.10)
x0, x1 = pad + int(S * 0.20), S - pad - int(S * 0.20)
third = (x1 - x0) / 3
for i, color in enumerate([(25, 25, 25), (221, 0, 0), (255, 206, 0)]):
    sd.rounded_rectangle([x0 + i * third, y0, x0 + (i + 1) * third, y0 + h], radius=h // 2 if i != 1 else 0, fill=color + (255,))
icon.alpha_composite(stripe)

# White speech bubble with a tail, slightly above centre.
bubble = Image.new("RGBA", (S, S), (0, 0, 0, 0))
bd = ImageDraw.Draw(bubble)
bw, bh = int(S * 0.50), int(S * 0.40)
bx0, by0 = (S - bw) // 2, int(S * 0.24)
bd.rounded_rectangle([bx0, by0, bx0 + bw, by0 + bh], radius=int(S * 0.10), fill=(255, 255, 255, 255))
tail_x = bx0 + int(bw * 0.24)
bd.polygon([(tail_x, by0 + bh - 2), (tail_x + int(S * 0.10), by0 + bh - 2), (tail_x - int(S * 0.02), by0 + bh + int(S * 0.09))], fill=(255, 255, 255, 255))
bshadow = Image.new("RGBA", (S, S), (0, 0, 0, 0))
bshadow.paste((10, 30, 120, 70), (0, int(S * 0.008)), bubble.split()[3])
icon.alpha_composite(bshadow.filter(ImageFilter.GaussianBlur(S * 0.012)))
icon.alpha_composite(bubble)

# "Ä" in the bubble, in the deep blue of the gradient.
d = ImageDraw.Draw(icon)
f = font(int(S * 0.29))
box = d.textbbox((0, 0), "Ä", font=f)
tx = bx0 + (bw - (box[2] - box[0])) / 2 - box[0]
ty = by0 + (bh - (box[3] - box[1])) / 2 - box[1]
d.text((tx, ty), "Ä", font=f, fill=(40, 82, 222, 255))

img = icon.resize((1024, 1024), Image.LANCZOS)
if len(sys.argv) > 2:
    img.save(sys.argv[2])
with tempfile.TemporaryDirectory() as tmp:
    iconset = os.path.join(tmp, "AppIcon.iconset")
    os.makedirs(iconset)
    for s in [16, 32, 128, 256, 512]:
        img.resize((s, s), Image.LANCZOS).save(f"{iconset}/icon_{s}x{s}.png")
        img.resize((s * 2, s * 2), Image.LANCZOS).save(f"{iconset}/icon_{s}x{s}@2x.png")
    subprocess.run(["iconutil", "-c", "icns", iconset, "-o", out], check=True)
