# core/execution/tier4_visual/ocr_engine.py — Structured Desktop OCR Engine
"""
Structured OCR and text detection service for Visual Computer Use in SON V3.
Produces normalized OCRDetection instances with bounding boxes and confidence scores.
"""
import io
import logging
from typing import List, Optional
import numpy as np
from PIL import Image
from pydantic import BaseModel, Field

from core.execution.tier3_uia.uia_element import BoundingBox

logger = logging.getLogger(__name__)


class OCRDetection(BaseModel):
    """Structured text detection from visual screen observation."""
    text: str
    bounding_box: BoundingBox
    confidence: float
    source: str = "rapidocr"

    def contains_text(self, query: str) -> bool:
        """Check if detection text matches query (case-insensitive)."""
        return query.lower().strip() in self.text.lower().strip()


class OCREngine:
    """
    Local OCR engine using ONNX Runtime.
    Extracts text regions and bounding boxes offline without cloud dependencies.
    """

    def __init__(self):
        self._engine = None
        self._initialized = False

    def _get_engine(self):
        if not self._initialized:
            try:
                from rapidocr_onnxruntime import RapidOCR
                self._engine = RapidOCR()
                logger.info("[OCREngine] RapidOCR ONNX engine initialized.")
            except Exception as e:
                logger.warning(f"[OCREngine] RapidOCR unavailable ({e}); using fallback.")
                self._engine = None
            self._initialized = True
        return self._engine

    def detect_text(self, image: Image.Image | bytes) -> List[OCRDetection]:
        """
        Extract structured text detections from PIL Image or raw bytes.
        Returns list of OCRDetection objects.
        """
        if isinstance(image, bytes):
            pil_img = Image.open(io.BytesIO(image))
        else:
            pil_img = image

        engine = self._get_engine()
        if not engine:
            return []

        try:
            img_arr = np.array(pil_img)
            results, _ = engine(img_arr)
            if not results:
                return []

            detections: List[OCRDetection] = []
            for item in results:
                dt_boxes, text, score = item
                min_x = int(min(pt[0] for pt in dt_boxes))
                max_x = int(max(pt[0] for pt in dt_boxes))
                min_y = int(min(pt[1] for pt in dt_boxes))
                max_y = int(max(pt[1] for pt in dt_boxes))

                bbox = BoundingBox(
                    left=min_x,
                    top=min_y,
                    right=max_x,
                    bottom=max_y,
                    width=max(0, max_x - min_x),
                    height=max(0, max_y - min_y),
                )
                try:
                    conf = float(score)
                except Exception:
                    conf = 0.5

                detections.append(
                    OCRDetection(
                        text=str(text).strip(),
                        bounding_box=bbox,
                        confidence=conf,
                        source="rapidocr",
                    )
                )

            return detections
        except Exception as e:
            logger.error(f"[OCREngine] Error during text detection: {e}")
            return []

    def find_text(self, image: Image.Image | bytes, query: str) -> Optional[OCRDetection]:
        """Find the best matching text detection for a specific string."""
        detections = self.detect_text(image)
        clean_q = query.lower().strip()

        # 1. Exact match
        for d in detections:
            if d.text.lower() == clean_q:
                return d

        # 2. Substring match
        for d in detections:
            if clean_q in d.text.lower():
                return d

        return None
