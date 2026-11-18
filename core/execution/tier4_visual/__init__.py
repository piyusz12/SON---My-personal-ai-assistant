# core/execution/tier4_visual/__init__.py — Tier 4 Visual Computer Use Subsystem
"""
Tier 4: Visual Computer Use Adapter for SON V3.
Performs visual observation, OCR text extraction, visual target grounding,
controlled coordinate-validated physical input, and pre/post-action outcome verification.
"""
import logging
import time
import uuid
from typing import Any, Dict, Optional

from core.execution.execution_context import ExecutionContext
from core.execution.execution_result import (
    ExecutionResult,
    ExecutionStatus,
    TierLevel,
)
from core.execution.tier4_visual.action_verifier import ActionVerifier
from core.execution.tier4_visual.coordinate_mapper import CoordinateMapper
from core.execution.tier4_visual.ocr_engine import OCREngine
from core.execution.tier4_visual.screen_observer import ScreenObserver
from core.execution.tier4_visual.visual_action import VisualActionExecutor
from core.execution.tier4_visual.visual_errors import VisualError
from core.execution.tier4_visual.visual_grounder import VisualGrounder
from core.security.audit_logger import audit_logger

logger = logging.getLogger(__name__)


class VisualTier:
    """Tier 4: Visual Computer Use Operations Adapter."""

    def __init__(self):
        self.mapper = CoordinateMapper()
        self.observer = ScreenObserver(mapper=self.mapper)
        self.ocr = OCREngine()
        self.grounder = VisualGrounder(ocr_engine=self.ocr)
        self.executor = VisualActionExecutor(mapper=self.mapper)
        self.verifier = ActionVerifier(ocr_engine=self.ocr)

    def execute(
        self,
        tool_name: str,
        arguments: Dict[str, Any],
        context: Optional[ExecutionContext] = None,
    ) -> ExecutionResult:
        """Execute a Visual Computer Use tool operation with bounded verification."""
        start = time.perf_counter()
        ctx = context or ExecutionContext()
        output: Any = None
        error: Optional[str] = None
        status = ExecutionStatus.SUCCESS

        try:
            # ── Observation & OCR Tools ──────────────────────────────
            if tool_name == "visual_capture_screen":
                hwnd = arguments.get("hwnd")
                if hwnd:
                    obs = self.observer.capture_window(int(hwnd), window_title=arguments.get("title"))
                else:
                    obs = self.observer.capture_virtual_desktop()

                output = {
                    "observation_id": obs.observation_id,
                    "scope": obs.capture_scope,
                    "width": obs.image_width,
                    "height": obs.image_height,
                    "timestamp": obs.timestamp,
                    "scaling_factor": obs.scaling_factor,
                }

            elif tool_name == "visual_ocr_read_screen":
                hwnd = arguments.get("hwnd")
                if hwnd:
                    obs = self.observer.capture_window(int(hwnd), window_title=arguments.get("title"))
                else:
                    obs = self.observer.capture_virtual_desktop()

                detections = self.ocr.detect_text(obs.image_bytes)
                output = {
                    "observation_id": obs.observation_id,
                    "detections_count": len(detections),
                    "detections": [d.model_dump() for d in detections],
                    "raw_text": "\n".join(d.text for d in detections),
                }

            # ── Ground & Execute Visual Actions ──────────────────────
            elif tool_name == "visual_ground_and_click":
                target_desc = str(arguments.get("target_description", ""))
                hwnd = arguments.get("hwnd")
                expected_text = arguments.get("expected_text")

                # 1. Pre-action observation
                if hwnd:
                    before_obs = self.observer.capture_window(int(hwnd), window_title=arguments.get("title"))
                else:
                    before_obs = self.observer.capture_virtual_desktop()

                # 2. Visual grounding
                proposal = self.grounder.ground_target(
                    observation=before_obs,
                    target_description=target_desc,
                    action="click",
                )

                # 3. Controlled click execution
                action_res = self.executor.execute_click(before_obs, proposal)
                if not action_res.success:
                    status = ExecutionStatus.FAILURE
                    error = action_res.error
                    output = action_res.model_dump()
                else:
                    time.sleep(0.1)  # Allow UI to react
                    # 4. Post-action observation & verification
                    if hwnd:
                        after_obs = self.observer.capture_window(int(hwnd))
                    else:
                        after_obs = self.observer.capture_virtual_desktop()

                    ver_res = self.verifier.verify_action_outcome(
                        before_obs=before_obs,
                        after_obs=after_obs,
                        action_id=str(uuid.uuid4()),
                        expected_text=expected_text,
                    )
                    output = {
                        "action": action_res.model_dump(),
                        "proposal": proposal.model_dump(),
                        "verification": ver_res.model_dump(),
                    }

            elif tool_name == "visual_ground_and_type":
                target_desc = str(arguments.get("target_description", ""))
                text_to_type = str(arguments.get("text", ""))
                hwnd = arguments.get("hwnd")
                clear_first = bool(arguments.get("clear_first", False))

                # 1. Pre-action observation
                if hwnd:
                    before_obs = self.observer.capture_window(int(hwnd), window_title=arguments.get("title"))
                else:
                    before_obs = self.observer.capture_virtual_desktop()

                # 2. Visual grounding
                proposal = self.grounder.ground_target(
                    observation=before_obs,
                    target_description=target_desc,
                    action="type_text",
                )

                # 3. Controlled typing execution
                action_res = self.executor.execute_type_text(
                    before_obs,
                    proposal,
                    text=text_to_type,
                    clear_first=clear_first,
                )
                if not action_res.success:
                    status = ExecutionStatus.FAILURE
                    error = action_res.error
                    output = action_res.model_dump()
                else:
                    time.sleep(0.1)
                    # 4. Post-action verification (check if typed text appears)
                    if hwnd:
                        after_obs = self.observer.capture_window(int(hwnd))
                    else:
                        after_obs = self.observer.capture_virtual_desktop()

                    ver_res = self.verifier.verify_action_outcome(
                        before_obs=before_obs,
                        after_obs=after_obs,
                        action_id=str(uuid.uuid4()),
                        expected_text=text_to_type,
                    )
                    output = {
                        "action": action_res.model_dump(),
                        "proposal": proposal.model_dump(),
                        "verification": ver_res.model_dump(),
                    }

            elif tool_name == "visual_hotkey":
                k1 = str(arguments.get("key1", ""))
                k2 = str(arguments.get("key2", ""))
                action_res = self.executor.execute_hotkey(k1, k2)
                output = action_res.model_dump()
                if not action_res.success:
                    status = ExecutionStatus.FAILURE
                    error = action_res.error

            else:
                status = ExecutionStatus.FAILURE
                error = f"Unsupported Tier 4 Visual tool: '{tool_name}'"

        except VisualError as ve:
            status = ExecutionStatus.FAILURE
            error = str(ve)
        except Exception as e:
            logger.exception(f"[VisualTier] Error executing '{tool_name}': {e}")
            status = ExecutionStatus.FAILURE
            error = str(e)

        duration = (time.perf_counter() - start) * 1000.0
        ev_type = "VISUAL_ACTION_COMPLETED" if status == ExecutionStatus.SUCCESS else "VISUAL_ACTION_FAILED"
        audit_logger.log_event(
            event_type=ev_type,
            tool_name=tool_name,
            arguments=arguments,
            status=status.value,
            details={"duration_ms": duration, "error": error},
        )

        return ExecutionResult(
            status=status,
            output=output,
            error=error,
            tier_used=TierLevel.TIER4_VISUAL,
            tool_name=tool_name,
            duration_ms=duration,
            verified=(status == ExecutionStatus.SUCCESS),
        )
