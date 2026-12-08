# SON V6.0 Dynamic Skills & Permission Governance

## Controlled Skill Lifecycle (`son-core::skills`)

1. **Proposal (`SkillProposal`)**: defines `skill_id`, `name`, `description`, `instructions`, `triggers`, `permissions`, and optional `worker_script`.
2. **Static Security Analysis (`analyze_skill_proposal`)**:
   - Validates `skill_id` syntax.
   - Rejects wildcard/privileged permissions (`*`, `all`, `admin`, `root`) and unknown permission scopes.
   - Scans worker scripts against forbidden dynamic execution primitives (`eval(`, `exec(`, `os.system`, `subprocess`, `ctypes`, `__import__`, `socket.`, `urllib.request`, `shutil.rmtree`).
3. **Staged Approval Gate (`create_validated_skill`)**:
   - When `operator_approved == false`, stages proposal + static analysis inside `<profile>/skills/.staged/`.
   - Installs into active profile skills only upon explicit operator approval.
4. **Enforceable Permissions (`check_tool_permission`)**:
   - Maps invoked tools to canonical permission scopes (`read_workspace`, `write_workspace`, `web_search`, `browser_read`, `connector_read`, `connector_write`, `python_document`) and blocks execution when a skill lacks declared authorization.
