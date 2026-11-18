# tests/gui/test_visual_capture.py — Tests for Screen Observation Service
import time
from unittest.mock import MagicMock, patch
import pytest
from PIL import Image

from core.execution.tier4_visual.coordinate_mapper import VirtualScreenMetrics, WindowGeometry
from core.execution.tier4_visual.screen_observer import ScreenObserver, VisualObservation


@pytest.fixture
def observer():
    return ScreenObserver()


def test_visual_observation_staleness():
    obs = VisualObservation(
        observation_id="test_obs",
        timestamp=time.time() - 10.0,  # 10s old
        capture_scope="window",
        capture_left=0,
        capture_top=0,
        capture_width=800,
        capture_height=600,
        image_width=800,
        image_height=600,
        image_bytes=b"dummy_bytes",
    )
    assert obs.is_stale(max_age_seconds=5.0) is True

    fresh_obs = VisualObservation(
        observation_id="fresh_obs",
        timestamp=time.time(),
        capture_scope="window",
        capture_left=0,
        capture_top=0,
        capture_width=800,
        capture_height=600,
        image_width=800,
        image_height=600,
        image_bytes=b"dummy_bytes",
    )
    assert fresh_obs.is_stale(max_age_seconds=5.0) is False


def test_capture_window_in_memory_no_disk_leak(observer):
    mock_geom = WindowGeometry(hwnd=123, left=100, top=100, width=400, height=300, dpi=96, scaling_factor=1.0)
    mock_shot = MagicMock()
    mock_shot.size = (400, 300)
    mock_shot.bgra = b"\x00" * (400 * 300 * 4)

    with patch.object(observer.mapper, "get_window_geometry", return_value=mock_geom), \
         patch("mss.mss") as mock_mss:
        mock_mss_instance = MagicMock()
        mock_mss_instance.grab.return_value = mock_shot
        mock_mss.return_value.__enter__.return_value = mock_mss_instance

        obs = observer.capture_window(hwnd=123, window_title="Test App")
        assert obs.capture_scope == "window"
        assert obs.target_hwnd == 123
        assert obs.target_window_title == "Test App"
        assert len(obs.image_bytes) > 0

        # Verify PIL conversion works from in-memory bytes
        pil_img = obs.to_pil_image()
        assert pil_img.size == (obs.image_width, obs.image_height)
