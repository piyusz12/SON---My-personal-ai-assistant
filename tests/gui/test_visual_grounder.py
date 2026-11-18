# tests/gui/test_visual_grounder.py — Tests for Structured Visual Grounding & Vision LLM Fallback
import io
import time
from unittest.mock import MagicMock, patch
import pytest
from PIL import Image, ImageDraw

from core.execution.tier3_uia.uia_element import BoundingBox
from core.execution.tier4_visual.ocr_engine import OCRDetection, OCREngine
from core.execution.tier4_visual.screen_observer import VisualObservation
from core.execution.tier4_visual.visual_errors import StaleVisualObservationError, VisualGroundingError
from core.execution.tier4_visual.visual_grounder import VisualGrounder, VisualTargetProposal


@pytest.fixture
def sample_observation():
    img = Image.new("RGB", (640, 480), color=(250, 250, 250))
    draw = ImageDraw.Draw(img)
    draw.text((100, 100), "Apply Settings", fill=(0, 0, 0))

    buf = io.BytesIO()
    img.save(buf, format="JPEG")
    return VisualObservation(
        observation_id="obs_ground_1",
        timestamp=time.time(),
        capture_scope="window",
        capture_left=200,
        capture_top=150,
        capture_width=640,
        capture_height=480,
        image_width=640,
        image_height=480,
        image_bytes=buf.getvalue(),
    )


def test_ground_target_ocr_fast_path(sample_observation):
    grounder = VisualGrounder()
    proposal = grounder.ground_target(
        sample_observation,
        target_description="Apply Settings",
        action="click",
    )

    assert proposal.target_description == "Apply Settings"
    assert proposal.source == "ocr"
    assert proposal.action == "click"
    assert proposal.confidence >= 0.5
    assert proposal.bounding_box.width > 0
    assert proposal.bounding_box.height > 0


def test_stale_observation_rejected():
    grounder = VisualGrounder()
    stale_obs = VisualObservation(
        observation_id="obs_old",
        timestamp=time.time() - 10.0,
        capture_scope="window",
        capture_left=0,
        capture_top=0,
        capture_width=100,
        capture_height=100,
        image_width=100,
        image_height=100,
        image_bytes=b"dummy",
    )
    with pytest.raises(StaleVisualObservationError):
        grounder.ground_target(stale_obs, target_description="AnyButton")


def test_ground_target_vision_llm_fallback(sample_observation):
    grounder = VisualGrounder()

    # Mock OCR returning None (icon-based control not found via text)
    with patch.object(grounder.ocr, "find_text", return_value=None), \
         patch("ollama.Client") as mock_ollama_client:

        mock_instance = MagicMock()
        mock_instance.chat.return_value = {
            "message": {
                "content": '{"target_description": "gear icon", "target_type": "icon", "bounding_box": {"left": 550, "top": 20, "width": 30, "height": 30}, "confidence": 0.92, "reason": "Settings gear located at top right toolbar"}'
            }
        }
        mock_ollama_client.return_value = mock_instance

        proposal = grounder.ground_target(
            sample_observation,
            target_description="gear icon",
            action="click",
        )

        assert proposal.target_description == "gear icon"
        assert proposal.source == "vision_llm"
        assert proposal.confidence == 0.92
        assert proposal.bounding_box.left == 550
        assert proposal.bounding_box.top == 20
        assert proposal.bounding_box.width == 30
        assert proposal.bounding_box.height == 30
