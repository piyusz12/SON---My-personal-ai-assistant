# core/execution/tier4_visual/action_verifier.py — Visual Action Verification Engine
"""
Pre-action and post-action verification engine for Visual Computer Use in SON V3.
Compares visual observations and OCR state before and after physical mutations to confirm success.
"""
import io
import logging
import time
from typing import Optional, Tuple
import cv2
import numpy as np
from PIL import Image
from pydantic import BaseModel

from core.execution.tier4_visual.ocr_engine import OCREngine
from core.execution.tier4_visual.screen_observer import VisualObservation

logger = logging.getLogger(__name__)


class VerificationResult(BaseModel):
    """Structured report of post-action state verification."""
    verified: bool
    verification_method: str  # "ocr_text_match", "visual_difference", "window_title", "inconclusive"
    expected_state: Optional[str] = None
    observed_state: Optional[str] = None
    confidence: float = 0.0
    action_id: str
    explanation: str


class ActionVerifier:
    """Verifies outcome of visual and physical GUI mutations."""

    def __init__(self, ocr_engine: Optional[OCREngine] = None):
        self.ocr = ocr_engine or OCREngine()

    def verify_action_outcome(
        self,
        before_obs: VisualObservation,
        after_obs: VisualObservation,
        action_id: str,
        expected_text: Optional[str] = None,
        min_difference_threshold: float = 0.005,
    ) -> VerificationResult:
        """
        Compare before and after visual observations:
        1. If expected_text is supplied, verify it appeared via OCR in after_obs.
        2. Otherwise, check for detectable pixel changes in the region.
        """
        # 1. OCR text verification (High confidence)
        if expected_text:
            detection = self.ocr.find_text(after_obs.image_bytes, expected_text)
            if detection:
                return VerificationResult(
                    verified=True,
                    verification_method="ocr_text_match",
                    expected_state=expected_text,
                    observed_state=detection.text,
                    confidence=detection.confidence,
                    action_id=action_id,
                    explanation=f"Successfully verified that expected text '{expected_text}' appeared on screen.",
                )

        # 2. Visual pixel difference verification
        try:
            img1 = cv2.imdecode(np.frombuffer(before_obs.image_bytes, np.uint8), cv2.IMREAD_GRAYSCALE)
            img2 = cv2.imdecode(np.frombuffer(after_obs.image_bytes, np.uint8), cv2.IMREAD_GRAYSCALE)

            if img1 is not None and img2 is not None and img1.shape == img2.shape:
                # Compute absolute difference
                diff = cv2.absdiff(img1, img2)
                non_zero = np.count_nonzero(diff > 25)
                total_pixels = diff.size
                change_ratio = non_zero / float(total_pixels)

                if change_ratio >= min_difference_threshold:
                    return VerificationResult(
                        verified=True,
                        verification_method="visual_difference",
                        expected_state="UI state modification",
                        observed_state=f"Pixel change ratio: {change_ratio*100:.2f}%",
                        confidence=min(1.0, change_ratio * 10),
                        action_id=action_id,
                        explanation=f"Detected visible UI update ({change_ratio*100:.2f}% of pixels modified).",
                    )
        except Exception as e:
            logger.debug(f"[ActionVerifier] OpenCV diff comparison warning: {e}")

        # 3. Inconclusive outcome
        return VerificationResult(
            verified=False,
            verification_method="inconclusive",
            expected_state=expected_text or "Visible UI change",
            observed_state="No detectable change observed",
            confidence=0.0,
            action_id=action_id,
            explanation="Post-action observation showed no conclusive state transition. Halting to avoid duplicate action.",
        )
