"""Make clean rendered pages look like phone photos (deterministic)."""
from __future__ import annotations

import hashlib
from io import BytesIO

import numpy as np
import pypdfium2 as pdfium
from PIL import Image, ImageEnhance, ImageFilter

DPI = 200


def seed_for(case_id: str, kind: str) -> int:
    return int.from_bytes(hashlib.sha256(f"{case_id}/{kind}".encode()).digest()[:8], "big")


def pdf_page_count(pdf_bytes: bytes) -> int:
    return len(pdfium.PdfDocument(pdf_bytes))


def photoize(pdf_bytes: bytes, seed: int) -> Image.Image:
    """Rasterize page 1, then rotate 1-5 degrees, add noise and blur, lower contrast."""
    rng = np.random.default_rng(seed)
    page = pdfium.PdfDocument(pdf_bytes)[0]
    img = page.render(scale=DPI / 72).to_pil().convert("RGB")
    angle = float(rng.uniform(1, 5)) * float(rng.choice([-1, 1]))
    img = img.rotate(angle, expand=True, resample=Image.BICUBIC, fillcolor=(235, 235, 232))
    img = img.filter(ImageFilter.GaussianBlur(radius=1.0))
    img = ImageEnhance.Contrast(img).enhance(0.75)
    arr = np.asarray(img).astype(np.float32)
    arr += rng.normal(0, 8, arr.shape)
    return Image.fromarray(np.clip(arr, 0, 255).astype(np.uint8))


def png_bytes(img: Image.Image) -> bytes:
    buf = BytesIO()
    img.save(buf, format="PNG")
    return buf.getvalue()
