# tests/gui/test_ocr_grounding.py — Tests for Structured OCR Detection
import pytest
from PIL import Image, ImageDraw

from core.execution.tier4_visual.ocr_engine import OCREngine, OCRDetection


@pytest.fixture
def ocr_engine():
    return OCREngine()


def test_detect_text_from_synthetic_image(ocr_engine):
    # Create white canvas with black text
    img = Image.new("RGB", (300, 100), color=(255, 255, 255))
    draw = ImageDraw.Draw(img)
    draw.text((30, 40), "Confirm Order", fill=(0, 0, 0))

    detections = ocr_engine.detect_text(img)
    assert len(detections) >= 1
    d = detections[0]
    assert "confirm" in d.text.lower()
    assert d.bounding_box.width > 0
    assert d.bounding_box.height > 0
    assert d.confidence > 0.0


def test_find_text_exact_and_substring_matching(ocr_engine):
    img = Image.new("RGB", (300, 100), color=(255, 255, 255))
    draw = ImageDraw.Draw(img)
    draw.text((20, 30), "Save Changes", fill=(0, 0, 0))

    # Exact or substring match
    d1 = ocr_engine.find_text(img, "Save Changes")
    assert d1 is not None
    assert "save" in d1.text.lower()

    d2 = ocr_engine.find_text(img, "Save")
    assert d2 is not None

    d_none = ocr_engine.find_text(img, "NonExistentWord123")
    assert d_none is None
