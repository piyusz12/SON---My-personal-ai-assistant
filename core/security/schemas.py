# core/security/schemas.py — Pydantic Schemas for Tool Argument Validation
"""
Strict Pydantic models for tool argument validation and execution contracts.
Enforces type safety, constraints, bounds, directory traversal prevention,
SSRF defense, and path integrity before tool dispatch.
"""

import ipaddress
from pathlib import Path
from typing import Any, Optional
from urllib.parse import urlparse
from pydantic import BaseModel, ConfigDict, Field, field_validator, model_validator


class StrictToolParams(BaseModel):
    """Base parameter model forbidding extra/unexpected arguments to prevent parameter injection."""
    model_config = ConfigDict(extra="forbid")


# ══════════════════════════════════════════════════════════════
# Central Tool Execution Contracts
# ══════════════════════════════════════════════════════════════

class ToolExecutionRequest(BaseModel):
    """Central typed execution request contract for all tool operations."""
    request_id: str = Field(..., description="Unique request identifier.")
    user_id: str = Field(..., min_length=1, description="Authenticated user identifier.")
    session_id: str = Field(..., min_length=1, description="Cryptographic session identifier.")
    tool_name: str = Field(..., min_length=1, description="Registered tool name.")
    arguments: dict[str, Any] = Field(default_factory=dict, description="Tool invocation arguments.")
    risk_level: str = Field("low", description="Evaluated risk tier (read_only, low, medium, high, critical).")
    approval_request_id: Optional[str] = Field(None, description="Cryptographic approval request ID if required.")
    execution_timeout: float = Field(30.0, ge=0.01, le=600.0, description="Execution timeout in seconds.")
    execution_metadata: dict[str, Any] = Field(default_factory=dict, description="Metadata and tracing tags.")

    model_config = ConfigDict(extra="forbid")


class ToolExecutionResult(BaseModel):
    """Central typed execution result contract for all tool operations."""
    request_id: str = Field(..., description="Correlating request identifier.")
    tool_name: str = Field(..., description="Executed tool name.")
    status: str = Field(..., description="Execution status code (SUCCESS, ERROR, DENIED, TIMEOUT, etc.).")
    success: bool = Field(..., description="Whether execution completed successfully.")
    result: str = Field(..., description="Validated, sanitized result string.")
    error_code: Optional[str] = Field(None, description="Normalized error category or code.")
    execution_duration: float = Field(0.0, ge=0.0, description="Execution duration in seconds.")
    validation_status: str = Field("VALIDATED", description="Result validation status.")
    audit_reference: Optional[str] = Field(None, description="Cryptographic audit event ID or hash.")
    execution_metadata: dict[str, Any] = Field(default_factory=dict, description="Result metadata.")

    model_config = ConfigDict(extra="forbid")


# ══════════════════════════════════════════════════════════════
# Security Validation Helpers
# ══════════════════════════════════════════════════════════════

FORBIDDEN_WRITE_EXTENSIONS = {
    ".exe", ".dll", ".bat", ".cmd", ".vbs", ".vbe", ".js", ".jse",
    ".wsf", ".wsh", ".ps1", ".ps1xml", ".ps2", ".psc1", ".psc2",
    ".msh", ".msh1", ".msh2", ".mshxml", ".msh1xml", ".msh2xml",
    ".scf", ".lnk", ".inf", ".reg", ".pif", ".scr", ".cpl", ".msi", ".msp"
}

FORBIDDEN_SSRF_HOSTS = {
    "localhost", "127.0.0.1", "0.0.0.0", "::1",
    "169.254.169.254", "metadata.google.internal",
    "instance-data",
}


def _validate_safe_url(v: str) -> str:
    cleaned = v.strip()
    if not (cleaned.startswith("http://") or cleaned.startswith("https://")):
        raise ValueError("URL must start with http:// or https://")
    try:
        parsed = urlparse(cleaned)
        hostname = (parsed.hostname or "").lower()
        if not hostname:
            raise ValueError("URL must contain a valid hostname.")
        if hostname in FORBIDDEN_SSRF_HOSTS:
            raise ValueError(f"Access to private/metadata host '{hostname}' is forbidden (SSRF protection).")
        try:
            ip = ipaddress.ip_address(hostname)
            if ip.is_private or ip.is_loopback or ip.is_link_local or ip.is_reserved:
                raise ValueError(f"Access to private IP address '{hostname}' is forbidden (SSRF protection).")
        except ValueError:
            pass  # Normal domain name
    except ValueError:
        raise
    except Exception as e:
        raise ValueError(f"Invalid URL representation: {e}")
    return cleaned


# ══════════════════════════════════════════════════════════════
# Tool Parameter Models
# ══════════════════════════════════════════════════════════════

class ExecuteCodeParams(StrictToolParams):
    """Parameters for executing code in the E2B isolated sandbox."""
    code: str = Field(..., min_length=1, max_length=50000, description="Python code to execute inside the isolated sandbox.")
    timeout: int = Field(30, ge=1, le=300, description="Execution timeout in seconds.")


class ExecuteSandboxCommandParams(StrictToolParams):
    """Parameters for executing terminal command inside E2B isolated sandbox."""
    command: str = Field(..., min_length=1, max_length=2000, description="Terminal command to run inside sandbox.")
    timeout: int = Field(30, ge=1, le=300, description="Execution timeout in seconds.")


def _validate_basic_path(v: str, field_desc: str = "Path") -> str:
    cleaned = (v or "").strip().strip("'\"")
    if not cleaned:
        raise ValueError(f"{field_desc} cannot be empty.")
    if "\x00" in cleaned:
        raise ValueError(f"{field_desc} cannot contain null bytes.")
    norm = cleaned.replace("\\", "/")
    if any(part == ".." for part in norm.split("/")):
        raise ValueError(f"Directory traversal sequence '..' is forbidden in '{cleaned}'.")
    return cleaned


class ReadFileParams(StrictToolParams):
    """Parameters for reading a file safely."""
    path: str = Field(..., min_length=1, description="Path to the file to read.")
    max_lines: int = Field(200, ge=1, le=5000, description="Maximum number of lines to return.")

    @field_validator("path")
    @classmethod
    def validate_path(cls, v: str) -> str:
        return _validate_basic_path(v, "File path")


class WriteFileParams(StrictToolParams):
    """Parameters for writing a file."""
    path: str = Field(..., min_length=1, description="Destination file path.")
    content: str = Field(..., max_length=1000000, description="Content to write.")

    @field_validator("path")
    @classmethod
    def validate_path(cls, v: str) -> str:
        cleaned = _validate_basic_path(v, "File path")

        # Reject executable/script extensions
        suffix = Path(cleaned).suffix.lower()
        if suffix in FORBIDDEN_WRITE_EXTENSIONS:
            raise ValueError(f"Writing executable or script files ({suffix}) is strictly forbidden.")

        # Reject attempts to overwrite protected Windows system roots directly
        try:
            resolved = str(Path(cleaned).resolve()).lower()
        except Exception:
            resolved = cleaned.lower()
        if "c:\\windows" in resolved or "system32" in resolved:
            raise ValueError(f"Writing to protected Windows system directory '{cleaned}' is forbidden.")
        return cleaned


class DeletePathParams(StrictToolParams):
    """Parameters for deleting a file or directory (HIGH RISK)."""
    path: str = Field(..., min_length=1, description="Target path to delete.")

    @field_validator("path")
    @classmethod
    def validate_path(cls, v: str) -> str:
        cleaned = _validate_basic_path(v, "Path to delete")

        # Block drive root or filesystem root deletions (e.g. C:\ or C: or /)
        try:
            resolved = Path(cleaned).resolve()
        except Exception:
            resolved = Path(cleaned)

        resolved_str = str(resolved).rstrip("\\/")
        anchor_str = str(resolved.anchor).rstrip("\\/") if hasattr(resolved, "anchor") else ""
        if (
            (anchor_str and resolved_str == anchor_str)
            or str(resolved).endswith(":\\")
            or str(resolved).endswith(":/")
            or cleaned.strip("\\/") in ("C:", "D:", "E:", "F:", "c:", "d:", "e:", "f:", "/")
        ):
            raise ValueError(f"Deleting drive root '{cleaned}' is strictly forbidden.")
        return cleaned


class OpenAppParams(StrictToolParams):
    """Parameters for opening an application."""
    name: str = Field(..., min_length=1, max_length=200, description="Application or workspace name.")

    @model_validator(mode="before")
    @classmethod
    def _remap_aliases(cls, data: Any) -> Any:
        if isinstance(data, dict):
            data = dict(data)
            if "name" not in data or not data["name"]:
                for alias in ("filename", "app_name", "application", "app", "target"):
                    if alias in data and data[alias]:
                        data["name"] = str(data.pop(alias))
                        break
            for alias in ("filename", "app_name", "application", "app", "target"):
                data.pop(alias, None)
        return data


class CloseAppParams(StrictToolParams):
    """Parameters for closing an application (HIGH RISK)."""
    name: str = Field(..., min_length=1, max_length=100, description="Application name to terminate.")

    @model_validator(mode="before")
    @classmethod
    def _remap_aliases(cls, data: Any) -> Any:
        if isinstance(data, dict):
            data = dict(data)
            if "name" not in data or not data["name"]:
                for alias in ("filename", "app", "application", "target", "doc", "document"):
                    if alias in data and data[alias]:
                        val = str(data.pop(alias))
                        if val.lower().endswith((".docx", ".doc")):
                            data["name"] = "winword"
                        else:
                            data["name"] = val
                        break
            # Retain only allowed fields
            data = {k: v for k, v in data.items() if k == "name"}
        return data


class SetVolumeParams(StrictToolParams):
    """Parameters for setting system volume."""
    level: int = Field(..., ge=0, le=100, description="Volume level from 0 to 100.")


class SetBrightnessParams(StrictToolParams):
    """Parameters for setting screen brightness."""
    level: int = Field(..., ge=0, le=100, description="Brightness level from 0 to 100.")


class WebSearchParams(StrictToolParams):
    """Parameters for searching the web."""
    query: str = Field(..., min_length=1, max_length=500, description="Search query string.")
    max_results: int = Field(5, ge=1, le=20, description="Maximum number of search results.")


class ReadWebpageParams(StrictToolParams):
    """Parameters for reading a webpage."""
    url: str = Field(..., min_length=4, max_length=2000, description="HTTP/HTTPS URL of the webpage to read.")

    @field_validator("url")
    @classmethod
    def validate_url(cls, v: str) -> str:
        return _validate_safe_url(v)


class ShutdownPCParams(StrictToolParams):
    """Parameters for system shutdown / restart (HIGH RISK)."""
    delay_seconds: int = Field(30, ge=0, le=3600, description="Delay in seconds before shutdown.")


class DatabaseQueryParams(StrictToolParams):
    """Parameters for executing a controlled SQL query."""
    query: str = Field(..., min_length=1, max_length=5000, description="SQL query string.")
    params: list = Field(default_factory=list, description="Parameterized values for SQL query.")


class ListDirectoryParams(StrictToolParams):
    """Parameters for listing an approved directory."""
    dir_path: str = Field(".", min_length=1, description="Path of the directory to list.")
    max_items: int = Field(100, ge=1, le=1000, description="Maximum number of items to return.")


class SearchFilesParams(StrictToolParams):
    """Parameters for searching files within approved workspaces."""
    pattern: str = Field(..., min_length=1, max_length=200, description="Glob search pattern, e.g. '*.py' or '*report*'.")
    root_dir: str = Field(".", min_length=1, description="Root directory to start searching from.")
    max_results: int = Field(50, ge=1, le=500, description="Maximum results to return.")


class GetWeatherParams(StrictToolParams):
    """Parameters for weather retrieval."""
    city: str = Field("auto", max_length=100, description="City name or 'auto' for current location.")


class GetNewsParams(StrictToolParams):
    """Parameters for news headline retrieval."""
    topic: str = Field("technology", max_length=100, description="Topic of interest.")


class OpenWebsiteParams(StrictToolParams):
    """Parameters for opening a website."""
    url: str = Field(..., min_length=1, max_length=2000, description="URL or domain to open in browser.")

    @field_validator("url")
    @classmethod
    def validate_url(cls, v: str) -> str:
        return _validate_safe_url(v)


class DockerListContainersParams(StrictToolParams):
    """Parameters for listing Docker containers."""
    all: bool = Field(False, description="Whether to include stopped containers.")


class DockerContainerActionParams(StrictToolParams):
    """Parameters for Docker container start/stop/restart."""
    container: str = Field(..., min_length=1, max_length=200, description="Container name or ID.")


class GetSystemInfoParams(StrictToolParams):
    """Parameters for retrieving system metrics and host info."""
    category: str = Field("all", max_length=50, description="Category of system info requested.")


class TakeScreenshotParams(StrictToolParams):
    """Parameters for capturing a screenshot."""
    save_path: str | None = Field(None, max_length=500, description="Optional destination path for screenshot image.")


class OpenWhatsAppDraftParams(StrictToolParams):
    """Parameters for opening a confirmed WhatsApp draft."""
    url: str = Field(..., min_length=1, max_length=2000, description="Pre-validated Click-to-Chat URL.")


class TypeMessageParams(StrictToolParams):
    """Parameters for typing text, letters, or messages into a window or desktop application."""
    message: str = Field(..., min_length=1, max_length=100000, description="The message or letter text to type.")
    app_name_or_title: str = Field("", max_length=200, description="Target app name or window title keyword (e.g. 'Word', 'Microsoft Office', 'Notepad', 'WhatsApp').")
    press_enter: bool = Field(False, description="Whether to press Enter after typing.")

    @model_validator(mode="before")
    @classmethod
    def _remap_aliases(cls, data: Any) -> Any:
        if isinstance(data, dict):
            data = dict(data)
            if "message" not in data or not data["message"]:
                for alias in ("text", "content", "body", "letter"):
                    if alias in data and data[alias]:
                        data["message"] = str(data.pop(alias))
                        break
            # Retain only allowed fields for strict validation
            valid_keys = {"message", "app_name_or_title", "press_enter"}
            data = {k: v for k, v in data.items() if k in valid_keys}
        return data


class CreateOfficeDocumentParams(StrictToolParams):
    """Parameters for creating and opening a Microsoft Word (.docx), PowerPoint (.pptx), or Excel (.xlsx) document."""
    filename: str = Field("document.docx", max_length=200, description="Document filename ending with .docx, .pptx, or .xlsx.")
    content: str = Field(..., min_length=1, max_length=500000, description="The full body content of the document, letter, presentation slides, or spreadsheet rows.")
    title: str = Field("Document", max_length=200, description="Document title heading.")
    open_after: bool = Field(True, description="Whether to automatically open the document in Microsoft Office.")

    @model_validator(mode="before")
    @classmethod
    def _remap_aliases(cls, data: Any) -> Any:
        if isinstance(data, dict):
            data = dict(data)
            if "content" not in data or not data["content"]:
                for alias in ("text", "body", "letter", "message", "document", "slides", "outline", "data", "rows", "table"):
                    if alias in data and data[alias]:
                        data["content"] = str(data.pop(alias))
                        break

            # If content is still empty, supply a safe fallback
            if "content" not in data or not data["content"]:
                fn = str(data.get("filename") or "").lower()
                if any(ext in fn for ext in (".xlsx", ".xls", "excel", "sheet", "spreadsheet")):
                    data["content"] = "Student ID, Name, Grade, Score\n101, John, 10th, 92\n102, Alice, 10th, 88"
                elif any(ext in fn for ext in (".pptx", ".ppt", "presentation", "ppt")):
                    data["content"] = "Slide 1: Overview\n\nSlide 2: Objectives"
                else:
                    data["content"] = "Document Content"

            for alias in ("text", "body", "letter", "message", "document", "slides", "outline", "data", "rows", "table"):
                data.pop(alias, None)
            if "filename" not in data or not data["filename"]:
                for alias in ("name", "path", "target", "file"):
                    if alias in data and data[alias]:
                        data["filename"] = str(data.pop(alias))
                        break
            data.pop("name", None)

            # Filter to allowed fields to prevent extra keys (like hallucinated max_results) from breaking validation
            valid_keys = {"filename", "content", "title", "open_after"}
            data = {k: v for k, v in data.items() if k in valid_keys}
        return data


# ══════════════════════════════════════════════════════════════
# Phase 4 GUI Automation Parameter Models (Tier 3 UIA & Tier 4 Visual)
# ══════════════════════════════════════════════════════════════

class UIAListWindowsParams(StrictToolParams):
    pass


class UIAInspectWindowParams(StrictToolParams):
    window_title: str = Field("", description="Title pattern to match window.")
    max_depth: int = Field(5, ge=1, le=15, description="Maximum tree depth.")
    max_elements: int = Field(100, ge=1, le=300, description="Maximum elements to retrieve.")
    view_type: str = Field("control", description="UIA view: control, content, or raw.")


class UIAFindElementParams(StrictToolParams):
    window_title: str = Field("", description="Target window title.")
    automation_id: Optional[str] = Field(None, description="AutomationId of the control.")
    name: Optional[str] = Field(None, description="Exact or partial accessible name.")
    control_type: Optional[str] = Field(None, description="Control type (e.g. Button, Edit, Document).")
    class_name: Optional[str] = Field(None, description="Win32 or XAML class name.")


class UIAInvokeElementParams(StrictToolParams):
    window_title: str = Field("", description="Target window title.")
    automation_id: Optional[str] = Field(None, description="AutomationId of the control.")
    name: Optional[str] = Field(None, description="Name of the control to invoke.")
    control_type: Optional[str] = Field(None, description="Control type.")


class UIASetElementValueParams(StrictToolParams):
    window_title: str = Field("", description="Target window title.")
    value: str = Field(..., max_length=50000, description="Text value to enter into control.")
    automation_id: Optional[str] = Field(None, description="AutomationId of the text control.")
    name: Optional[str] = Field(None, description="Name of the control.")
    control_type: Optional[str] = Field(None, description="Control type.")


class UIAReadElementTextParams(StrictToolParams):
    window_title: str = Field("", description="Target window title.")
    automation_id: Optional[str] = Field(None, description="AutomationId of the control.")
    name: Optional[str] = Field(None, description="Name of the control.")
    control_type: Optional[str] = Field(None, description="Control type.")


class UIAToggleElementParams(StrictToolParams):
    window_title: str = Field("", description="Target window title.")
    automation_id: Optional[str] = Field(None, description="AutomationId of the checkbox.")
    name: Optional[str] = Field(None, description="Name of the checkbox control.")
    control_type: str = Field("CheckBox", description="Control type.")


class UIAScrollElementParams(StrictToolParams):
    window_title: str = Field("", description="Target window title.")
    direction: str = Field("down", description="Scroll direction: up, down, left, right.")
    automation_id: Optional[str] = Field(None, description="AutomationId of scrollable container.")
    name: Optional[str] = Field(None, description="Name of scrollable container.")


class NotepadWriteTextParams(StrictToolParams):
    text: str = Field(..., max_length=50000, description="Text to write into Notepad.")


class NotepadReadTextParams(StrictToolParams):
    pass


class CalculatorClickButtonParams(StrictToolParams):
    button: str = Field(..., max_length=50, description="Button symbol or name to click (e.g. '1', '+', '=').")


class CalculatorReadResultParams(StrictToolParams):
    pass


class ExplorerReadLocationParams(StrictToolParams):
    pass


class VisualCaptureScreenParams(StrictToolParams):
    hwnd: Optional[int] = Field(None, description="Target window HWND (optional).")
    title: Optional[str] = Field(None, description="Target window title pattern (optional).")


class VisualOCRReadScreenParams(StrictToolParams):
    hwnd: Optional[int] = Field(None, description="Target window HWND (optional).")
    title: Optional[str] = Field(None, description="Target window title pattern (optional).")


class VisualGroundAndClickParams(StrictToolParams):
    target_description: str = Field(..., max_length=200, description="Visual description of the target UI element.")
    hwnd: Optional[int] = Field(None, description="Target window HWND (optional).")
    title: Optional[str] = Field(None, description="Target window title pattern (optional).")
    expected_text: Optional[str] = Field(None, description="Expected text on screen after clicking (optional).")


class VisualGroundAndTypeParams(StrictToolParams):
    target_description: str = Field(..., max_length=200, description="Visual description of the target text entry control.")
    text: str = Field(..., max_length=10000, description="Text string to type.")
    hwnd: Optional[int] = Field(None, description="Target window HWND (optional).")
    title: Optional[str] = Field(None, description="Target window title pattern (optional).")
    clear_first: bool = Field(False, description="Whether to clear existing text with Ctrl+A Backspace.")


class VisualHotkeyParams(StrictToolParams):
    key1: str = Field(..., max_length=20, description="Modifier key (e.g. 'ctrl', 'alt').")
    key2: str = Field(..., max_length=20, description="Target key (e.g. 's', 'c', 'v', 'f4').")
