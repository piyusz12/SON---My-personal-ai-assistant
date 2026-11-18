# tests/gui/test_action_verifier.py — Tests for Visual Action Verification
import io
import time
from unittest.mock import MagicMock
import pytest
from PIL import Image, ImageDraw

from core.execution.tier4_visual.action_verifier import ActionVerifier, VerificationResult
from core.execution.tier4_visual.ocr_engine import OCRDetection, OCREngine
from core.execution.tier4_visual.screen_observer import VisualObservation


@pytest.fixture
def verifier():
    return ActionVerifier()


def make_obs(text_to_draw: str, obs_id: str) -> VisualObservation:
    img = Image.new("RGB", (300, 100), color=(255, 255, 255))
    draw = ImageDraw.Draw(img)
    draw.text((20, 30), text_to_draw, fill=(0, 0, 0))
    buf = io.BytesIO()
    img.save(buf, format="JPEG")
    return VisualObservation(
        observation_id=obs_id,
        timestamp=time.time(),
        capture_scope="window",
        capture_left=0,
        capture_top=0,
        capture_width=300,
        capture_height=100,
        image_width=300,
        image_height=100,
        image_bytes=buf.getvalue(),
    )


def test_verify_action_outcome_ocr_expected_text_matched(verifier):
    before_obs = make_obs("Initial State", "obs_1")
    after_obs = make_obs("Saved Successfully", "obs_2")

    result: VerificationResult = verifier.verify_action_outcome(
        before_obs=before_obs,
        after_obs=after_obs,
        action_id="act_123",
        expected_text="Saved Successfully",
    )

    assert result.verified is True
    assert result.verification_method == "ocr_text_match"
    assert "Saved Successfully" in (result.observed_state or "")


def test_verify_action_outcome_inconclusive_halts(verifier):
    # Both before and after are identical
    before_obs = make_obs("Static State", "obs_1")
    after_obs = make_obs("Static State", "obs_2")

    result: VerificationResult = verifier.verify_action_outcome(
        before_obs=before_obs,
        after_obs=after_obs,
        action_id="act_456",
        expected_text="New Text Expected",
    )

    assert result.verified is False
    assert result.verification_method == "inconclusive"
    assert "Halting to avoid duplicate action" in result.explanation
