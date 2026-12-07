# SON V4.7 — Python Dependency Management (`uv` & `uv.lock`)

## 1. Selected Manager & Rationale
`uv 0.11.2` (`pyproject.toml` + deterministic `uv.lock`) was selected over legacy `pip` / Poetry / Conda because:
- Single native Windows Rust executable resolving and locking optional dependency groups in under 1 second (`786 ms` observed for 26 packages).
- Supports reproducible locked sync (`uv sync --locked`) AND offline installs (`uv sync --offline`) with isolated `.venv` environments.
- Zero global/system Python mutation required.

## 2. Pinned Python Bounds & Optional Groups
- **Python constraint:** `>= 3.12, < 3.15` (verified on `CPython 3.14.3` inside `python/.venv`).
- **Base SDK (`dependencies = []`):** Zero mandatory third-party packages; stdlib only.
- **`doc` extra:** `pypdf>=5.0.0,<6.0.0`, `python-docx>=1.1.2,<2.0.0`, `openpyxl>=3.1.5,<4.0.0` (locked: `pypdf==5.9.0`, `python-docx==1.2.0`, `openpyxl==3.1.5`, `lxml==6.2.1`, `et-xmlfile==2.0.0`).
- **`ml` extra:** `numpy>=2.1.0,<3.0.0`, `scikit-learn>=1.5.0,<2.0.0` (locked: `numpy==2.5.5`, `scikit-learn==1.9.1`, `scipy==1.18.1`, `joblib==1.6.0`, `threadpoolctl==3.8.0`).
- **`dev` extra:** `pytest>=8.3.0,<10.0.0`, `ruff>=0.8.0,<1.0.0`, `jsonschema>=4.23.0,<5.0.0` (locked: `pytest==9.2.0`, `ruff==0.17.6`, `jsonschema==4.26.0`).

## 3. Management & Integrity Scripts
- [setup_runtime.ps1](file:///C:/AI/SON/python/scripts/setup_runtime.ps1): Provisions `python/.venv` from `uv.lock` for selected extras (`base`, `doc`, `ml`, `dev`, `all`, `-Offline`).
- [install_worker.ps1](file:///C:/AI/SON/python/scripts/install_worker.ps1): Installs only the specific extra required by `document_worker` or `ai_ml_worker`.
- [verify_dependencies.ps1](file:///C:/AI/SON/python/scripts/verify_dependencies.ps1): Audits installed distributions and license metadata inside isolated `-I` Python.
- [validate_runtime.ps1](file:///C:/AI/SON/python/scripts/validate_runtime.ps1): Verifies manifests, `ruff check`, `ruff format --check`, and `pytest`.
