"""Prepare MiniBrowser's Windows icons and a small-size inspection sheet."""

from pathlib import Path
from PIL import Image, ImageDraw, ImageFont


ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "src-tauri" / "icons" / "minibrowser-logo-source.png"
ICON_DIR = ROOT / "src-tauri" / "icons"


def main() -> None:
    source = Image.open(SOURCE).convert("RGBA")
    if source.width != source.height:
        raise ValueError("Logo source must be square")

    icon = source.resize((512, 512), Image.Resampling.LANCZOS)
    icon.save(ICON_DIR / "icon.png", optimize=True)
    icon.save(
        ICON_DIR / "icon.ico",
        format="ICO",
        sizes=[(size, size) for size in (16, 24, 32, 48, 64, 128, 256)],
    )

    sheet = Image.new("RGB", (760, 370), "#f1f3f6")
    draw = ImageDraw.Draw(sheet)
    font = ImageFont.truetype("arial.ttf", 16)
    sizes = (16, 24, 32, 48, 64)
    for row, (background, label) in enumerate(
        (("#24252a", "Dark taskbar"), ("#f1f3f6", "Light desktop"))
    ):
        y = 16 + row * 180
        draw.rounded_rectangle((14, y, 746, y + 164), radius=12, fill=background)
        draw.text((30, y + 16), label, fill="white" if row == 0 else "#24252a", font=font)
        for column, size in enumerate(sizes):
            center_x = 95 + column * 145
            sample = source.resize((size, size), Image.Resampling.LANCZOS)
            sheet.paste(sample, (center_x - size // 2, y + 95 - size // 2), sample)
            label_color = "#dddddd" if row == 0 else "#444444"
            draw.text((center_x - 20, y + 139), f"{size}px", fill=label_color, font=font)
    sheet.save(ICON_DIR / "taskbar-preview.png", optimize=True)


if __name__ == "__main__":
    main()
