# tests/gui/test_coordinate_mapper.py — Tests for DPI and Multi-Monitor Coordinate Mapper
from unittest.mock import MagicMock, patch
import pytest

from core.execution.tier4_visual.coordinate_mapper import (
    CoordinateMapper,
    VirtualScreenMetrics,
    WindowGeometry,
)
from core.execution.tier4_visual.visual_errors import InvalidCoordinatesError


@pytest.fixture
def mapper():
    return CoordinateMapper()


@pytest.fixture
def mock_virtual_screen():
    # Multi-monitor setup: primary (1920x1080) + secondary left monitor (-1920 to 0)
    return VirtualScreenMetrics(left=-1920, top=0, width=3840, height=1080)


def test_virtual_screen_metrics(mapper):
    metrics = mapper.get_virtual_screen_metrics()
    assert metrics.width > 0
    assert metrics.height > 0
    assert metrics.right == metrics.left + metrics.width
    assert metrics.bottom == metrics.top + metrics.height


def test_calculate_safe_click_point(mapper):
    # Bounding box: left=100, top=200, width=100, height=50
    cx, cy = mapper.calculate_safe_click_point(100, 200, 100, 50, inset_pct=0.1)
    # Center must be exactly within the inset area
    assert cx == 150
    assert cy == 225


def test_calculate_safe_click_point_invalid_dimensions(mapper):
    with pytest.raises(InvalidCoordinatesError):
        mapper.calculate_safe_click_point(10, 10, 0, 50)


def test_map_screenshot_to_desktop(mapper):
    # Screenshot is downscaled: 1280x720 from a 2560x1440 monitor at (0, 0)
    desktop_x, desktop_y = mapper.map_screenshot_to_desktop(
        pixel_x=640,
        pixel_y=360,
        shot_width=1280,
        shot_height=720,
        capture_left=0,
        capture_top=0,
        capture_width=2560,
        capture_height=1440,
    )
    assert desktop_x == 1280
    assert desktop_y == 720


def test_map_screenshot_to_desktop_with_offset(mapper):
    # Capture window at offset left=500, top=300, width=800, height=600
    desktop_x, desktop_y = mapper.map_screenshot_to_desktop(
        pixel_x=400,
        pixel_y=300,
        shot_width=800,
        shot_height=600,
        capture_left=500,
        capture_top=300,
        capture_width=800,
        capture_height=600,
    )
    assert desktop_x == 900
    assert desktop_y == 600


def test_map_window_relative_to_desktop(mapper):
    win = WindowGeometry(hwnd=12345, left=200, top=150, width=800, height=600, dpi=120, scaling_factor=1.25)
    dx, dy = mapper.map_window_relative_to_desktop(50, 75, win)
    assert dx == 250
    assert dy == 225


def test_validate_screen_point_within_virtual_screen(mapper, mock_virtual_screen):
    with patch.object(mapper, "get_virtual_screen_metrics", return_value=mock_virtual_screen):
        # Point on secondary left monitor (negative coordinate)
        mapper.validate_screen_point(-500, 400)
        # Point on primary monitor
        mapper.validate_screen_point(1000, 500)


def test_validate_screen_point_out_of_bounds_rejected(mapper, mock_virtual_screen):
    with patch.object(mapper, "get_virtual_screen_metrics", return_value=mock_virtual_screen):
        # Far off the left
        with pytest.raises(InvalidCoordinatesError):
            mapper.validate_screen_point(-2500, 400)
        # Far off the right
        with pytest.raises(InvalidCoordinatesError):
            mapper.validate_screen_point(2500, 400)


def test_validate_screen_point_escapes_target_window_rejected(mapper, mock_virtual_screen):
    win = WindowGeometry(hwnd=999, left=100, top=100, width=500, height=400)
    with patch.object(mapper, "get_virtual_screen_metrics", return_value=mock_virtual_screen):
        # Point inside window
        mapper.validate_screen_point(200, 200, target_window=win)

        # Point outside window bounds
        with pytest.raises(InvalidCoordinatesError):
            mapper.validate_screen_point(800, 800, target_window=win)
