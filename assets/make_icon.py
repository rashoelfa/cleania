"""Draws assets/cleania.ico (and a 256px PNG preview): the app's drive meter on an ink tile.

Run: python3 assets/make_icon.py   (needs Pillow)
"""

from pathlib import Path

from PIL import Image, ImageDraw

INK = (23, 32, 28, 255)  # --ink (light theme)
PAPER = (238, 241, 238, 255)  # --paper
TAPE = (242, 194, 48, 255)  # --tape
SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
SS = 4  # supersampling factor


def draw(size: int) -> Image.Image:
    s = size * SS
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    pad = round(s * 0.04)
    d.rounded_rectangle([pad, pad, s - pad, s - pad], radius=round(s * 0.22), fill=INK)

    # Meter: used (paper) | to free (tape hatch) | free (outlined track).
    bx0, bx1 = round(s * 0.16), round(s * 0.84)
    bh = round(s * (0.32 if size <= 24 else 0.28))
    by0 = (s - bh) // 2
    by1 = by0 + bh
    r = max(SS, round(bh * 0.18))
    used_end = bx0 + round((bx1 - bx0) * 0.52)
    tape_end = bx0 + round((bx1 - bx0) * 0.78)

    stroke = max(SS, round(s * 0.025))
    d.rounded_rectangle([bx0, by0, bx1, by1], radius=r, outline=PAPER, width=stroke)
    d.rounded_rectangle([bx0, by0, used_end + r, by1], radius=r, fill=PAPER)
    d.rectangle([used_end, by0, tape_end, by1], fill=TAPE)
    if size > 24:  # hatch only where it stays legible
        band = max(SS * 2, round(bh * 0.32))
        seg = Image.new("RGBA", (tape_end - used_end, bh), TAPE)
        sd = ImageDraw.Draw(seg)
        for x in range(-bh, seg.width + bh, band * 2):
            sd.polygon([(x, bh), (x + band, bh), (x + band + bh, 0), (x + bh, 0)], fill=INK)
        img.paste(seg, (used_end, by0))
    return img.resize((size, size), Image.LANCZOS)


def main() -> None:
    out = Path(__file__).parent
    images = [draw(n) for n in SIZES]
    images[-1].save(out / "cleania.ico", sizes=[(n, n) for n in SIZES], append_images=images[:-1])
    images[-1].save(out / "icon-256.png")


if __name__ == "__main__":
    main()
