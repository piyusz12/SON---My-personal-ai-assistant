# core/execution/tier4_visual/visual_grounder.py — Structured Visual Grounding Engine
"""
Structured visual grounding engine for Visual Computer Use in SON V3.
Produces validated VisualTargetProposal objects via local OCR and Ollama vision models (llama3.2-vision).
Enforces strict offline-first boundaries and coordinate validation.
"""
import base64
import json
import logging
from typing import Any, Dict, List, Optional
from pydantic import BaseModel, Field

from core.execution.tier3_uia.uia_element import BoundingBox
from core.execution.tier4_visual.ocr_engine import OCRDetection, OCREngine
from core.execution.tier4_visual.screen_observer import VisualObservation
from core.execution.tier4_visual.visual_errors import (
    StaleVisualObservationError,
    VisualGroundingError,
)

logger = logging.getLogger(__name__)


class VisualTargetProposal(BaseModel):
    """
    Validated, structured action proposal produced by visual grounding.
    Every coordinate is bounded and validated before physical execution.
    """
    target_description: str
    target_type: str = "button"  # button, text_field, icon, menu_item, checkbox, link
    action: str = "click"        # click, double_click, type_text, scroll
    bounding_box: BoundingBox
    confidence: float = Field(ge=0.0, le=1.0)
    reason: str
    source: str = "ocr"          # "ocr", "vision_llm", "hybrid"
    expected_outcome: Optional[str] = None
    observation_id: str


class VisualGrounder:
    """
    Locates UI controls within visual observations.
    Prefers fast local OCR for textual controls and falls back to local vision LLM
    for visual/iconic elements.
    """

    def __init__(
        self,
        ocr_engine: Optional[OCREngine] = None,
        vision_model: str = "llama3.2-vision:latest",
    ):
        self.ocr = ocr_engine or OCREngine()
        self.vision_model = vision_model

    def ground_target(
        self,
        observation: VisualObservation,
        target_description: str,
        action: str = "click",
        confidence_threshold: float = 0.5,
    ) -> VisualTargetProposal:
        """
        Locate target element in visual observation.
        1. Fast OCR search.
        2. Local Vision LLM grounding if OCR does not match.
        """
        if observation.is_stale(max_age_seconds=5.0):
            raise StaleVisualObservationError(
                f"Visual observation '{observation.observation_id}' is stale (>5.0s old)."
            )

        # 1. Fast Path: Local OCR Text Grounding
        detection: Optional[OCRDetection] = self.ocr.find_text(
            observation.image_bytes,
            query=target_description,
        )
        if detection and detection.confidence >= confidence_threshold:
            logger.info(f"[VisualGrounder] Grounded '{target_description}' via OCR (conf={detection.confidence:.2f})")
            return VisualTargetProposal(
                target_description=target_description,
                target_type="button" if "click" in action else "text_field",
                action=action,
                bounding_box=detection.bounding_box,
                confidence=detection.confidence,
                reason=f"Located matching text '{detection.text}' via local OCR",
                source="ocr",
                expected_outcome=f"Target element '{target_description}' activated",
                observation_id=observation.observation_id,
            )

        # 2. Vision Model Grounding (Local Ollama llama3.2-vision)
        return self._ground_with_vision_llm(
            observation=observation,
            target_description=target_description,
            action=action,
            confidence_threshold=confidence_threshold,
        )

    def _ground_with_vision_llm(
        self,
        observation: VisualObservation,
        target_description: str,
        action: str,
        confidence_threshold: float,
    ) -> VisualTargetProposal:
        """Query local Ollama vision model with structured JSON prompt."""
        try:
            import ollama
            from core.config import Config

            b64_img = base64.b64encode(observation.image_bytes).decode("utf-8")
            client = ollama.Client(host=getattr(Config, "OLLAMA_HOST", "http://127.0.0.1:11434"))

            prompt = (
                f"You are a computer vision grounding assistant. Locate the following UI element: '{target_description}'.\n"
                f"The image resolution is {observation.image_width}x{observation.image_height}.\n"
                f"Respond ONLY with a JSON object strictly matching this schema:\n"
                f"{{\n"
                f'  "target_description": "{target_description}",\n'
                f'  "target_type": "button",\n'
                f'  "bounding_box": {{"left": 100, "top": 50, "right": 180, "bottom": 85, "width": 80, "height": 35}},\n'
                f'  "confidence": 0.9,\n'
                f'  "reason": "Detailed visual explanation"\n'
                f"}}"
            )

            res = client.chat(
                model=self.vision_model,
                messages=[{
                    "role": "user",
                    "content": prompt,
                    "images": [b64_img],
                }],
                format="json",
            )

            content = res.get("message", {}).get("content", "{}")
            data = json.loads(content)

            bbox_data = data.get("bounding_box", {})
            left = int(bbox_data.get("left", 0))
            top = int(bbox_data.get("top", 0))
            width = int(bbox_data.get("width", 50))
            height = int(bbox_data.get("height", 30))
            right = int(bbox_data.get("right", left + width))
            bottom = int(bbox_data.get("bottom", top + height))

            # Clamp coordinates to screenshot dimensions
            left = max(0, min(left, observation.image_width - 1))
            top = max(0, min(top, observation.image_height - 1))
            width = max(1, min(width, observation.image_width - left))
            height = max(1, min(height, observation.image_height - top))

            bbox = BoundingBox(
                left=left,
                top=top,
                right=left + width,
                bottom=top + height,
                width=width,
                height=height,
            )

            conf = float(data.get("confidence", 0.6))
            if conf < confidence_threshold:
                raise VisualGroundingError(
                    f"Vision model confidence {conf:.2f} is below threshold {confidence_threshold:.2f}"
                )

            return VisualTargetProposal(
                target_description=target_description,
                target_type=data.get("target_type", "button"),
                action=action,
                bounding_box=bbox,
                confidence=conf,
                reason=data.get("reason", "Detected via local vision model"),
                source="vision_llm",
                expected_outcome=f"Target element '{target_description}' activated",
                observation_id=observation.observation_id,
            )
        except Exception as e:
            raise VisualGroundingError(
                f"Failed to ground target '{target_description}' visually: {e}"
            ) from e
